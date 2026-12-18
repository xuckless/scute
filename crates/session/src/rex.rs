//! A Rex client, written against Rex's published API (`GET /api/help`, `/llms.txt`; API revision 31).
//!
//! One control connection per server, shared by every pane on it (the API asks a client for one, kept open while
//! it runs), and one data connection per pane. Both live on one small tokio runtime. The control connection keeps
//! its client across drops with the welcome's reconnect token and comes back with backoff; a data connection
//! resumes its stream by byte count, or starts a new one (a fresh snapshot) when the server can't resume it.
//!
//! How Seesaw maps onto Rex (sessions, windows as tabs, blocks as panes) is written at `open_pane` in the app's
//! `shell.rs`; `wire::windows` reads a session's view into tabs and splits.

//! inside one session (`session.view`) are read by `Link::view` for the app to follow.

use crate::wire::{self, Next, Route};
use crate::{Answers, Error, Input, LinkState, On, Output, Pane, Tuning};
use base64::Engine as _;
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Duration;
// The one place Rex's transport is named: a Unix socket. Windows has none, so Rex is not offered there (see
// `default_socket`) and the local backend is used.
#[cfg(not(unix))]
use tokio::io::DuplexStream as Stream;
#[cfg(unix)]
use tokio::net::UnixStream as Stream;
use tokio::sync::{mpsc, oneshot, watch};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::{Message, client::IntoClientRequest, http::HeaderValue};

const SHELL_FLAVOR: &str = "com.superlogical.terminal.shell";

/// Where a personal Rex server listens on this machine.
pub fn default_socket() -> Option<PathBuf> {
    if cfg!(not(unix)) {
        return None;
    }
    if let Ok(s) = std::env::var("REX_SERVER") {
        return Some(PathBuf::from(s.trim_start_matches("unix://")));
    }
    let dir = std::env::var_os("XDG_RUNTIME_DIR")?;
    Some(PathBuf::from(dir).join("rex/server.sock"))
}

/// The runtime every Rex connection of this process runs on.
pub(crate) fn runtime() -> Result<&'static tokio::runtime::Runtime, Error> {
    static RT: OnceLock<Result<tokio::runtime::Runtime, String>> = OnceLock::new();
    RT.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("seesaw-rex")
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

#[cfg(unix)]
async fn dial(socket: &Path) -> std::io::Result<Stream> {
    Stream::connect(socket).await
}

#[cfg(not(unix))]
async fn dial(_socket: &Path) -> std::io::Result<Stream> {
    Err(std::io::ErrorKind::Unsupported.into())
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

/// A block of a session: where block methods and data connections go.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Block {
    pub session: String,
    pub block: String,
}

/// The live control connection under one lock: its outbox and the answers owed on it. Inserting a
/// pending request and sending it are atomic against teardown clearing both, so no caller can be
/// stranded waiting on a dead connection's channel.
struct Conn {
    /// `None` while reconnecting.
    outbox: Option<mpsc::UnboundedSender<Message>>,
    pending: HashMap<String, oneshot::Sender<Result<Value, Error>>>,
}

struct Shared {
    socket: PathBuf,
    tuning: Tuning,
    conn: Mutex<Conn>,
    next: AtomicU64,
    /// Each shown block's pane, for its block events, keyed with the registration that owns it: a
    /// dying stream removes only its own entry, never a newer pane's for the same block.
    blocks: Mutex<HashMap<String, (u64, async_channel::Sender<Output>)>>,
    /// Sessions we attached, attached again when the server forgot our client.
    sessions: Mutex<HashSet<String>>,
    /// The newest view revision we hold of each attached session.
    revisions: Mutex<HashMap<String, u64>>,
    notices: (
        async_channel::Sender<Notice>,
        async_channel::Receiver<Notice>,
    ),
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

/// The control connection to one Rex server, shared by every pane on it.
#[derive(Clone)]
pub struct Link(Arc<Shared>);

impl Link {
    /// The link to `socket`, connecting on first use. Fails when no Rex answers there, or it speaks no revision of ours.
    pub fn get(socket: &Path, tuning: &Tuning) -> Result<Link, Error> {
        static LINKS: OnceLock<Mutex<HashMap<PathBuf, Link>>> = OnceLock::new();
        let links = LINKS.get_or_init(Mutex::default);
        if let Some(l) = lock(links).get(socket)
            && !matches!(*l.0.state.borrow(), LinkState::Gone(_))
        {
            return Ok(l.clone());
        }
        // Degenerate settings (0 = off, huge = overflow) are sanitised once, here.
        let mut tuning = tuning.clone();
        tuning.ping_ms = tuning.ping_ms.min(86_400_000);
        tuning.silence_ms = tuning.silence_ms.min(86_400_000);
        tuning.resize_batch_ms = tuning.resize_batch_ms.min(60_000);
        tuning.connect_ms = tuning.connect_ms.clamp(1, 86_400_000);
        let link = Link(Arc::new(Shared {
            socket: socket.to_owned(),
            tuning,
            conn: Mutex::new(Conn {
                outbox: None,
                pending: HashMap::new(),
            }),
            next: AtomicU64::new(0),
            blocks: Mutex::default(),
            sessions: Mutex::default(),
            revisions: Mutex::default(),
            notices: async_channel::unbounded(),
            state: watch::channel(LinkState::Reconnecting { attempt: 0 }).0,
        }));
        let (ready_tx, ready_rx) = oneshot::channel();
        runtime()?.spawn(link.clone().keep(ready_tx));
        // In the map before the wait: concurrent callers join this attempt instead of connecting twice.
        lock(links).insert(socket.to_owned(), link.clone());
        let connect_ms = link.0.tuning.connect_ms;
        let waited = runtime()?.block_on(async {
            tokio::time::timeout(Duration::from_millis(connect_ms), ready_rx).await
        });
        let drop_mine = |link: &Link| {
            let mut links = lock(links);
            if links.get(socket).is_some_and(|l| Arc::ptr_eq(&l.0, &link.0)) {
                links.remove(socket);
            }
        };
        match waited {
            Ok(Ok(Ok(()))) => Ok(link),
            Ok(Ok(Err(e))) => {
                drop_mine(&link);
                Err(e)
            }
            Ok(Err(_)) => {
                drop_mine(&link);
                Err(Error::Protocol("Rex link ended".into()))
            }
            // Timed out, but the attempt lives on: the next caller joins it rather than duplicating it.
            Err(_) => Err(Error::Protocol("Rex didn't answer in time".into())),
        }
    }

    /// The server's socket.
    pub fn socket(&self) -> &Path {
        &self.0.socket
    }

    /// The app's end of Rex's notices. Every clone shares one queue.
    pub fn notices(&self) -> async_channel::Receiver<Notice> {
        self.0.notices.1.clone()
    }

    /// The link's state now, and a way to watch it change.
    pub fn state(&self) -> watch::Receiver<LinkState> {
        self.0.state.subscribe()
    }

    /// Calls `method`, waiting for its answer. Runs on our runtime, so any executor can await it.
    pub async fn call(&self, method: &str, payload: Value) -> Result<Value, Error> {
        let answer = self.ask(method, payload)?;
        let method = method.to_owned();
        on_rex(async move {
            // A silent-but-connected server must not hang the caller for ever.
            match tokio::time::timeout(Duration::from_secs(30), answer).await {
                Ok(r) => r.map_err(|_| Error::Protocol(format!("no answer to {method}")))?,
                Err(_) => Err(Error::Protocol(format!("no answer to {method} in time"))),
            }
        })
        .await
    }

    /// Sends a request now and hands back where its answer will come. Requests leave in the order they are asked,
    /// on one socket, so a caller that doesn't wait still keeps them in order.
    fn ask(
        &self,
        method: &str,
        payload: Value,
    ) -> Result<oneshot::Receiver<Result<Value, Error>>, Error> {
        let id = (self.0.next.fetch_add(1, Ordering::Relaxed) + 1).to_string();
        let (tx, rx) = oneshot::channel();
        let req = json!({"type": "request", "id": id, "method": method, "payload": payload});
        // Insert and send under the one lock teardown takes: either the request is on the live
        // connection (and will be answered or cleared with it), or it is refused now.
        let mut conn = lock(&self.0.conn);
        let Some(outbox) = conn.outbox.clone() else {
            return Err(Error::Protocol("Rex is reconnecting".into()));
        };
        conn.pending.insert(id.clone(), tx);
        if outbox.send(Message::text(req.to_string())).is_err() {
            conn.pending.remove(&id);
            return Err(Error::Protocol("control connection closed".into()));
        }
        Ok(rx)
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
        let panes: Vec<_> = lock(&self.0.blocks)
            .values()
            .map(|(_, s)| s.clone())
            .collect();
        for p in panes {
            let _ = p.try_send(Output::Link(s.clone()));
        }
    }

    /// Keeps the control connection: connect, serve until it drops, wait, connect again with our token.
    async fn keep(self, ready: oneshot::Sender<Result<(), Error>>) {
        let mut ready = Some(ready);
        let mut token: Option<String> = None;
        let mut attempt = 0;
        loop {
            match self.connect(token.as_deref()).await {
                Ok((ws, w)) => {
                    // The newest welcome's token is the token, or none: a stale one is not resent.
                    token = w.token;
                    if let Some(r) = ready.take() {
                        let _ = r.send(Ok(()));
                    }
                    let up = std::time::Instant::now();
                    self.serve(ws, w.resumed).await;
                    // Only a connection that lived counts as success toward the attempt budget:
                    // a server that welcomes then drops must still exhaust it and give up.
                    if up.elapsed() >= STABLE {
                        attempt = 0;
                    }
                }
                Err(e) => {
                    if let Some(r) = ready.take() {
                        let _ = r.send(Err(e));
                        self.set(LinkState::Gone("no Rex".into()));
                        return;
                    }
                }
            }
            attempt += 1;
            if attempt > self.0.tuning.attempts {
                self.set(LinkState::Gone("Rex is gone".into()));
                return;
            }
            self.set(LinkState::Reconnecting { attempt });
            let wait = wire::backoff(&self.0.tuning.backoff_ms, attempt);
            tokio::time::sleep(Duration::from_millis(wait)).await;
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
    /// events. A connection silent for longer than `silence_ms` counts as dropped (a sleep, a dead server).
    async fn serve(&self, ws: Ws, resumed: bool) {
        let (mut sink, mut stream) = ws.split();
        let (send, mut outbox) = mpsc::unbounded_channel::<Message>();
        lock(&self.0.conn).outbox = Some(send);
        self.set(LinkState::Connected);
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
        if !resumed {
            let again: Vec<String> = lock(&self.0.sessions).iter().cloned().collect();
            let link = self.clone();
            tokio::spawn(async move {
                for s in again {
                    if let Err(e) = link.attach(&s).await {
                        log::warn!("Rex: {s} not attached again: {e}");
                    }
                }
            });
        }
        // silence_ms 0 turns the silence timeout off (a day stands in for never).
        let silence = match self.0.tuning.silence_ms {
            0 => Duration::from_secs(86_400),
            ms => Duration::from_millis(ms),
        };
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
                Some("event") => self.dispatch(&v["payload"]).await,
                _ => {} // unknown types are skipped, as the API asks
            }
        }
        writer.abort();
        // Answers to what was in flight are lost with the connection.
        let mut conn = lock(&self.0.conn);
        conn.outbox = None;
        conn.pending.clear();
    }

    async fn dispatch(&self, event: &Value) {
        match wire::route(event) {
            Route::Block {
                block,
                name,
                payload,
            } => {
                let pane = lock(&self.0.blocks).get(&block).map(|(_, s)| s.clone());
                if let Some(p) = pane {
                    let _ = p.send(Output::Event { name, payload }).await;
                }
            }
            // We make no calls on other servers for Rex; say so at once rather than let the action wait.
            Route::App { name, payload, .. } if name == "client_call_requested" => {
                let id = payload["call_id"].as_str().unwrap_or_default();
                let no = json!({"call_id": id, "error": {"code": "not_supported", "message": "Seesaw makes no calls for Rex"}});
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
                tokio::spawn(async move {
                    let view = link
                        .call("session.view", json!({"session_id": session}))
                        .await;
                    match view {
                        Ok(view) if link.hold(&session, &view) => {
                            let _ = link.0.notices.0.try_send(Notice {
                                name: "session_view".into(),
                                session: Some(session),
                                payload: view,
                            });
                        }
                        Ok(_) => {}
                        Err(e) => log::warn!("Rex view: {e}"),
                    }
                });
            }
            Route::App {
                name,
                session,
                payload,
            } => {
                let _ = self.0.notices.0.try_send(Notice {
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
    async fn stream(self, at: Block, reg: u64, out: async_channel::Sender<Output>) {
        let mut count: u64 = 0;
        let mut token: Option<[u8; 16]> = None;
        let mut attempt = 0;
        // A data connection silent this long counts as dropped (0 = off, as in `serve`); ping/pong
        // frames count as signs of life, so an idle terminal is unaffected.
        let silence = match self.0.tuning.silence_ms {
            0 => Duration::from_secs(86_400),
            ms => Duration::from_millis(ms),
        };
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
                    loop {
                        let msg = tokio::select! {
                            m = tokio::time::timeout(silence, ws.next()) => match m {
                                Ok(m) => m,
                                Err(_) => None,
                            },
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
                    }
                    if dropped {
                        let _ = ws.close(None).await;
                        break "the pane went away".to_owned();
                    }
                    // As in `keep`: only a stream that lived resets the retry budget.
                    if up.elapsed() >= STABLE {
                        attempt = 0;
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
            if blocks.get(&at.block).is_some_and(|(id, _)| *id == reg) {
                blocks.remove(&at.block);
            }
        }
        let _ = out.send(Output::Link(LinkState::Gone(why.clone()))).await;
        let _ = out.send(Output::Closed(why)).await;
    }

    /// Our keys go in as writes, sizes as resizes. Writes go chunked (no one request may pass the
    /// server's message limit, or it drops the shared control connection) and each waits its answer
    /// before the next: `terminal.write` carries no ordering guarantee, so concurrent writes could
    /// land swapped. Keys arriving meanwhile queue in the channel and drain as the next write.
    /// Sizes gather for `resize_batch_ms` so a dragged split sends one resize per beat, not per frame.
    async fn input(self, at: Block, input: async_channel::Receiver<Input>) {
        let batch = Duration::from_millis(self.0.tuning.resize_batch_ms);
        // The size we last asked for (sent again whenever we claim the block back), and when a gathered one goes.
        let mut last: Option<Value> = None;
        let mut due: Option<tokio::time::Instant> = None;
        loop {
            let next = match due {
                Some(when) => match tokio::time::timeout_at(when, input.recv()).await {
                    Ok(i) => i.ok(),
                    Err(_) => {
                        if let Some(args) = &last {
                            self.fire(&at, "com.superlogical.terminal.resize", args.clone())
                                .await;
                        }
                        due = None;
                        continue;
                    }
                },
                None => input.recv().await.ok(),
            };
            let Some(first) = next else { break };
            let mut keys: Vec<u8> = Vec::new();
            let mut next = Some(first);
            while let Some(i) = next {
                match i {
                    Input::Bytes(b) => keys.extend_from_slice(&b),
                    Input::Resize {
                        cols,
                        rows,
                        cell_w,
                        cell_h,
                    } => {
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
                    Input::Claim => {
                        // Another client of this session may have taken the block (and its size) meanwhile.
                        let take = json!({"session_id": at.session, "block_ids": [at.block], "mode": "take"});
                        if let Err(e) = self.ask("session.own_block", take) {
                            log::warn!("Rex claim failed: {e}");
                        }
                        due = Some(tokio::time::Instant::now());
                    }
                }
                next = input.try_recv().ok();
            }
            // Rex's write takes text; our encoded keys and pastes are UTF-8 already. 8 KiB chunks:
            // JSON escaping can grow a chunk several-fold, and the server only promises ≥64 KiB.
            for chunk in keys.chunks(8192) {
                self.fire(
                    &at,
                    "com.superlogical.terminal.write",
                    json!({"data": String::from_utf8_lossy(chunk)}),
                )
                .await;
            }
        }
    }

    /// Sends one block call and waits (boundedly) for its answer, logging failure. Awaiting is the
    /// ordering guarantee: the next call is not sent until this one has been answered.
    async fn fire(&self, at: &Block, method: &str, args: Value) {
        let payload = json!({"session_id": at.session, "block_id": at.block, "args": args});
        match self.ask(method, payload) {
            Ok(answer) => {
                match tokio::time::timeout(Duration::from_secs(30), answer).await {
                    Ok(Ok(Ok(_))) => {}
                    Ok(Ok(Err(e))) => log::warn!("Rex input failed: {e}"),
                    Ok(Err(_)) => log::warn!("Rex input failed: connection closed"),
                    Err(_) => log::warn!("Rex input failed: no answer in time"),
                }
            }
            Err(e) => log::warn!("Rex input failed: {e}"),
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
    let list = link.call("session.list", json!({})).await?;
    let find = |name: &str| {
        (list["sessions"].as_array()?.iter())
            .find(|s| s["label"] == name || s["session_id"] == name)
    };
    let name = match on {
        On::Fresh => std::iter::once(name.to_owned())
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
                    json!({"label": name, "initial_windows": [{"layout": {"block": {"flavor": SHELL_FLAVOR}}}]}),
                )
                .await?;
            text(&made, "session_id")?
        }
    };
    let view = link.attach(&session).await?;
    let active = view["active_window_id"].clone();
    let focused = view["windows"]
        .as_array()
        .and_then(|w| w.iter().find(|w| w["window_id"] == active).or(w.first()))
        .and_then(|w| w["focused_block_id"].as_str());
    let block = match on {
        On::Block(b) => Some(b.as_str()).filter(|b| blocks(&view).contains(*b)),
        On::Focused | On::Fresh => focused,
    }
    .map(str::to_owned);
    // An existing session whose last terminal closed has no block to focus: give it a window.
    // (An asked-for block, `On::Block`, is never invented.)
    let block = match block {
        Some(b) => Some(b),
        None if matches!(on, On::Focused | On::Fresh) => {
            let made = link
                .call(
                    "session.new_window",
                    json!({"session_id": session, "layout": {"block": {"flavor": SHELL_FLAVOR}}}),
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
    let at = Block { session, block };
    link.call(
        "session.own_block",
        json!({"session_id": at.session, "block_ids": [at.block], "mode": "take"}),
    )
    .await?;
    link.block(
        &at,
        "com.superlogical.terminal.resize",
        json!({"columns": cols, "rows": rows}),
    )
    .await?;
    Ok((name, at))
}

/// Every block a session's view names.
pub(crate) fn blocks(view: &Value) -> HashSet<String> {
    let mut found = HashSet::new();
    let mut look = vec![view];
    while let Some(v) = look.pop() {
        if let Some(b) = v["block_id"].as_str() {
            found.insert(b.to_owned());
        }
        match v {
            Value::Object(m) => look.extend(m.values()),
            Value::Array(a) => look.extend(a),
            _ => {}
        }
    }
    found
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
    let (out_tx, out_rx) = async_channel::unbounded();
    let (in_tx, in_rx) = async_channel::unbounded::<Input>();
    let reg = link.0.next.fetch_add(1, Ordering::Relaxed) + 1;
    lock(&link.0.blocks).insert(at.block.clone(), (reg, out_tx.clone()));
    runtime()?.spawn(link.clone().stream(at.clone(), reg, out_tx));
    runtime()?.spawn(link.clone().input(at.clone(), in_rx));
    Ok(Pane {
        input: in_tx,
        output: out_rx,
        answers: Answers::Server,
        place,
        remote: Some(crate::Remote { link, at }),
        pid: None,
    })
}
