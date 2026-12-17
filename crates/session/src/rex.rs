//! A Rex client, written against Rex's published API (`GET /api/help`, `/llms.txt`; API revision 31).
//! One control WebSocket for calls and events, one data WebSocket for the block's bytes. Both run on one
//! tokio thread per pane.

use crate::{Answers, Error, Input, Output, Pane};
use base64::Engine as _;
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tokio::net::UnixStream;
use tokio::sync::{mpsc, oneshot};
use tokio_tungstenite::tungstenite::{Message, client::IntoClientRequest, http::HeaderValue};

const API_REVISION: u32 = 31;
const CONTROL: &str = "rex.control.v1";
const TERMINAL: &str = "rex.data.terminal.v1";
const SHELL_FLAVOR: &str = "com.superlogical.terminal.shell";

/// Where a personal Rex server listens on this machine.
pub fn default_socket() -> Option<PathBuf> {
    if let Ok(s) = std::env::var("REX_SERVER") {
        return Some(PathBuf::from(s.trim_start_matches("unix://")));
    }
    let dir = std::env::var_os("XDG_RUNTIME_DIR")?;
    Some(PathBuf::from(dir).join("rex/server.sock"))
}

type Pending = Arc<Mutex<HashMap<String, oneshot::Sender<Result<Value, Error>>>>>;

/// The control connection: send requests, match responses by id.
#[derive(Clone)]
struct Control {
    send: mpsc::UnboundedSender<Message>,
    pending: Pending,
    next: Arc<Mutex<u64>>,
}

impl Control {
    async fn call(&self, method: &str, payload: Value) -> Result<Value, Error> {
        let answer = self.ask(method, payload)?;
        answer
            .await
            .map_err(|_| Error::Protocol(format!("no answer to {method}")))?
    }

    /// Sends a request now and hands back where its answer will come. Requests leave in the order they are asked,
    /// on one socket, so a caller that doesn't wait still keeps them in order.
    fn ask(
        &self,
        method: &str,
        payload: Value,
    ) -> Result<oneshot::Receiver<Result<Value, Error>>, Error> {
        let id = {
            let mut n = self
                .next
                .lock()
                .map_err(|_| Error::Protocol("lock poisoned".into()))?;
            *n += 1;
            n.to_string()
        };
        let (tx, rx) = oneshot::channel();
        self.pending
            .lock()
            .map_err(|_| Error::Protocol("lock poisoned".into()))?
            .insert(id.clone(), tx);
        let req = json!({"type": "request", "id": id, "method": method, "payload": payload});
        self.send
            .send(Message::text(req.to_string()))
            .map_err(|_| Error::Protocol("control connection closed".into()))?;
        Ok(rx)
    }

    /// A terminal block method, with its own arguments under `args`.
    async fn block(&self, at: &Block, method: &str, args: Value) -> Result<Value, Error> {
        self.call(
            &format!("com.superlogical.terminal.{method}"),
            json!({"session_id": at.session, "block_id": at.block, "args": args}),
        )
        .await
    }
}

#[derive(Clone, Debug)]
struct Block {
    session: String,
    block: String,
}

async fn websocket(
    socket: &Path,
    path: &str,
    protocol: &str,
) -> Result<tokio_tungstenite::WebSocketStream<UnixStream>, Error> {
    let stream = UnixStream::connect(socket).await?;
    // Over a Unix socket any host name works.
    let mut req = format!("ws://localhost{path}").into_client_request()?;
    req.headers_mut().insert(
        "Sec-WebSocket-Protocol",
        HeaderValue::from_str(protocol).map_err(|e| Error::Protocol(e.to_string()))?,
    );
    let (ws, _) = tokio_tungstenite::client_async(req, stream).await?;
    Ok(ws)
}

fn field<'a>(v: &'a Value, path: &[&str]) -> Result<&'a Value, Error> {
    path.iter()
        .try_fold(v, |v, k| v.get(k))
        .ok_or_else(|| Error::Protocol(format!("missing {}", path.join("."))))
}
fn text(v: &Value, path: &[&str]) -> Result<String, Error> {
    field(v, path)?
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| Error::Protocol(format!("{} is not text", path.join("."))))
}

pub fn open(socket: &Path, label: &str, cols: u16, rows: u16) -> Result<Pane, Error> {
    let (out_tx, out_rx) = async_channel::unbounded();
    let (in_tx, in_rx) = async_channel::unbounded::<Input>();
    let (ready_tx, ready_rx) = std::sync::mpsc::channel::<Result<(), Error>>();
    let socket = socket.to_owned();
    let label = label.to_owned();
    let place = label.clone();
    std::thread::Builder::new()
        .name("seesaw-rex".into())
        .spawn(move || {
            let rt = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(rt) => rt,
                Err(e) => {
                    let _ = ready_tx.send(Err(e.into()));
                    return;
                }
            };
            rt.block_on(async move {
                let why = match run(
                    &socket,
                    &label,
                    cols,
                    rows,
                    out_tx.clone(),
                    in_rx,
                    &ready_tx,
                )
                .await
                {
                    Ok(()) => "closed".to_owned(),
                    Err(e) => {
                        let message = e.to_string();
                        let _ = ready_tx.send(Err(e));
                        message
                    }
                };
                let _ = out_tx.send(Output::Closed(why)).await;
            });
        })?;
    ready_rx
        .recv()
        .map_err(|_| Error::Protocol("Rex thread ended".into()))??;
    Ok(Pane {
        input: in_tx,
        output: out_rx,
        answers: Answers::Server,
        place,
    })
}

async fn run(
    socket: &Path,
    label: &str,
    cols: u16,
    rows: u16,
    out: async_channel::Sender<Output>,
    input: async_channel::Receiver<Input>,
    ready: &std::sync::mpsc::Sender<Result<(), Error>>,
) -> Result<(), Error> {
    // Control connection: hello, welcome, then requests and events.
    let ws = websocket(socket, "/api/control", CONTROL).await?;
    let (mut sink, mut stream) = ws.split();
    let hello = json!({
        "type": "hello", "api_revision": API_REVISION, "api_min_revision": API_REVISION,
        "client": {"kind": "app", "platform": std::env::consts::OS, "name": "Seesaw", "version": env!("CARGO_PKG_VERSION")},
    });
    sink.send(Message::text(hello.to_string())).await?;
    let welcome: Value = match stream.next().await {
        Some(Ok(Message::Text(t))) => {
            serde_json::from_str(&t).map_err(|e| Error::Protocol(e.to_string()))?
        }
        other => return Err(Error::Protocol(format!("no welcome: {other:?}"))),
    };
    if welcome["type"] != "welcome" || welcome["protocol"] != CONTROL {
        return Err(Error::Protocol(format!("unexpected welcome: {welcome}")));
    }

    let (send, mut outbox) = mpsc::unbounded_channel::<Message>();
    let control = Control {
        send,
        pending: Arc::default(),
        next: Arc::default(),
    };
    tokio::spawn(async move {
        while let Some(m) = outbox.recv().await {
            if sink.send(m).await.is_err() {
                break;
            }
        }
    });
    let pending = control.pending.clone();
    let events = out.clone();
    tokio::spawn(async move {
        while let Some(Ok(msg)) = stream.next().await {
            let Message::Text(t) = msg else { continue };
            let Ok(v) = serde_json::from_str::<Value>(&t) else {
                continue;
            };
            match v["type"].as_str() {
                Some("response") => {
                    let id = v["id"].as_str().unwrap_or_default().to_owned();
                    let answer = match v.get("error") {
                        Some(e) if !e.is_null() => Err(Error::Rex {
                            code: e["code"].as_str().unwrap_or("unknown").into(),
                            message: e["message"].as_str().unwrap_or_default().into(),
                        }),
                        _ => Ok(v.get("payload").cloned().unwrap_or(Value::Null)),
                    };
                    let waiter = pending.lock().ok().and_then(|mut p| p.remove(&id));
                    if let Some(w) = waiter {
                        let _ = w.send(answer);
                    }
                }
                Some("event") => {
                    // Block events arrive as session_event → block_event; the rest we skip for now.
                    let ev = &v["payload"];
                    let inner = &ev["payload"]["event"];
                    if ev["type"] == "session_event" && inner["type"] == "block_event" {
                        let p = &inner["payload"];
                        let name = p["name"].as_str().unwrap_or_default().to_owned();
                        let payload = p.get("payload").cloned().unwrap_or(Value::Null);
                        let _ = events.send(Output::Event { name, payload }).await;
                    }
                }
                _ => {} // unknown types are skipped, as the API asks
            }
        }
    });

    // Find or make the session, attach, take the block.
    let list = control.call("session.list", json!({})).await?;
    let found = field(&list, &["sessions"])?
        .as_array()
        .and_then(|s| s.iter().find(|s| s["label"] == label))
        .and_then(|s| s["session_id"].as_str())
        .map(str::to_owned);
    let session = match found {
        Some(id) => id,
        None => {
            let made = control
                .call(
                    "session.create",
                    json!({"label": label, "initial_windows": [{"layout": {"block": {"flavor": SHELL_FLAVOR}}}]}),
                )
                .await?;
            text(&made, &["session_id"])?
        }
    };
    let attached = control
        .call("session.attach", json!({"session_id": session}))
        .await?;
    let view = field(&attached, &["view"])?;
    let active = view["active_window_id"].clone();
    let block = view["windows"]
        .as_array()
        .and_then(|w| w.iter().find(|w| w["window_id"] == active).or(w.first()))
        .and_then(|w| w["focused_block_id"].as_str())
        .map(str::to_owned)
        .ok_or_else(|| Error::Protocol("the session has no terminal".into()))?;
    let at = Block {
        session: session.clone(),
        block: block.clone(),
    };
    control
        .call(
            "session.own_block",
            json!({"session_id": session, "block_ids": [block], "mode": "take"}),
        )
        .await?;
    control
        .block(&at, "resize", json!({"columns": cols, "rows": rows}))
        .await?;

    // Data connection: ticket, HELLO, WELCOME, then the stream.
    let ticket = control
        .call(
            "data.connect",
            json!({"session_id": at.session, "block_id": at.block, "data_ref_id": "terminal", "subprotocol": TERMINAL}),
        )
        .await?;
    let ticket = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(text(&ticket, &["ticket"])?)
        .map_err(|e| Error::Protocol(format!("ticket: {e}")))?;
    let mut data = websocket(socket, "/api/data", TERMINAL).await?;
    let mut hello = vec![0x01];
    hello.extend_from_slice(&ticket);
    data.send(Message::binary(hello)).await?;
    let welcome = match data.next().await {
        Some(Ok(Message::Binary(b))) => b,
        other => return Err(Error::Protocol(format!("no data welcome: {other:?}"))),
    };
    if welcome.first() == Some(&0x82) {
        return Err(Error::Protocol(format!(
            "data connection refused, reason {:?}",
            welcome.get(1)
        )));
    }
    if welcome.len() != 32 || welcome[0] != 0x81 {
        return Err(Error::Protocol("malformed data welcome".into()));
    }
    let nonce = u64::from_le_bytes(
        welcome[24..32]
            .try_into()
            .map_err(|_| Error::Protocol("nonce".into()))?,
    );
    out.send(Output::Nonce(nonce))
        .await
        .map_err(|_| Error::Protocol("app closed".into()))?;
    let _ = ready.send(Ok(()));

    // Input: our encoded keys go in as writes, sizes as resizes. Nothing waits for Rex's answer before the next key:
    // a held key repeats faster than a round trip, and waiting made typing trail the keyboard and catch up in bursts.
    // What has piled up meanwhile goes as one write. Answers are only read for errors.
    let writer = control.clone();
    let target = at.clone();
    tokio::spawn(async move {
        let block = |method: &str, args: Value| {
            let payload =
                json!({"session_id": target.session, "block_id": target.block, "args": args});
            match writer.ask(&format!("com.superlogical.terminal.{method}"), payload) {
                Ok(answer) => {
                    tokio::spawn(async move {
                        if let Ok(Err(e)) = answer.await {
                            eprintln!("seesaw: Rex input failed: {e}");
                        }
                    });
                }
                Err(e) => eprintln!("seesaw: Rex input failed: {e}"),
            }
        };
        // The size we last asked for, asked again whenever we claim the block back.
        let mut last: Option<Value> = None;
        while let Ok(first) = input.recv().await {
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
                        if !keys.is_empty() {
                            block("write", json!({"data": String::from_utf8_lossy(&keys)}));
                            keys.clear();
                        }
                        let mut args = json!({"columns": cols, "rows": rows});
                        if cell_w > 0 && cell_h > 0 {
                            args["cell_width_px"] = cell_w.into();
                            args["cell_height_px"] = cell_h.into();
                        }
                        block("resize", args.clone());
                        last = Some(args);
                    }
                    Input::Claim => {
                        if !keys.is_empty() {
                            block("write", json!({"data": String::from_utf8_lossy(&keys)}));
                            keys.clear();
                        }
                        // Another client of this session may have taken the block (and its size) meanwhile.
                        if let Err(e) = writer.ask(
                            "session.own_block",
                            json!({"session_id": target.session, "block_ids": [target.block], "mode": "take"}),
                        ) {
                            eprintln!("seesaw: Rex input failed: {e}");
                        }
                        if let Some(args) = &last {
                            block("resize", args.clone());
                        }
                    }
                }
                next = input.try_recv().ok();
            }
            if !keys.is_empty() {
                block("write", json!({"data": String::from_utf8_lossy(&keys)}));
            }
        }
    });

    while let Some(msg) = data.next().await {
        match msg? {
            Message::Binary(b) => {
                if out.send(Output::Bytes(b.to_vec())).await.is_err() {
                    break;
                }
            }
            Message::Close(_) => break,
            _ => {}
        }
    }
    Ok(())
}
