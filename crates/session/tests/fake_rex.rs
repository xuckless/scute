//! The Rex client against a fake server on a Unix socket: the control link keeps its client across a drop (the
//! second hello carries the first welcome's token), and a pane's data stream resumes by byte count.

#![cfg(unix)]

use futures_util::{SinkExt, StreamExt};
use scute_session::{
    Backend, Input, Killed, Link, LinkState, On, Output, Tuning, open, open_first,
};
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

/// What the fake server saw: each control hello and request, and each data handshake.
#[derive(Default)]
struct Seen {
    hellos: Vec<Value>,
    requests: Vec<Value>,
    data: Vec<Vec<u8>>,
}

/// How the fake misbehaves; the default is a steady server.
#[derive(Clone, Copy, Default)]
struct Fake {
    /// The first control connection drops right after its welcome.
    drop_after_welcome: bool,
    /// The first control connection drops, unanswered, at its first request of this method.
    drop_on: Option<&'static str>,
    /// Reconnections are welcomed as new clients (`resumed: false`).
    fresh: bool,
    /// How long a later connection's welcome waits.
    slow_welcome: Duration,
    /// Its block is a plugin's, with this much of a terminal.
    plugin: Option<Plugin>,
    /// The process id of its block's shell.
    shell: Option<u32>,
    /// Its block's stream stays open, as a shell that runs on.
    running: bool,
}

/// How far a plugin's block (made by `PLUGIN`) is a terminal.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Plugin {
    Terminal,
    /// It takes no size, and its stream closes with 1008: no such data.
    NoStream,
    /// It takes no size, and `data.connect` says `not_found`.
    NoData,
}

const PLUGIN: &str = "com.example.files";

/// A fake Rex at `socket`.
fn serve(socket: PathBuf, fake: Fake) -> Arc<Mutex<Seen>> {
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
                    tokio::spawn(control(ws, seen, controls, fake));
                } else {
                    tokio::spawn(data(ws, seen, fake));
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
    fake: Fake,
) {
    let Some(Ok(Message::Text(hello))) = ws.next().await else {
        return;
    };
    seen.lock()
        .expect("seen")
        .hellos
        .push(serde_json::from_str(&hello).expect("hello json"));
    if n > 1 {
        tokio::time::sleep(fake.slow_welcome).await;
    }
    let welcome = json!({"type": "welcome", "protocol": "rex.control.v1", "api_revision": 31,
        "limits": {"max_message_bytes": 1048576},
        "client": {"id": "client:1", "reconnect_token": format!("t{n}"), "resumed": n > 1 && !fake.fresh}});
    ws.send(Message::text(welcome.to_string()))
        .await
        .expect("welcome");
    if fake.drop_after_welcome && n == 1 {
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
            "session.new_window",
            json!({"window_id": "w2", "block_ids": ["block:2"], "revision": 3}),
        ),
        (
            "data.connect",
            json!({"ticket": "AAECAwQFBgcICQoLDA0ODw", "expires_in_ms": 60000}),
        ),
        (
            "com.superlogical.terminal.process",
            json!({"child": {"pid": fake.shell}}),
        ),
    ];
    // What a plugin's block changes in them.
    let layers =
        json!([{"kind": "tiled", "blocks": [{"block_id": "block:1", "creator_name": PLUGIN}]}]);
    let refused: &[(Plugin, String, &str)] = &[
        (
            Plugin::NoStream,
            format!("{PLUGIN}.resize"),
            "method_not_found",
        ),
        (
            Plugin::NoData,
            format!("{PLUGIN}.resize"),
            "method_not_found",
        ),
        (Plugin::NoData, "data.connect".into(), "not_found"),
    ];
    while let Some(Ok(Message::Text(t))) = ws.next().await {
        let req: Value = serde_json::from_str(&t).expect("request json");
        seen.lock().expect("seen").requests.push(req.clone());
        if n == 1 && fake.drop_on.is_some_and(|m| req["method"] == m) {
            return;
        }
        let mut payload = answers
            .iter()
            .find(|(m, _)| req["method"] == *m)
            .map_or(json!({}), |(_, a)| a.clone());
        if fake.plugin.is_some() && req["method"] == "session.attach" {
            payload["view"]["windows"][0]["layers"] = layers.clone();
        }
        let mut res = json!({"type": "response", "id": req["id"], "seq": 0, "payload": payload});
        let refusal =
            (refused.iter()).find(|(p, m, _)| fake.plugin == Some(*p) && req["method"] == **m);
        if let Some((_, _, code)) = refusal {
            res["error"] = json!({"code": code, "message": "no"});
        }
        if ws.send(Message::text(res.to_string())).await.is_err() {
            return;
        }
        // Attached to `session:dropped`: one event too big to send, which names the session to read again.
        if req["method"] == "session.attach" && req["payload"]["session_id"] == "session:dropped" {
            let ev = json!({"type": "event", "seq": 1, "payload": {"type": "event_dropped",
                "payload": {"event_type": "block_event", "session_id": "session:dropped", "size": 9}}});
            let _ = ws.send(Message::text(ev.to_string())).await;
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
async fn data(mut ws: WebSocketStream<UnixStream>, seen: Arc<Mutex<Seen>>, fake: Fake) {
    let Some(Ok(Message::Binary(hs))) = ws.next().await else {
        return;
    };
    seen.lock().expect("seen").data.push(hs.to_vec());
    ws.send(Message::binary(welcome_bytes(TOKEN_A, 5)))
        .await
        .expect("data welcome");
    if fake.plugin == Some(Plugin::NoStream) {
        let _ = ws
            .close(Some(CloseFrame {
                code: CloseCode::Policy,
                reason: "data provider unavailable".into(),
            }))
            .await;
        return;
    }
    if fake.running {
        while let Some(Ok(_)) = ws.next().await {}
        return;
    }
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
    std::env::temp_dir().join(format!("scute-fake-rex-{}-{name}.sock", std::process::id()))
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
    let seen = serve(
        path.clone(),
        Fake {
            drop_after_welcome: true,
            ..Fake::default()
        },
    );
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
    let seen = serve(path.clone(), Fake::default());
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
    serve(path.clone(), Fake::default());
    let link = Link::get(&path, &tuning()).expect("link");
    let views = views(&link, "session:views", Duration::from_millis(300));
    assert_eq!(views, vec![("session_view".to_owned(), Some(3))]);
    let _ = std::fs::remove_file(path);
}

/// The session's views the app was told of, until `quiet` passes without one.
fn views(link: &Link, session: &str, quiet: Duration) -> Vec<(String, Option<u64>)> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    rt.block_on(async {
        link.attach(session).await.expect("attach");
        let notices = link.notices();
        let mut got = Vec::new();
        while let Ok(Ok(n)) = tokio::time::timeout(quiet, notices.recv()).await {
            got.push((n.name, n.payload["revision"].as_u64()));
        }
        got
    })
}

#[test]
fn a_dropped_event_reads_its_session_again() {
    let path = socket("dropped");
    serve(path.clone(), Fake::default());
    let link = Link::get(&path, &tuning()).expect("link");
    let got = views(&link, "session:dropped", Duration::from_millis(300));
    assert_eq!(got, vec![("session_view".to_owned(), Some(3))]);
    let _ = std::fs::remove_file(path);
}

/// A plugin's block is sized and typed into by its creator's own methods. One without a terminal says so in its pane
/// and is never told to have ended, which would close it in Rex.
#[test]
fn a_plugins_block_shows_or_says_it_cannot() {
    let cannot = format!("Scute can't show this kind of block yet ({PLUGIN})");
    let rows = [
        (Plugin::Terminal, "abcdef", "the program ended", true),
        (Plugin::NoStream, &cannot, &cannot, false),
        (Plugin::NoData, &cannot, &cannot, false),
    ];
    for (i, (plugin, shows, closed, ended)) in rows.into_iter().enumerate() {
        let path = socket(&format!("plugin{i}"));
        let fake = Fake {
            plugin: Some(plugin),
            ..Fake::default()
        };
        let seen = serve(path.clone(), fake);
        let backend = Backend::Rex {
            socket: path.clone(),
            label: "lane-rex-fake".into(),
            on: On::Focused,
            tuning: tuning(),
        };
        let pane = open(&backend, 80, 24).unwrap_or_else(|e| panic!("{plugin:?}: {e:?}"));
        let (mut text, mut exited, mut why) = (Vec::new(), false, None);
        while why.is_none() {
            match pane.output.recv_blocking().expect("output") {
                Output::Bytes(b) => text.extend(b),
                Output::Exited(_) => exited = true,
                Output::Closed(w) => why = Some(w),
                Output::Nonce(_) | Output::Link(_) => {}
                other => panic!("{plugin:?}: {other:?}"),
            }
        }
        assert_eq!(String::from_utf8_lossy(&text), *shows, "{plugin:?}");
        assert_eq!(why.as_deref(), Some(closed), "{plugin:?}");
        assert_eq!(exited, ended, "{plugin:?}");
        assert_eq!(requests(&seen, &format!("{PLUGIN}.resize"), 1).len(), 1);
        let _ = std::fs::remove_file(path);
    }
}

/// The requests of `method` the fake has seen, once there are `count` of them (or the wait runs out).
fn requests(seen: &Arc<Mutex<Seen>>, method: &str, count: usize) -> Vec<Value> {
    for _ in 0..300 {
        let got: Vec<Value> = (seen.lock().expect("seen").requests.iter())
            .filter(|r| r["method"] == method)
            .cloned()
            .collect();
        if got.len() >= count {
            return got;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("fewer than {count} {method} requests");
}

#[test]
fn declared_actions_go_again_to_a_client_rex_started_afresh() {
    let path = socket("declare");
    let seen = serve(
        path.clone(),
        Fake {
            drop_on: Some("client.keymap"),
            fresh: true,
            ..Fake::default()
        },
    );
    let link = Link::get(&path, &tuning()).expect("link");
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    // The first connection drops on it: the call fails, the declaration is still kept.
    let first = rt.block_on(link.declare(&[("split", "Split")]));
    assert!(first.is_err());
    let sent = requests(&seen, "client.keymap", 2);
    assert_eq!(sent[0]["payload"], sent[1]["payload"]);
    assert_eq!(sent[1]["payload"]["actions"][0]["name"], "split");
    let _ = std::fs::remove_file(path);
}

#[test]
fn typing_waits_for_rex_and_is_never_sent_twice() {
    let path = socket("typing");
    let seen = serve(
        path.clone(),
        Fake {
            drop_on: Some("com.superlogical.terminal.write"),
            slow_welcome: Duration::from_millis(400),
            ..Fake::default()
        },
    );
    let backend = Backend::Rex {
        socket: path.clone(),
        label: "lane-rex-fake".into(),
        on: On::Focused,
        tuning: tuning(),
    };
    let pane = open(&backend, 80, 24).expect("pane");
    let send = |text: &str| {
        pane.input
            .send_blocking(Input::Bytes(text.into()))
            .expect("input")
    };
    // "a" reaches the fake, which drops the connection without an answer: Rex may have run it, so it is lost.
    send("a");
    let mut lost = None;
    for _ in 0..500 {
        match pane.output.try_recv() {
            Ok(Output::InputLost { bytes }) => {
                lost = Some(bytes);
                break;
            }
            Ok(_) => {}
            Err(_) => std::thread::sleep(Duration::from_millis(10)),
        }
    }
    assert_eq!(lost, Some(1));
    // "b" is typed while Rex is away: held, and sent once it is back.
    send("b");
    let writes = requests(&seen, "com.superlogical.terminal.write", 2);
    let data: Vec<&Value> = writes
        .iter()
        .map(|w| &w["payload"]["args"]["data"])
        .collect();
    assert_eq!(data, ["a", "b"]);
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(
        requests(&seen, "com.superlogical.terminal.write", 0).len(),
        2
    );
    let _ = std::fs::remove_file(path);
}

/// What happens while Rex is away is made when it is back: a wipe or a change is kept, a claim asked meanwhile is
/// taken, and a client Rex started afresh asks for its blocks again without taking them from anyone.
#[test]
fn what_is_done_while_rex_is_away_is_done_when_it_is_back() {
    let path = socket("away");
    let seen = serve(
        path.clone(),
        Fake {
            drop_on: Some("client.keymap"),
            fresh: true,
            slow_welcome: Duration::from_millis(400),
            running: true,
            ..Fake::default()
        },
    );
    let backend = Backend::Rex {
        socket: path.clone(),
        label: "lane-rex-fake".into(),
        on: On::Focused,
        tuning: tuning(),
    };
    let pane = open(&backend, 80, 24).expect("pane");
    let remote = pane.remote.clone().expect("remote");
    let link = remote.link.clone();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    assert!(rt.block_on(link.declare(&[("split", "Split")])).is_err());
    remote.wipe("clear");
    pane.input.send_blocking(Input::Claim).expect("input");
    let wipes = requests(&seen, "com.superlogical.terminal.clear", 1);
    assert_eq!(wipes[0]["payload"]["block_id"], "block:1");
    // The first is the pane's opening; after the reconnect one asks (afresh) and one takes (the claim).
    let claims = requests(&seen, "session.own_block", 3);
    let modes: Vec<&Value> = claims.iter().map(|c| &c["payload"]["mode"]).collect();
    assert!(modes[1..].contains(&&json!("request")), "{modes:?}");
    assert!(modes[1..].contains(&&json!("take")), "{modes:?}");
    let _ = std::fs::remove_file(path);
}

/// Tabs opened at the same moment (the app's start) share one connection, wait for it, and pick their names in turn.
#[test]
fn panes_opened_at_once_share_the_link_and_take_turns() {
    let path = socket("at-once");
    let seen = serve(path.clone(), Fake::default());
    let backend = Backend::Rex {
        socket: path.clone(),
        label: "lane-rex-fake".into(),
        on: On::Fresh { cwd: None },
        tuning: tuning(),
    };
    std::thread::scope(|s| {
        for n in 0..4 {
            let backend = &backend;
            s.spawn(move || {
                open(backend, 80, 24).unwrap_or_else(|e| panic!("pane {n}: {e:?}"));
            });
        }
    });
    let seen = seen.lock().expect("seen");
    assert_eq!(seen.hellos.len(), 1);
    let naming: Vec<&str> = (seen.requests.iter())
        .filter_map(|r| r["method"].as_str())
        .filter(|m| ["session.list", "session.create"].contains(m))
        .collect();
    assert_eq!(naming, ["session.list", "session.create"].repeat(4));
    let _ = std::fs::remove_file(path);
}

/// The first place that opens is used, in order; none is an error, said once each.
#[test]
fn the_first_place_that_opens_is_used() {
    let path = socket("first");
    serve(path.clone(), Fake::default());
    let rex = |socket: &str, on| Backend::Rex {
        socket: socket.into(),
        label: "lane-rex-fake".into(),
        on,
        tuning: tuning(),
    };
    let here = path.to_string_lossy().into_owned();
    let gone = || rex("/nowhere/rex.sock", On::Fresh { cwd: None });
    let block = || rex(&here, On::Block("block:gone".into()));
    let fresh = || rex(&here, On::Fresh { cwd: None });
    let local = || Backend::Local {
        command: vec!["true".into()],
        cwd: None,
    };
    let rows: &[(&str, Vec<Backend>, Option<bool>)] = &[
        ("a server", vec![fresh(), local()], Some(true)),
        ("its block is gone", vec![block(), fresh()], Some(true)),
        ("no server", vec![gone(), local()], Some(false)),
        ("nothing answers", vec![gone(), block()], None),
        ("nothing asked", vec![], None),
    ];
    for (what, backends, on_rex) in rows {
        let got = open_first(backends, 80, 24)
            .ok()
            .map(|p| p.remote.is_some());
        assert_eq!(got, *on_rex, "{what}");
    }
    let _ = std::fs::remove_file(path);
}

/// A new session's shell starts where it is asked to; one opened by name, at home.
#[test]
fn a_fresh_shell_starts_in_its_folder() {
    let shell = "com.superlogical.terminal.shell";
    let rows: &[(&str, On, Value)] = &[
        (
            "fresh in a folder",
            On::Fresh {
                cwd: Some("/srv/x".into()),
            },
            json!({"block": {"flavor": shell, "options": {"cwd": "/srv/x"}}}),
        ),
        (
            "fresh at home",
            On::Fresh { cwd: None },
            json!({"block": {"flavor": shell}}),
        ),
        ("by name", On::Focused, json!({"block": {"flavor": shell}})),
    ];
    for (i, (what, on, want)) in rows.iter().enumerate() {
        let path = socket(&format!("cwd{i}"));
        let seen = serve(path.clone(), Fake::default());
        let backend = Backend::Rex {
            socket: path.clone(),
            label: "lane-rex-fake".into(),
            on: on.clone(),
            tuning: tuning(),
        };
        drop(open(&backend, 80, 24).unwrap_or_else(|e| panic!("{what}: {e:?}")));
        let made = requests(&seen, "session.create", 1);
        assert_eq!(
            made[0]["payload"]["initial_windows"][0]["layout"], *want,
            "{what}"
        );
        let _ = std::fs::remove_file(path);
    }
}

/// A pane's shell is ended from an executor that isn't Tokio's, as the window's is.
#[test]
fn a_shell_ends_from_any_executor() {
    let mut shell = std::process::Command::new("sleep")
        .arg("60")
        .spawn()
        .expect("sleep");
    let path = socket("kill");
    let fake = Fake {
        shell: Some(shell.id()),
        ..Fake::default()
    };
    serve(path.clone(), fake);
    // SAFETY: only `std::env` reads the environment in this program, and it locks against this.
    unsafe { std::env::set_var("REX_SERVER", &path) };
    let backend = Backend::Rex {
        socket: path.clone(),
        label: "lane-rex-fake".into(),
        on: On::Focused,
        tuning: tuning(),
    };
    let pane = open(&backend, 80, 24).expect("open");
    let remote = pane.remote.clone().expect("a Rex pane");
    let mut ending = std::pin::pin!(remote.kill());
    let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
    let killed = loop {
        match ending.as_mut().poll(&mut cx) {
            std::task::Poll::Ready(killed) => break killed,
            std::task::Poll::Pending => std::thread::sleep(Duration::from_millis(5)),
        }
    };
    assert_eq!(killed, Killed::Closed);
    assert!(!shell.wait().expect("wait").success(), "it was killed");
    let _ = std::fs::remove_file(path);
}

/// A new window's answer names the block to show, and carries the view it is laid out from.
#[test]
fn a_new_window_says_what_to_show() {
    let path = socket("window");
    serve(path.clone(), Fake::default());
    let backend = Backend::Rex {
        socket: path.clone(),
        label: "lane-rex-fake".into(),
        on: On::Focused,
        tuning: tuning(),
    };
    let pane = open(&backend, 80, 24).expect("open");
    let remote = pane.remote.clone().expect("a Rex pane");
    let (session, block, view) = tokio::runtime::Runtime::new()
        .expect("runtime")
        .block_on(remote.new_window(None))
        .expect("made");
    assert_eq!((session, block), (remote.at.session, "block:2".into()));
    assert_eq!(view["revision"], 3);
    let _ = std::fs::remove_file(path);
}

/// A block goes to a window of its own beside a shell that then closes, and the window to its place in the row.
#[test]
fn a_block_moves_to_a_window_of_its_own() {
    let path = socket("to-window");
    let seen = serve(path.clone(), Fake::default());
    let backend = Backend::Rex {
        socket: path.clone(),
        label: "lane-rex-fake".into(),
        on: On::Focused,
        tuning: tuning(),
    };
    let pane = open(&backend, 80, 24).expect("open");
    let remote = pane.remote.clone().expect("a Rex pane");
    tokio::runtime::Runtime::new()
        .expect("runtime")
        .block_on(remote.to_window(Some("w9")))
        .expect("moved");
    let session = &remote.at.session;
    for (method, want) in [
        (
            "session.move_block",
            json!({"session_id": session, "block_id": "block:1", "anchor_block_id": "block:2"}),
        ),
        (
            "block.close",
            json!({"session_id": session, "block_id": "block:2"}),
        ),
        (
            "session.move_window",
            json!({"session_id": session, "window_id": "w2", "before_window_id": "w9"}),
        ),
    ] {
        assert_eq!(requests(&seen, method, 1)[0]["payload"], want, "{method}");
    }
    let _ = std::fs::remove_file(path);
}
