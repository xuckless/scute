//! The Rex client against a fake server on a Unix socket: the control link keeps its client across a drop (the
//! second hello carries the first welcome's token), and a pane's data stream resumes by byte count.

use futures_util::{SinkExt, StreamExt};
use seesaw_session::{Backend, Link, LinkState, On, Output, Tuning, open};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::net::{UnixListener, UnixStream};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};
use tokio_tungstenite::tungstenite::protocol::CloseFrame;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;

const TOKEN_A: [u8; 16] = [0xaa; 16];

fn tuning() -> Tuning {
    Tuning {
        backoff_ms: vec![10],
        attempts: 5,
        resize_batch_ms: 5,
        ping_ms: 60_000,
        silence_ms: 60_000,
        connect_ms: 2000,
    }
}

fn welcome_bytes(token: [u8; 16], nonce: u64) -> Vec<u8> {
    [
        &[0x81][..],
        &token,
        &[0, 0, 0],
        &60_000u32.to_le_bytes(),
        &nonce.to_le_bytes(),
    ]
    .concat()
}

/// What the fake server saw: each control hello, and each data handshake.
#[derive(Default)]
struct Seen {
    hellos: Vec<Value>,
    data: Vec<Vec<u8>>,
}

/// A fake Rex at `socket`. With `drop_control`, the first control connection drops right after its welcome.
fn serve(socket: PathBuf, drop_control: bool) -> Arc<Mutex<Seen>> {
    let seen = Arc::new(Mutex::new(Seen::default()));
    let out = seen.clone();
    let _ = std::fs::remove_file(&socket);
    let (ready_tx, ready_rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime");
        rt.block_on(async move {
            let listener = UnixListener::bind(&socket).expect("bind");
            ready_tx.send(()).expect("ready");
            let mut controls = 0;
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    return;
                };
                let path = Arc::new(Mutex::new(String::new()));
                let p = path.clone();
                let ws = tokio_tungstenite::accept_hdr_async(
                    stream,
                    move |req: &Request, mut res: Response| {
                        *p.lock().expect("path") = req.uri().path().to_owned();
                        if let Some(proto) = req.headers().get("Sec-WebSocket-Protocol") {
                            res.headers_mut()
                                .insert("Sec-WebSocket-Protocol", proto.clone());
                        }
                        Ok(res)
                    },
                )
                .await
                .expect("accept");
                let path = path.lock().expect("path").clone();
                let seen = seen.clone();
                if path == "/api/control" {
                    controls += 1;
                    let drop_now = drop_control && controls == 1;
                    tokio::spawn(control(ws, seen, controls, drop_now));
                } else {
                    tokio::spawn(data(ws, seen));
                }
            }
        });
    });
    ready_rx.recv().expect("server up");
    out
}

async fn control(
    mut ws: WebSocketStream<UnixStream>,
    seen: Arc<Mutex<Seen>>,
    n: usize,
    drop_now: bool,
) {
    let Some(Ok(Message::Text(hello))) = ws.next().await else {
        return;
    };
    seen.lock()
        .expect("seen")
        .hellos
        .push(serde_json::from_str(&hello).expect("hello json"));
    let welcome = json!({"type": "welcome", "protocol": "rex.control.v1", "api_revision": 31,
        "limits": {"max_message_bytes": 1048576},
        "client": {"id": "client:1", "reconnect_token": format!("t{n}"), "resumed": n > 1}});
    ws.send(Message::text(welcome.to_string()))
        .await
        .expect("welcome");
    if drop_now {
        return; // dropped without a close frame, as a sleeping laptop would
    }
    // Each method's answer: the fake's whole server.
    let answers: &[(&str, Value)] = &[
        ("session.list", json!({"sessions": []})),
        ("session.create", json!({"session_id": "session:1"})),
        (
            "session.attach",
            json!({"view": {"revision": 1, "active_window_id": "w", "windows": [{"window_id": "w", "focused_block_id": "block:1"}]}}),
        ),
        ("session.view", json!({"revision": 3, "windows": []})),
        (
            "data.connect",
            json!({"ticket": "AAECAwQFBgcICQoLDA0ODw", "expires_in_ms": 60000}),
        ),
    ];
    while let Some(Ok(Message::Text(t))) = ws.next().await {
        let req: Value = serde_json::from_str(&t).expect("request json");
        let payload = answers
            .iter()
            .find(|(m, _)| req["method"] == *m)
            .map_or(json!({}), |(_, a)| a.clone());
        let res = json!({"type": "response", "id": req["id"], "seq": 0, "payload": payload});
        if ws.send(Message::text(res.to_string())).await.is_err() {
            return;
        }
        // Attached to `session:views`: view changes, out of revision order and repeated.
        if req["method"] == "session.attach" && req["payload"]["session_id"] == "session:views" {
            for (seq, revision) in (1..).zip(VIEW_EVENTS) {
                let ev = json!({"type": "event", "seq": seq, "payload": {"type": "session_event", "payload": {
                    "session_id": "session:views", "event": {"type": "session_view_changed", "payload": {"revision": revision}}}}});
                let _ = ws.send(Message::text(ev.to_string())).await;
            }
        }
    }
}

/// The view revisions the fake announces after an attach at revision 1; its `session.view` answers revision 3.
const VIEW_EVENTS: [u64; 5] = [1, 0, 3, 2, 3];

/// First data connection: welcome, `abc`, then a drop. A resume: welcome, `def`, then the stream ends (1000).
async fn data(mut ws: WebSocketStream<UnixStream>, seen: Arc<Mutex<Seen>>) {
    let Some(Ok(Message::Binary(hs))) = ws.next().await else {
        return;
    };
    seen.lock().expect("seen").data.push(hs.to_vec());
    ws.send(Message::binary(welcome_bytes(TOKEN_A, 5)))
        .await
        .expect("data welcome");
    if hs[0] == 0x01 {
        ws.send(Message::binary(b"abc".to_vec()))
            .await
            .expect("abc");
        return;
    }
    ws.send(Message::binary(b"def".to_vec()))
        .await
        .expect("def");
    let _ = ws
        .close(Some(CloseFrame {
            code: CloseCode::Normal,
            reason: "".into(),
        }))
        .await;
}

fn socket(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!(
        "seesaw-fake-rex-{}-{name}.sock",
        std::process::id()
    ))
}

fn wait_for(link: &Link, want: &LinkState) {
    let mut state = link.state();
    for _ in 0..200 {
        if &*state.borrow_and_update() == want {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("link never reached {want:?}; is {:?}", *state.borrow());
}

#[test]
fn control_link_comes_back_as_the_same_client() {
    let path = socket("control");
    let seen = serve(path.clone(), true);
    let link = Link::get(&path, &tuning()).expect("link");
    wait_for(&link, &LinkState::Connected);
    std::thread::sleep(Duration::from_millis(100));
    wait_for(&link, &LinkState::Connected);
    let hellos = &seen.lock().expect("seen").hellos;
    let tokens: Vec<Option<&str>> = hellos
        .iter()
        .map(|h| h["reconnect_token"].as_str())
        .collect();
    assert_eq!(&tokens[..2], &[None, Some("t1")]);
    assert!(
        hellos
            .iter()
            .all(|h| h["api_revision"] == 31 && h.to_string().len() < 512)
    );
    let _ = std::fs::remove_file(path);
}

#[test]
fn data_stream_resumes_by_byte_count() {
    let path = socket("data");
    let seen = serve(path.clone(), false);
    let backend = Backend::Rex {
        socket: path.clone(),
        label: "lane-rex-fake".into(),
        on: On::Focused,
        tuning: tuning(),
    };
    let pane = open(&backend, 80, 24).expect("pane");
    let mut got = Vec::new();
    while let Ok(o) = pane.output.recv_blocking() {
        let end = matches!(o, Output::Closed(_));
        got.push(o);
        if end {
            break;
        }
    }
    let want = vec![
        Output::Nonce(5),
        Output::Link(LinkState::Connected),
        Output::Bytes(b"abc".to_vec()),
        Output::Link(LinkState::Reconnecting { attempt: 1 }),
        Output::Link(LinkState::Connected),
        Output::Bytes(b"def".to_vec()),
        Output::Exited(None),
        Output::Link(LinkState::Gone("the program ended".into())),
        Output::Closed("the program ended".into()),
    ];
    assert_eq!(got, want);
    let data = &seen.lock().expect("seen").data;
    let resume: Vec<u8> = [&[0x02][..], &TOKEN_A, &3u64.to_le_bytes()].concat();
    assert_eq!((data[0][0], data[0].len()), (0x01, 17));
    assert_eq!(data[1], resume);
    let _ = std::fs::remove_file(path);
}

#[test]
fn view_changes_read_once_per_newer_revision() {
    let path = socket("views");
    serve(path.clone(), false);
    let link = Link::get(&path, &tuning()).expect("link");
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    let views: Vec<(String, Option<u64>)> = rt.block_on(async {
        link.attach("session:views").await.expect("attach");
        let notices = link.notices();
        let mut got = Vec::new();
        while let Ok(Ok(n)) = tokio::time::timeout(Duration::from_millis(300), notices.recv()).await
        {
            got.push((n.name, n.payload["revision"].as_u64()));
        }
        got
    });
    assert_eq!(views, vec![("session_view".to_owned(), Some(3))]);
    let _ = std::fs::remove_file(path);
}
