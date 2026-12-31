//! A Rex client, written against Rex's published API (`GET /api/help`, `/llms.txt`; API revision 31).
//!
//! One control connection per server, shared by every pane on it (the API asks a client for one, kept open while
//! it runs), and one data connection per pane. Both live on one small tokio runtime. The control connection keeps
//! its client across drops with the welcome's reconnect token and comes back with backoff; a data connection
//! resumes its stream by byte count, or starts a new one (a fresh snapshot) when the server can't resume it.
//!
//! How Scute maps onto Rex (sessions, windows as tabs, blocks as panes) is written at `open_pane` in the app's
//! `shell.rs`; `wire::windows` reads a session's view into tabs and splits.

//! inside one session (`session.view`) are read by `Link::view` for the app to follow.

use crate::prefer::preferred;
use crate::stream::{Stream, dial};
use crate::wire::{self, Act, Delivery, Event, Next, Route, Seq, Wire};
use crate::{Answers, Error, IN_CAP, Input, LinkState, OUT_CAP, On, Output, Pane, Tuning};
use base64::Engine as _;
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, oneshot, watch};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::{Message, client::IntoClientRequest, http::HeaderValue};

const TERMINAL: &str = "com.superlogical.terminal";
const SHELL_FLAVOR: &str = "com.superlogical.terminal.shell";

/// Where a personal Rex server listens on this machine: a Mac has no runtime folder, so Rex keeps its socket with its
/// own files there.
pub fn default_socket() -> Option<PathBuf> {
    let chosen = preferred().server;
    if !chosen.is_empty() {
        return Some(socket_path(&chosen));
    }
    // Empty is unset, as it is to Rex.
    if let Some(s) = std::env::var("REX_SERVER").ok().filter(|s| !s.is_empty()) {
        return Some(socket_path(&s));
    }
    #[cfg(windows)]
    return crate::stream::own_pipe();
    #[cfg(target_os = "macos")]
    return Some(
        scute_config::store::home_dir()?.join("Library/Application Support/rex/server.sock"),
    );
    #[cfg(not(any(windows, target_os = "macos")))]
    runtime_socket().or_else(|| {
        let ours = scute_config::store::state_dir()?;
        Some(ours.with_file_name("rex").join("run/server.sock"))
    })
}

/// The socket in the runtime folder. Rex takes that folder only while nobody else can enter it; without one (some SSH
/// logins, containers) its socket is with its state.
pub(crate) fn runtime_socket() -> Option<PathBuf> {
    let dir = runtime_dir()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(&dir).ok()?.permissions().mode();
        if mode & 0o077 != 0 {
            return None;
        }
    }
    Some(dir.join("rex/server.sock"))
}

/// The path in a server's address. `unix://` addresses are percent-encoded: on a Mac, Rex's own `REX_SERVER` spells
/// "Application Support" with `%20`. A pipe's is `npipe:////./pipe/name`. A path without a scheme is taken as it is.
pub(crate) fn socket_path(address: &str) -> PathBuf {
    if let Some(pipe) = address.strip_prefix("npipe://") {
        return PathBuf::from(pipe.replace('/', "\\"));
    }
    let Some(path) = address.strip_prefix("unix://") else {
        return PathBuf::from(address);
    };
    PathBuf::from(
        percent_encoding::percent_decode_str(path)
            .decode_utf8_lossy()
            .into_owned(),
    )
}

/// `$XDG_RUNTIME_DIR`; set but empty counts as unset, or paths under it would be relative to where we were started.
pub(crate) fn runtime_dir() -> Option<PathBuf> {
    std::env::var_os("XDG_RUNTIME_DIR")
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
}

/// The runtime every Rex connection of this process runs on.
pub(crate) fn runtime() -> Result<&'static tokio::runtime::Runtime, Error> {
    static RT: OnceLock<Result<tokio::runtime::Runtime, String>> = OnceLock::new();
    RT.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("scute-rex")
            .enable_all()
            .build()
            .map_err(|e| e.to_string())
    })
    .as_ref()
    .map_err(|e| Error::Protocol(e.clone()))
}

/// Runs `fut` on our runtime and hands back its result, so callers on any executor can await Rex.
pub(crate) async fn on_rex<T: Send + 'static>(
    fut: impl Future<Output = Result<T, Error>> + Send + 'static,
) -> Result<T, Error> {
    let (tx, rx) = oneshot::channel();
    runtime()?.spawn(async move {
        let _ = tx.send(fut.await);
    });
    rx.await
        .map_err(|_| Error::Protocol("Rex task ended".into()))?
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub(crate) type Ws = WebSocketStream<Stream>;

/// How long a connection must live for its drop not to count against the retry budget.
const STABLE: Duration = Duration::from_secs(30);
/// How long a handshake's welcome may take before the attempt counts as failed.
const WELCOME_WAIT: Duration = Duration::from_secs(5);
/// How long a request may wait for its answer.
const CALL_WAIT: Duration = Duration::from_secs(30);
/// Most events held for one pane while its stream is busy; more are dropped (and said so in the log).
const SIDE_CAP: usize = 256;
/// How long a silent connection waits for a sign of life when the setting is off (0), and at most.
const SILENCE_MAX: Duration = Duration::from_secs(86_400);

/// The least silence that says anything: the server pings only every 120 s.
const SILENCE_MIN: Duration = Duration::from_secs(150);

/// The silence after which a connection counts as dropped, from the setting: 0 is off (a day stands in for never),
/// and never less than `SILENCE_MIN`, or a healthy idle connection would be dropped again and again.
pub(crate) fn silence_window(ms: u64) -> Duration {
    match ms {
        0 => SILENCE_MAX,
        ms => Duration::from_millis(ms).clamp(SILENCE_MIN, SILENCE_MAX),
    }
}

/// `fut`, or an error when `limit` passes first: for reads on a stream that must show signs of life.
pub(crate) async fn within<T>(limit: Duration, fut: impl Future<Output = T>) -> Result<T, Error> {
    tokio::time::timeout(limit, fut)
        .await
        .map_err(|_| Error::Protocol("no sign of life in time".into()))
}

async fn websocket(socket: &Path, path: &str, protocol: &str) -> Result<Ws, Error> {
    let stream = dial(socket).await?;
    // Over a Unix socket any host name works.
    let mut req = format!("ws://localhost{path}").into_client_request()?;
    req.headers_mut().insert(
        "Sec-WebSocket-Protocol",
        HeaderValue::from_str(protocol).map_err(|e| Error::Protocol(e.to_string()))?,
    );
    let (ws, _) = tokio_tungstenite::client_async(req, stream).await?;
    Ok(ws)
}

pub(crate) fn text(v: &Value, key: &str) -> Result<String, Error> {
    v[key]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| Error::Protocol(format!("missing {key}")))
}

fn ticket(v: &Value) -> Result<[u8; 16], Error> {
    let t = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(text(v, "ticket")?)
        .map_err(|e| Error::Protocol(format!("ticket: {e}")))?;
    t.try_into()
        .map_err(|_| Error::Protocol("ticket is not 16 bytes".into()))
}

/// How a session's view is read: as it is now, or by attaching (which Rex also needs again for a client it started
/// afresh).
#[derive(Clone, Copy)]
enum Read {
    View,
    Attach,
}

impl Read {
    fn method(self) -> &'static str {
        match self {
            Read::View => "session.view",
            Read::Attach => "session.attach",
        }
    }
}

/// A block of a session: where block methods and data connections go.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Block {
    pub session: String,
    pub block: String,
    /// What made it, which its methods are named after: `com.superlogical.terminal`, or a plugin's own.
    pub creator: String,
}

impl Block {
    /// Block `block` of the session `view` shows. One it doesn't list is a shell just made.
    pub fn of(view: &Value, session: String, block: String) -> Block {
        let creator = (each(view).into_iter())
            .find(|v| v["block_id"] == *block && v["creator_name"].is_string())
            .and_then(|v| v["creator_name"].as_str())
            .unwrap_or(TERMINAL)
            .to_owned();
        Block {
            session,
            block,
            creator,
        }
    }

    pub(crate) fn method(&self, name: &str) -> String {
        format!("{}.{name}", self.creator)
    }
}

/// Where a request goes.
enum Outbox {
    /// Rex is away: the calls nobody waits for are kept, in order, and go first when it is back.
    Held(Vec<Message>),
    Up(mpsc::UnboundedSender<Message>),
}

/// The live control connection under one lock: its outbox and the answers owed on it. Inserting a
/// pending request and sending it are atomic against teardown clearing both, so no caller can be
/// stranded waiting on a dead connection's channel.
struct Conn {
    outbox: Outbox,
    pending: HashMap<String, oneshot::Sender<Result<Value, Error>>>,
}

/// A shown block's pane: its registration, its session, and the queue its stream forwards after its own bytes.
/// Events and link states go through `side` (never awaited, so one busy pane can't stall the control connection).
struct Reg {
    id: u64,
    session: String,
    side: async_channel::Sender<Output>,
}

struct Shared {
    socket: PathBuf,
    tuning: Tuning,
    conn: Mutex<Conn>,
    next: AtomicU64,
    /// Each shown block's pane, for its block events, keyed with the registration that owns it: a
    /// dying stream removes only its own entry, never a newer pane's for the same block.
    blocks: Mutex<HashMap<String, Reg>>,
    /// Sessions we attached, attached again when the server forgot our client.
    sessions: Mutex<HashSet<String>>,
    /// The newest view revision we hold of each attached session.
    revisions: Mutex<HashMap<String, u64>>,
    /// The `client.keymap` payload we declared: Rex forgets it for a client it starts afresh, so it goes again.
    declared: Mutex<Option<Value>>,
    /// Held from reading the sessions to making one, so two tabs opened at once never pick the same free label.
    naming: tokio::sync::Mutex<()>,
    notices: Mutex<Notices>,
    state: watch::Sender<LinkState>,
}

/// Something Rex tells the app rather than one pane: session and window changes, its prompts
/// (`client_prompt_requested`, `client_prompt_ended`) and actions it asks us to perform (`client_perform_requested`).
/// Answer the asking ones with [`Link::reply`].
#[derive(Clone, Debug, PartialEq)]
pub struct Notice {
    pub name: String,
    pub session: Option<String>,
    pub payload: Value,
}

/// The notices that want an answer: each goes to one subscriber, so nothing is done or answered twice.
const ASKS: [&str; 2] = ["client_prompt_requested", "client_perform_requested"];

/// Who hears Rex's notices.
enum Notices {
    /// Nobody has asked yet: kept for the first who does.
    Held(Vec<Notice>),
    /// A queue for each subscriber, the newest last.
    Told(Vec<async_channel::Sender<Notice>>),
    /// The link is given up: every queue has ended, and new ones are born ended.
    Closed,
}

impl Notices {
    fn subscribe(&mut self) -> async_channel::Receiver<Notice> {
        let (to, from) = async_channel::unbounded();
        match self {
            Notices::Held(held) => {
                for n in held.drain(..) {
                    let _ = to.try_send(n);
                }
                *self = Notices::Told(vec![to]);
            }
            Notices::Told(all) => all.push(to),
            Notices::Closed => {}
        }
        from
    }

    fn tell(&mut self, notice: Notice) {
        match self {
            Notices::Held(held) => held.push(notice),
            Notices::Told(all) => {
                all.retain(|to| !to.is_closed());
                let skip = match ASKS.contains(&notice.name.as_str()) {
                    true => all.len().saturating_sub(1),
                    false => 0,
                };
                for to in all.iter().skip(skip) {
                    let _ = to.try_send(notice.clone());
                }
            }
            Notices::Closed => {}
        }
    }
}

/// The control connection to one Rex server, shared by every pane on it.
#[derive(Clone)]
pub struct Link(Arc<Shared>);

impl Link {
    /// The link to `socket`, connecting on first use. Fails when no Rex answers there, or it speaks no revision of ours.
    pub fn get(socket: &Path, tuning: &Tuning) -> Result<Link, Error> {
        static LINKS: OnceLock<Mutex<HashMap<PathBuf, Link>>> = OnceLock::new();
        let link = {
            let mut links = lock(LINKS.get_or_init(Mutex::default));
            match links.get(socket) {
                Some(l) if !matches!(*l.0.state.borrow(), LinkState::Gone(_)) => l.clone(),
                Some(_) | None => {
                    let link = Self::start(socket, tuning)?;
                    links.insert(socket.to_owned(), link.clone());
                    link
                }
            }
        };
        // Whoever asks waits for the same attempt: several tabs open at once when the app starts, and a link that
        // just dropped is usually back within the wait.
        let mut state = link.state();
        let up = state.wait_for(|s| match s {
            LinkState::Connected | LinkState::Gone(_) => true,
            LinkState::Reconnecting { .. } => false,
        });
        let wait = Duration::from_millis(link.0.tuning.connect_ms);
        let up = runtime()?.block_on(async { tokio::time::timeout(wait, up).await });
        match up.map(|s| s.map(|s| s.clone())) {
            Ok(Ok(LinkState::Connected)) => Ok(link),
            Ok(Ok(LinkState::Gone(why))) => Err(Error::Protocol(why)),
            Ok(Ok(LinkState::Reconnecting { .. }) | Err(_)) => {
                Err(Error::Protocol("Rex link ended".into()))
            }
            // The attempt lives on: the next caller joins it.
            Err(_) => Err(Error::Protocol("Rex didn't answer in time".into())),
        }
    }

    /// A new link to `socket`, connecting.
    fn start(socket: &Path, tuning: &Tuning) -> Result<Link, Error> {
        // Degenerate settings (0 = off, huge = overflow) are sanitised once, here (`silence_window` reads silence).
        let mut tuning = tuning.clone();
        tuning.ping_ms = tuning.ping_ms.min(86_400_000);
        tuning.resize_batch_ms = tuning.resize_batch_ms.min(60_000);
        tuning.connect_ms = tuning.connect_ms.clamp(1, 86_400_000);
        let link = Link(Arc::new(Shared {
            socket: socket.to_owned(),
            tuning,
            conn: Mutex::new(Conn {
                outbox: Outbox::Held(Vec::new()),
                pending: HashMap::new(),
            }),
            next: AtomicU64::new(0),
            blocks: Mutex::default(),
            sessions: Mutex::default(),
            revisions: Mutex::default(),
            declared: Mutex::default(),
            naming: tokio::sync::Mutex::default(),
            notices: Mutex::new(Notices::Held(Vec::new())),
            state: watch::channel(LinkState::Reconnecting { attempt: 0 }).0,
        }));
        runtime()?.spawn(link.clone().keep());
        Ok(link)
    }

    /// The server's socket.
    pub fn socket(&self) -> &Path {
        &self.0.socket
    }

    /// A new subscription to Rex's notices, for each caller its own. Every subscriber gets every notice, save the
    /// ones that want an answer (`ASKS`), which only the newest gets. It ends when the link is given up.
    pub fn notices(&self) -> async_channel::Receiver<Notice> {
        lock(&self.0.notices).subscribe()
    }

    /// The link's state now, and a way to watch it change.
    pub fn state(&self) -> watch::Receiver<LinkState> {
        self.0.state.subscribe()
    }

    /// Calls `method`, waiting for its answer. Runs on our runtime, so any executor can await it.
    pub async fn call(&self, method: &str, payload: Value) -> Result<Value, Error> {
        let (id, answer) = self.ask(method, payload)?;
        let link = self.clone();
        on_rex(async move { link.answer(&id, answer).await }).await
    }

    /// Brings back the window this client closed last (`Change::Close`), its programs still running: its session,
    /// the block to show, and the session's view with it. An error when there is none any more.
    pub async fn undo_close(&self) -> Result<(String, String, Value), Error> {
        let back = self.call("client.undo_close", json!({})).await?;
        self.with_view(&back["session_id"], &back["block_id"]).await
    }

    /// A block Rex just named, with its session and the session's view.
    pub(crate) async fn with_view(
        &self,
        session: &Value,
        block: &Value,
    ) -> Result<(String, String, Value), Error> {
        let word = |v: &Value| v.as_str().unwrap_or_default().to_owned();
        let view = (self.call("session.view", json!({"session_id": session}))).await?;
        Ok((word(session), word(block), view))
    }

    /// Makes a call nobody waits for, in the order asked; a failure is logged. While Rex is away it is kept.
    pub fn tell(&self, method: &str, payload: Value) {
        if let Outbox::Held(held) = &mut lock(&self.0.conn).outbox {
            let (_, req) = self.request(method, &payload);
            return held.push(req);
        }
        let asked = self.ask(method, payload).and_then(|a| Ok((a, runtime()?)));
        match asked {
            Ok(((id, answer), rt)) => {
                let (link, method) = (self.clone(), method.to_owned());
                rt.spawn(async move {
                    if let Err(e) = link.answer(&id, answer).await {
                        log::warn!("Rex {method}: {e}");
                    }
                });
            }
            Err(e) => log::warn!("Rex {method}: {e}"),
        }
    }

    /// The answer to request `id`. A silent-but-connected server must not hang the caller for ever, and a request
    /// given up on leaves nothing behind in `pending`.
    async fn answer(
        &self,
        id: &str,
        answer: oneshot::Receiver<Result<Value, Error>>,
    ) -> Result<Value, Error> {
        match tokio::time::timeout(CALL_WAIT, answer).await {
            Ok(Ok(r)) => r,
            Ok(Err(_)) => Err(Error::Protocol("connection closed".into())),
            Err(_) => {
                lock(&self.0.conn).pending.remove(id);
                Err(Error::Protocol("no answer in time".into()))
            }
        }
    }

    /// A request under its own id.
    fn request(&self, method: &str, payload: &Value) -> (String, Message) {
        let id = (self.0.next.fetch_add(1, Ordering::Relaxed) + 1).to_string();
        let req = json!({"type": "request", "id": id, "method": method, "payload": payload});
        (id, Message::text(req.to_string()))
    }

    /// Sends a request now and hands back where its answer will come. Requests leave in the order they are asked,
    /// on one socket, so a caller that doesn't wait still keeps them in order.
    fn ask(
        &self,
        method: &str,
        payload: Value,
    ) -> Result<(String, oneshot::Receiver<Result<Value, Error>>), Error> {
        let (id, req) = self.request(method, &payload);
        let (tx, rx) = oneshot::channel();
        // Insert and send under the one lock teardown takes: either the request is on the live
        // connection (and will be answered or cleared with it), or it is refused now.
        let mut conn = lock(&self.0.conn);
        let Outbox::Up(outbox) = &conn.outbox else {
            return Err(Error::Protocol("Rex is reconnecting".into()));
        };
        let outbox = outbox.clone();
        conn.pending.insert(id.clone(), tx);
        if outbox.send(req).is_err() {
            conn.pending.remove(&id);
            return Err(Error::Protocol("control connection closed".into()));
        }
        Ok((id, rx))
    }

    /// A block method, with its own arguments under `args`.
    pub async fn block(&self, at: &Block, method: &str, args: Value) -> Result<Value, Error> {
        self.call(
            method,
            json!({"session_id": at.session, "block_id": at.block, "args": args}),
        )
        .await
    }

    /// Answers a `client_prompt_requested` or `client_perform_requested` notice: `Ok(result)`, or
    /// `Err((code, message))` such as `not_supported`.
    pub async fn reply(
        &self,
        call_id: &str,
        answer: Result<Value, (&str, &str)>,
    ) -> Result<(), Error> {
        let payload = match answer {
            Ok(result) => json!({"call_id": call_id, "result": result}),
            Err((code, message)) => {
                json!({"call_id": call_id, "error": {"code": code, "message": message}})
            }
        };
        self.call("client.reply", payload).await.map(drop)
    }

    /// Attaches this connection to `session` (and again after a reconnect that lost our client); returns its view.
    pub async fn attach(&self, session: &str) -> Result<Value, Error> {
        let a = self
            .call("session.attach", json!({"session_id": session}))
            .await?;
        lock(&self.0.sessions).insert(session.to_owned());
        self.hold(session, &a["view"]);
        Ok(a["view"].clone())
    }

    /// Keeps `view` if it is newer than the one held of `session`; true when it was.
    fn hold(&self, session: &str, view: &Value) -> bool {
        let got = view["revision"].as_u64().unwrap_or(0);
        let mut held = lock(&self.0.revisions);
        let newer = held.get(session).is_none_or(|h| got > *h);
        if newer {
            held.insert(session.to_owned(), got);
        }
        newer
    }

    fn set(&self, s: LinkState) {
        self.0.state.send_replace(s.clone());
        match s {
            LinkState::Gone(_) => *lock(&self.0.notices) = Notices::Closed,
            LinkState::Connected | LinkState::Reconnecting { .. } => {}
        }
        let panes: Vec<_> = lock(&self.0.blocks)
            .values()
            .map(|r| r.side.clone())
            .collect();
        for p in panes {
            // Each pane's stream says its own link state too, so a full queue loses nothing for good.
            let _ = p.try_send(Output::Link(s.clone()));
        }
    }

    /// Keeps the control connection: connect, serve until it drops, wait, connect again with our token.
    /// A first attempt that fails is the end of it: no Rex answers there.
    async fn keep(self) {
        let mut token: Option<String> = None;
        let mut attempt = 0;
        loop {
            match self.connect(token.as_deref()).await {
                Ok((ws, w)) => {
                    // The newest welcome's token is the token, or none: a stale one is not resent.
                    token = w.token;
                    let up = std::time::Instant::now();
                    self.serve(ws, w.resumed).await;
                    // Only a connection that lived counts as success toward the attempt budget:
                    // a server that welcomes then drops must still exhaust it and give up.
                    if up.elapsed() >= STABLE {
                        attempt = 0;
                    }
                }
                Err(e) if attempt == 0 => {
                    self.set(LinkState::Gone(e.to_string()));
                    return;
                }
                Err(_) => {}
            }
            attempt += 1;
            if attempt > self.0.tuning.attempts {
                self.set(LinkState::Gone("Rex is gone".into()));
                return;
            }
            self.set(LinkState::Reconnecting { attempt });
            let wait = wire::backoff(&self.0.tuning.backoff_ms, attempt);
            tokio::time::sleep(Duration::from_millis(wait)).await;
            // Another machine's comes back only through its ssh, which may have ended too.
            let socket = self.0.socket.clone();
            let _ = tokio::task::spawn_blocking(move || crate::forward::revive(&socket)).await;
        }
    }

    async fn connect(&self, token: Option<&str>) -> Result<(Ws, wire::Welcome), Error> {
        let mut ws = websocket(&self.0.socket, "/api/control", wire::CONTROL).await?;
        ws.send(Message::text(wire::hello(token).to_string()))
            .await?;
        let w = match tokio::time::timeout(WELCOME_WAIT, ws.next()).await {
            Ok(Some(Ok(Message::Text(t)))) => {
                let v: Value =
                    serde_json::from_str(&t).map_err(|e| Error::Protocol(e.to_string()))?;
                wire::welcome(&v)?
            }
            Ok(Some(Ok(Message::Close(f)))) => {
                return Err(Error::Protocol(format!(
                    "Rex closed: {}",
                    f.map(|f| f.reason.to_string()).unwrap_or_default()
                )));
            }
            Ok(other) => return Err(Error::Protocol(format!("no welcome: {other:?}"))),
            Err(_) => return Err(Error::Protocol("no welcome in time".into())),
        };
        Ok((ws, w))
    }

    /// Serves one connection until it drops: writes the outbox, pings on the API's schedule, reads answers and
    /// events. A connection silent for longer than `silence_ms` counts as dropped (a sleep, a dead server). It is
    /// `Connected` only once it takes requests: said sooner, a first call could find no outbox.
    async fn serve(&self, ws: Ws, resumed: bool) {
        let (mut sink, mut stream) = ws.split();
        let (send, mut outbox) = mpsc::unbounded_channel::<Message>();
        {
            let mut conn = lock(&self.0.conn);
            if let Outbox::Held(held) =
                std::mem::replace(&mut conn.outbox, Outbox::Up(send.clone()))
            {
                for req in held {
                    let _ = send.send(req);
                }
            }
        }
        drop(send);
        // ping_ms 0 turns pings off (an interval of 0 would panic the writer task).
        let ping_ms = self.0.tuning.ping_ms;
        let writer = tokio::spawn(async move {
            match ping_ms {
                0 => {
                    while let Some(m) = outbox.recv().await {
                        if sink.send(m).await.is_err() {
                            break;
                        }
                    }
                }
                _ => {
                    let ping = Duration::from_millis(ping_ms);
                    let mut tick =
                        tokio::time::interval_at(tokio::time::Instant::now() + ping, ping);
                    loop {
                        let m = tokio::select! {
                            m = outbox.recv() => match m { Some(m) => m, None => break },
                            _ = tick.tick() => Message::Ping(Default::default()),
                        };
                        if sink.send(m).await.is_err() {
                            break;
                        }
                    }
                }
            }
        });
        let link = self.clone();
        let resync = tokio::spawn(async move { link.resync(resumed).await });
        let silence = self.silence();
        // Events count from 1 on each connection.
        let mut last_seq = 0;
        while let Ok(Some(Ok(msg))) = tokio::time::timeout(silence, stream.next()).await {
            let Message::Text(t) = msg else { continue };
            let Ok(v) = serde_json::from_str::<Value>(&t) else {
                continue;
            };
            match v["type"].as_str() {
                Some("response") => {
                    let (id, answer) = wire::response(&v);
                    if let Some(w) = lock(&self.0.conn).pending.remove(&id) {
                        let _ = w.send(answer);
                    }
                }
                Some("event") => {
                    let (place, now) = wire::seq(last_seq, v["seq"].as_u64());
                    last_seq = now;
                    match place {
                        Seq::Duplicate => continue,
                        Seq::Gap => {
                            let link = self.clone();
                            tokio::spawn(async move { link.refresh_all(Read::View).await });
                        }
                        Seq::Apply => {}
                    }
                    self.dispatch(&v["payload"]).await;
                }
                _ => {} // unknown types are skipped, as the API asks
            }
        }
        writer.abort();
        resync.abort();
        // No longer `Connected` before it stops taking requests, so `get` never hands out a link with no outbox. The
        // panes hear it from `keep`, with the attempt.
        self.0
            .state
            .send_replace(LinkState::Reconnecting { attempt: 0 });
        // Answers to what was in flight are lost with the connection.
        let mut conn = lock(&self.0.conn);
        conn.outbox = Outbox::Held(Vec::new());
        conn.pending.clear();
    }

    /// Remembers the actions declared, to declare them again when Rex starts us afresh.
    pub(crate) fn declared(&self, payload: Value) {
        *lock(&self.0.declared) = Some(payload);
    }

    /// How long a connection may be silent before it counts as dropped.
    pub(crate) fn silence(&self) -> Duration {
        silence_window(self.0.tuning.silence_ms)
    }

    /// After a welcome: what Rex forgot about us goes again (sessions attached, the blocks we show claimed, actions
    /// declared) when it started us afresh, and every session we hold is read again, as events missed while away are
    /// lost. Only then is the link `Connected`: a pane's claim needs its session attached.
    async fn resync(&self, resumed: bool) {
        if !resumed {
            self.refresh_all(Read::Attach).await;
            let shown: Vec<(String, String)> = lock(&self.0.blocks)
                .iter()
                .map(|(block, r)| (r.session.clone(), block.clone()))
                .collect();
            for (session, block) in shown {
                // `request`: ours again where nobody else owns it by now, never taken from another client.
                let claim = json!({"session_id": session, "block_ids": [block], "mode": "request"});
                if let Err(e) = self.call("session.own_block", claim).await {
                    log::warn!("Rex claim failed: {e}");
                }
            }
        }
        self.set(LinkState::Connected);
        if !resumed {
            let declared = lock(&self.0.declared).clone();
            if let Some(payload) = declared
                && let Err(e) = self.call("client.keymap", payload).await
            {
                log::warn!("Rex: actions not declared again: {e}");
            }
        }
        self.refresh_all(Read::View).await;
    }

    async fn refresh_all(&self, how: Read) {
        let held: Vec<String> = lock(&self.0.sessions).iter().cloned().collect();
        for s in held {
            self.refresh(&s, how).await;
        }
    }

    /// Reads `session`'s view; when it is newer than the one held, the app is told with a `session_view` notice.
    async fn refresh(&self, session: &str, how: Read) {
        match self
            .call(how.method(), json!({"session_id": session}))
            .await
        {
            Ok(v) => {
                let view = match how {
                    Read::View => &v,
                    Read::Attach => &v["view"],
                };
                if self.hold(session, view) {
                    lock(&self.0.notices).tell(Notice {
                        name: "session_view".into(),
                        session: Some(session.to_owned()),
                        payload: view.clone(),
                    });
                }
            }
            Err(e) => log::warn!("Rex view of {session}: {e}"),
        }
    }

    async fn dispatch(&self, event: &Value) {
        match wire::route(event) {
            Route::Block {
                block,
                name,
                payload,
            } => {
                let pane = lock(&self.0.blocks).get(&block).map(|r| r.side.clone());
                if let Some(p) = pane
                    && p.try_send(Output::Event { name, payload }).is_err()
                {
                    log::warn!("Rex: events for {block} are backed up; one dropped");
                }
            }
            // We make no calls on other servers for Rex; say so at once rather than let the action wait.
            Route::App { name, payload, .. } if name == "client_call_requested" => {
                let id = payload["call_id"].as_str().unwrap_or_default();
                let no = json!({"call_id": id, "error": {"code": "not_supported", "message": "Scute makes no calls for Rex"}});
                if let Err(e) = self.ask("client.reply", no) {
                    log::warn!("Rex: {e}");
                }
            }
            // A change to a session's windows or splits: read the view again only when the event's revision is newer
            // than the one we hold (events can come out of revision order, and a view already has what it saw), and
            // hand the app the new view as a `session_view` notice.
            Route::App {
                name,
                session: Some(session),
                payload,
            } if name == "session_view_changed" => {
                let got = payload["revision"].as_u64().unwrap_or(0);
                let held = lock(&self.0.revisions).get(&session).copied();
                if held.is_some_and(|h| got <= h) {
                    return;
                }
                let link = self.clone();
                tokio::spawn(async move { link.refresh(&session, Read::View).await });
            }
            // An event too big to send: read again what it would have changed.
            Route::App {
                name,
                session,
                payload,
            } if name == "event_dropped" => {
                let named = payload["session_id"].as_str().map(str::to_owned);
                if let Some(session) = named.or(session) {
                    let link = self.clone();
                    tokio::spawn(async move { link.refresh(&session, Read::View).await });
                }
            }
            Route::App {
                name,
                session,
                payload,
            } => {
                lock(&self.0.notices).tell(Notice {
                    name,
                    session,
                    payload,
                });
            }
        }
    }

    /// Opens (or resumes) the data stream of `at`: the connection and its WELCOME.
    async fn data(
        &self,
        at: &Block,
        resume: Option<([u8; 16], u64)>,
    ) -> Result<(Ws, wire::DataWelcome), Error> {
        let hello = match resume {
            Some((token, count)) => wire::data_resume(&token, count),
            None => {
                // While Rex is away nothing gives a ticket: that is the link's to wait for, not a failed try of ours.
                let _ = self
                    .state()
                    .wait_for(|s| !matches!(s, LinkState::Reconnecting { .. }))
                    .await;
                let t = self
                    .call(
                        "data.connect",
                        json!({"session_id": at.session, "block_id": at.block, "data_ref_id": "terminal", "subprotocol": wire::TERMINAL}),
                    )
                    .await?;
                wire::data_hello(&ticket(&t)?)
            }
        };
        let mut ws = websocket(&self.0.socket, "/api/data", wire::TERMINAL).await?;
        ws.send(Message::binary(hello)).await?;
        match tokio::time::timeout(WELCOME_WAIT, ws.next()).await {
            Ok(Some(Ok(Message::Binary(b)))) => Ok((ws, wire::data_welcome(&b)?)),
            Ok(other) => Err(Error::Protocol(format!("no data welcome: {other:?}"))),
            Err(_) => Err(Error::Protocol("no data welcome in time".into())),
        }
    }

    /// Opens a one-shot `rex.data.bytes.v1` stream with the ticket a `*_begin` call gave.
    pub(crate) async fn bytes(&self, begun: &Value) -> Result<Ws, Error> {
        let mut ws = websocket(&self.0.socket, "/api/data", wire::BYTES).await?;
        ws.send(Message::binary(wire::data_hello(&ticket(begun)?)))
            .await?;
        match tokio::time::timeout(WELCOME_WAIT, ws.next()).await {
            Ok(Some(Ok(Message::Binary(b)))) => wire::data_welcome(&b).map(|_| ws),
            Ok(other) => Err(Error::Protocol(format!("no data welcome: {other:?}"))),
            Err(_) => Err(Error::Protocol("no data welcome in time".into())),
        }
    }

    /// Streams `at` into `out` for as long as the pane lives, resuming by byte count across drops.
    /// `reg` is this registration's id in `blocks`; dropping the pane (`out` closed) ends the stream
    /// and its connection instead of leaking both.
    async fn stream(
        self,
        at: Block,
        reg: u64,
        out: async_channel::Sender<Output>,
        side: (
            async_channel::Sender<Output>,
            async_channel::Receiver<Output>,
        ),
    ) {
        let mut count: u64 = 0;
        let mut token: Option<[u8; 16]> = None;
        let mut attempt = 0;
        // A data connection silent this long counts as dropped (0 = off, as in `serve`); ping/pong
        // frames count as signs of life, so an idle terminal is unaffected.
        let silence = self.silence();
        // Kept so the side queue stays open when a newer pane takes over the block's registration.
        let (_keep, side) = side;
        let why = loop {
            if out.is_closed() {
                let _ = out.close();
                break "the pane went away".to_owned();
            }
            match self.data(&at, token.map(|t| (t, count))).await {
                Ok((mut ws, w)) => {
                    let mut dropped = false;
                    if token.is_none() {
                        // A new stream: it starts with a snapshot, under a new nonce.
                        count = 0;
                        if out.send(Output::Nonce(w.nonce)).await.is_err() {
                            dropped = true;
                        }
                    }
                    token = Some(w.token);
                    let up = std::time::Instant::now();
                    let _ = out.send(Output::Link(LinkState::Connected)).await;
                    let mut status = None;
                    // Only the data connection's own frames put this off.
                    let mut deadline = tokio::time::Instant::now() + silence;
                    loop {
                        let msg = tokio::select! {
                            m = tokio::time::timeout_at(deadline, ws.next()) => m.ok().flatten(),
                            // Events and link states pass in order with the bytes, waiting as the pane does.
                            o = side.recv() => {
                                if let Ok(o) = o && out.send(o).await.is_ok() {
                                    continue;
                                }
                                dropped = true;
                                None
                            }
                            _ = out.closed() => {
                                dropped = true;
                                None
                            }
                        };
                        let Some(msg) = msg else { break };
                        match msg {
                            Ok(Message::Binary(b)) => {
                                count += b.len() as u64;
                                if out.send(Output::Bytes(b.to_vec())).await.is_err() {
                                    dropped = true;
                                    break;
                                }
                            }
                            Ok(Message::Close(f)) => {
                                status = f.map(|f| u16::from(f.code));
                                break;
                            }
                            Ok(_) => {}
                            Err(_) => break,
                        }
                        // After the pane took it: waiting for a busy pane is not the server's silence.
                        deadline = tokio::time::Instant::now() + silence;
                    }
                    if dropped {
                        let _ = ws.close(None).await;
                        break "the pane went away".to_owned();
                    }
                    // As in `keep`: only a stream that lived resets the retry budget.
                    if up.elapsed() >= STABLE {
                        attempt = 0;
                    }
                    if status == Some(wire::NO_DATA) && count == 0 && at.creator != TERMINAL {
                        break unshown(&at, &out).await;
                    }
                    match wire::after_close(status) {
                        Next::End => {
                            let _ = out.send(Output::Exited(None)).await;
                            break "the program ended".to_owned();
                        }
                        Next::Fresh => token = None,
                        Next::Resume => {}
                    }
                }
                // The server can't resume this stream: start a new one at once.
                Err(Error::Refused(_)) if token.is_some() => {
                    token = None;
                    continue;
                }
                Err(Error::Rex { code, .. }) if code == "not_found" && at.creator != TERMINAL => {
                    break unshown(&at, &out).await;
                }
                Err(Error::Rex { code, message })
                    if code == "not_found" || code == "session_not_found" =>
                {
                    let _ = out.send(Output::Exited(None)).await;
                    break message;
                }
                Err(e) => log::warn!("Rex data: {e}"),
            }
            attempt += 1;
            if attempt > self.0.tuning.attempts {
                break "Rex is gone".to_owned();
            }
            let _ = out
                .send(Output::Link(LinkState::Reconnecting { attempt }))
                .await;
            let wait = wire::backoff(&self.0.tuning.backoff_ms, attempt);
            tokio::time::sleep(Duration::from_millis(wait)).await;
        };
        // Only our own registration goes: a newer pane for this block keeps its.
        {
            let mut blocks = lock(&self.0.blocks);
            if blocks.get(&at.block).is_some_and(|r| r.id == reg) {
                blocks.remove(&at.block);
            }
        }
        let _ = out.send(Output::Link(LinkState::Gone(why.clone()))).await;
        let _ = out.send(Output::Closed(why)).await;
    }

    /// Our keys go in as writes, sizes as resizes, through `Wire`: while Rex is away typing is held (and the newest
    /// size), and goes in order when it is back; what Rex may already have run is never sent twice, and what is lost
    /// is told to the pane as `Output::InputLost`. Writes go chunked (no one request may pass the server's message
    /// limit, or it drops the shared control connection) and each waits its answer before the next: `terminal.write`
    /// carries no ordering guarantee, so concurrent writes could land swapped. Keys arriving meanwhile queue in the
    /// channel. Sizes gather for `resize_batch_ms` so a dragged split sends one resize per beat, not per frame.
    async fn input(
        self,
        at: Block,
        input: async_channel::Receiver<Input>,
        out: async_channel::Sender<Output>,
    ) {
        let batch = Duration::from_millis(self.0.tuning.resize_batch_ms);
        let mut link = self.state();
        let mut wire = Wire::Live;
        // The size we last asked for (sent again whenever we claim the block back), and when a gathered one goes.
        let mut last: Option<Value> = None;
        let mut due: Option<tokio::time::Instant> = None;
        // A sleep that ends at `when`, or never.
        let until = |when: Option<tokio::time::Instant>| async move {
            match when {
                Some(when) => tokio::time::sleep_until(when).await,
                None => std::future::pending().await,
            }
        };
        loop {
            let aged = wire.expires().map(tokio::time::Instant::from_std);
            let mut keys: Vec<u8> = Vec::new();
            let event = tokio::select! {
                first = input.recv() => {
                    let Ok(first) = first else { break };
                    let mut next = Some(first);
                    while let Some(i) = next {
                        match i {
                            Input::Bytes(b) => keys.extend_from_slice(&b),
                            Input::Resize { cols, rows, cell_w, cell_h } => {
                                let mut args = json!({"columns": cols, "rows": rows});
                                if cell_w > 0 && cell_h > 0 {
                                    args["cell_width_px"] = cell_w.into();
                                    args["cell_height_px"] = cell_h.into();
                                }
                                last = Some(args);
                                due = due.or(Some(tokio::time::Instant::now() + batch));
                            }
                            // A Rex pane asks `process` itself (`Remote::process`).
                            Input::Look => {}
                            // Another client of this session may have taken the block (and its size) meanwhile.
                            Input::Claim => {
                                wire = self.pump(&at, &out, wire, Event::Claim).await;
                                due = Some(tokio::time::Instant::now());
                            }
                        }
                        next = input.try_recv().ok();
                    }
                    if keys.is_empty() { continue }
                    Event::Bytes(std::mem::take(&mut keys))
                }
                () = until(due) => {
                    due = None;
                    let Some(args) = last.clone() else { continue };
                    Event::Resize(args)
                }
                () = until(aged) => Event::Tick,
                changed = link.changed() => {
                    if changed.is_err() { break }
                    match link.borrow_and_update().clone() {
                        LinkState::Connected => {
                            // A resize's answer may have been lost with the connection: the newest size goes again.
                            due = Some(tokio::time::Instant::now());
                            Event::Linked
                        }
                        LinkState::Gone(_) => Event::Gone,
                        LinkState::Reconnecting { .. } => continue,
                    }
                }
            };
            let gone = event == Event::Gone;
            wire = self.pump(&at, &out, wire, event).await;
            if gone {
                break;
            }
        }
    }

    /// Runs `event` through `wire` until it has nothing more to do: each write or resize it asks for is made and
    /// its answer goes back in. Typing lost on the way is told to the pane, last.
    async fn pump(
        &self,
        at: &Block,
        out: &async_channel::Sender<Output>,
        mut wire: Wire,
        mut event: Event,
    ) -> Wire {
        let mut lost = 0;
        loop {
            let (next, act, gone) = wire.on(event, Instant::now());
            wire = next;
            lost += gone;
            event = match act {
                Act::Idle => break,
                Act::Claim => {
                    let take =
                        json!({"session_id": at.session, "block_ids": [at.block], "mode": "take"});
                    let asked = self.ask("session.own_block", take);
                    if let Err(e) = &asked {
                        log::warn!("Rex claim held: {e}");
                    }
                    Event::Claimed(asked.is_ok())
                }
                Act::Write(text) => Event::Wrote(
                    self.fire(at, &at.method("write"), json!({"data": text}))
                        .await,
                ),
                Act::Resize(args) => Event::Resized(
                    self.fire(at, &at.method("resize"), args.clone()).await,
                    args,
                ),
            };
        }
        if lost > 0 {
            let _ = out.send(Output::InputLost { bytes: lost }).await;
        }
        wire
    }

    /// Sends one block call and waits (boundedly) for its answer. Awaiting is the ordering guarantee: the next call
    /// is not sent until this one has been answered.
    async fn fire(&self, at: &Block, method: &str, args: Value) -> Delivery {
        let payload = json!({"session_id": at.session, "block_id": at.block, "args": args});
        let (id, answer) = match self.ask(method, payload) {
            Ok(asked) => asked,
            Err(e) => {
                log::warn!("Rex input held: {e}");
                return Delivery::Refused;
            }
        };
        match self.answer(&id, answer).await {
            Ok(_) => Delivery::Ok,
            Err(e) => {
                log::warn!("Rex input failed: {e}");
                Delivery::Lost
            }
        }
    }
}

/// The session labelled (or with the id) `name`, made with one shell if missing, attached, and its `block` (else
/// its focused one) taken and sized.
async fn setup(
    link: &Link,
    name: &str,
    on: &On,
    cols: u16,
    rows: u16,
) -> Result<(String, Block), Error> {
    let naming = link.0.naming.lock().await;
    let list = link.call("session.list", json!({})).await?;
    let fresh = match on {
        On::Fresh { cwd } => cwd.as_deref(),
        On::Focused | On::Block(_) => None,
    };
    let find = |name: &str| {
        (list["sessions"].as_array()?.iter())
            .find(|s| s["label"] == name || s["session_id"] == name)
    };
    let name = match on {
        On::Fresh { .. } => std::iter::once(name.to_owned())
            .chain((2..).map(|n| format!("{name}-{n}")))
            .find(|n| find(n).is_none())
            .unwrap_or_default(),
        On::Focused | On::Block(_) => name.to_owned(),
    };
    let found = find(&name);
    // Asked for by id, it is still called by its label.
    let name = (found.and_then(|s| s["label"].as_str())).map_or(name, str::to_owned);
    let found = found
        .and_then(|s| s["session_id"].as_str())
        .map(str::to_owned);
    let session = match found {
        Some(id) => id,
        None if matches!(on, On::Block(_)) => {
            return Err(Error::Protocol(format!("session {name} is gone")));
        }
        None => {
            let made = link
                .call(
                    "session.create",
                    json!({"label": name, "initial_windows": [{"layout": shell(link.socket(), fresh)}]}),
                )
                .await?;
            text(&made, "session_id")?
        }
    };
    drop(naming);
    let view = link.attach(&session).await?;
    let active = view["active_window_id"].clone();
    let focused = view["windows"]
        .as_array()
        .and_then(|w| w.iter().find(|w| w["window_id"] == active).or(w.first()))
        .and_then(|w| w["focused_block_id"].as_str());
    let block = match on {
        On::Block(b) => Some(b.as_str()).filter(|b| blocks(&view).contains(*b)),
        On::Focused | On::Fresh { .. } => focused,
    }
    .map(str::to_owned);
    // An existing session whose last terminal closed has no block to focus: give it a window.
    // (An asked-for block, `On::Block`, is never invented.)
    let block = match block {
        Some(b) => Some(b),
        None if matches!(on, On::Focused | On::Fresh { .. }) => {
            let made = link
                .call(
                    "session.new_window",
                    json!({"session_id": session, "layout": shell(link.socket(), fresh)}),
                )
                .await?;
            made["block_ids"]
                .as_array()
                .and_then(|a| a.first())
                .and_then(|v| v.as_str())
                .map(str::to_owned)
        }
        None => None,
    }
    .ok_or_else(|| Error::Protocol("the session has no such terminal".into()))?;
    let at = Block::of(&view, session, block);
    link.call(
        "session.own_block",
        json!({"session_id": at.session, "block_ids": [at.block], "mode": "take"}),
    )
    .await?;
    let size = json!({"columns": cols, "rows": rows});
    match link.block(&at, &at.method("resize"), size).await {
        // A block that isn't Rex's own terminal may have no size of its own; its stream says whether it can be shown.
        Err(Error::Rex { code, .. }) if at.creator != TERMINAL => log::info!("no resize: {code}"),
        done => drop(done?),
    }
    Ok((name, at))
}

/// Says in the pane that block `at` has no terminal to show. It is not over: ending its pane would close it in Rex.
async fn unshown(at: &Block, out: &async_channel::Sender<Output>) -> String {
    let why = format!("Scute can't show this kind of block yet ({})", at.creator);
    let _ = out.send(Output::Bytes(why.clone().into_bytes())).await;
    why
}

/// Every value in `view`, itself first.
fn each(view: &Value) -> Vec<&Value> {
    let mut all = vec![view];
    let mut i = 0;
    while let Some(v) = all.get(i).copied() {
        match v {
            Value::Object(m) => all.extend(m.values()),
            Value::Array(a) => all.extend(a),
            Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
        }
        i += 1;
    }
    all
}

/// Every block a session's view names.
pub fn blocks(view: &Value) -> HashSet<String> {
    (each(view).into_iter())
        .filter_map(|v| v["block_id"].as_str().map(str::to_owned))
        .collect()
}

/// What a split opens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum New {
    /// A shell, started in the folder (at home without one).
    Shell(Option<PathBuf>),
    /// A block of this flavor (`Remote::flavors`), as it starts by itself.
    Block(String),
}

impl New {
    pub(crate) fn layout(&self, socket: &Path) -> Value {
        match self {
            New::Shell(cwd) => shell(socket, cwd.as_deref()),
            New::Block(flavor) => json!({"block": {"flavor": flavor}}),
        }
    }
}

/// A layout of one shell on the server at `socket`, started in `cwd` (at home when `None`). The chosen shell is asked
/// of this machine's server only: another's may not have it.
pub(crate) fn shell(socket: &Path, cwd: Option<&Path>) -> Value {
    let mut options = serde_json::Map::new();
    if let Some(dir) = cwd {
        options.insert("cwd".into(), json!(dir));
    }
    if default_socket().is_some_and(|s| s == socket) {
        let chosen = preferred().shell;
        let program = match chosen.is_empty() {
            true => scute_config::store::default_shell(),
            false => chosen.clone(),
        };
        // With a command, `shell` is what runs it: nothing does.
        match crate::local::command(&program) {
            Some(command) => {
                options.insert("shell".into(), json!("none"));
                options.insert("command".into(), json!(command));
            }
            None if chosen.is_empty() => {}
            None => {
                options.insert("shell".into(), json!(chosen));
            }
        }
    }
    match options.is_empty() {
        true => json!({"block": {"flavor": SHELL_FLAVOR}}),
        false => json!({"block": {"flavor": SHELL_FLAVOR, "options": options}}),
    }
}

pub fn open(
    socket: &Path,
    name: &str,
    on: &On,
    cols: u16,
    rows: u16,
    tuning: &Tuning,
) -> Result<Pane, Error> {
    let link = Link::get(socket, tuning)?;
    let (place, at) = runtime()?.block_on(setup(&link, name, on, cols, rows))?;
    let (out_tx, out_rx) = async_channel::bounded(OUT_CAP);
    let (in_tx, in_rx) = async_channel::bounded::<Input>(IN_CAP);
    let (side_tx, side_rx) = async_channel::bounded(SIDE_CAP);
    let reg = link.0.next.fetch_add(1, Ordering::Relaxed) + 1;
    lock(&link.0.blocks).insert(
        at.block.clone(),
        Reg {
            id: reg,
            session: at.session.clone(),
            side: side_tx.clone(),
        },
    );
    runtime()?.spawn(
        link.clone()
            .stream(at.clone(), reg, out_tx.clone(), (side_tx, side_rx)),
    );
    runtime()?.spawn(link.clone().input(at.clone(), in_rx, out_tx));
    Ok(Pane {
        input: in_tx,
        output: out_rx,
        answers: Answers::Server,
        place,
        remote: Some(crate::Remote { link, at }),
        pid: None,
    })
}
