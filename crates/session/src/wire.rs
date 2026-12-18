//! Rex's wire, as plain data: the control hello and welcome, the data connection's handshake bytes, what a close
//! means, and where an event goes. No I/O here, so every rule is a table test.

use crate::Error;
use serde_json::{Value, json};

/// The control API revision we speak, and the oldest one we can use. An older server closes with 1008 and the app
/// keeps a local shell.
pub const API_REVISION: u32 = 31;
pub const API_MIN_REVISION: u32 = 31;
pub const CONTROL: &str = "rex.control.v1";
pub const TERMINAL: &str = "rex.data.terminal.v1";
pub const BYTES: &str = "rex.data.bytes.v1";

/// The hello, under 512 bytes, with the token of the client we were, if any.
pub fn hello(token: Option<&str>) -> Value {
    let mut h = json!({
        "type": "hello", "api_revision": API_REVISION, "api_min_revision": API_MIN_REVISION,
        "client": {"kind": "app", "platform": std::env::consts::OS, "name": "Seesaw", "version": env!("CARGO_PKG_VERSION")},
    });
    if let Some(t) = token {
        h["reconnect_token"] = t.into();
    }
    h
}

/// What a control welcome tells us.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Welcome {
    pub client: Option<String>,
    pub token: Option<String>,
    pub resumed: bool,
    pub revision: u64,
}

pub fn welcome(v: &Value) -> Result<Welcome, Error> {
    if v["type"] != "welcome" || v["protocol"] != CONTROL {
        return Err(Error::Protocol(format!("unexpected welcome: {v}")));
    }
    // A stated revision outside ours is refused; an unstated one (0) is let through.
    let revision = v["api_revision"].as_u64().unwrap_or(0);
    if revision != 0
        && (revision < u64::from(API_MIN_REVISION) || revision > u64::from(API_REVISION))
    {
        return Err(Error::Protocol(format!(
            "Rex speaks api_revision {revision}, we speak {API_MIN_REVISION}..={API_REVISION}"
        )));
    }
    let c = &v["client"];
    Ok(Welcome {
        client: c["id"].as_str().map(str::to_owned),
        token: c["reconnect_token"].as_str().map(str::to_owned),
        resumed: c["resumed"].as_bool().unwrap_or(false),
        revision: v["api_revision"].as_u64().unwrap_or(0),
    })
}

/// A data HELLO: 0x01 and the ticket's 16 bytes.
pub fn data_hello(ticket: &[u8; 16]) -> Vec<u8> {
    [&[0x01][..], ticket].concat()
}

/// A data RESUME: 0x02, the latest token, and how many stream bytes we have used.
pub fn data_resume(token: &[u8; 16], count: u64) -> Vec<u8> {
    [&[0x02][..], token, &count.to_le_bytes()].concat()
}

/// What a data WELCOME carries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DataWelcome {
    pub token: [u8; 16],
    pub keep_ms: u32,
    pub nonce: u64,
}

/// A data handshake answer: a WELCOME, or a REJECT with its reason.
pub fn data_welcome(b: &[u8]) -> Result<DataWelcome, Error> {
    match b {
        [0x82, reason, ..] => Err(Error::Refused(*reason)),
        [0x81, rest @ ..] if b.len() == 32 => {
            let mut token = [0u8; 16];
            token.copy_from_slice(&rest[..16]);
            let keep_ms = u32::from_le_bytes([rest[19], rest[20], rest[21], rest[22]]);
            let mut nonce = [0u8; 8];
            nonce.copy_from_slice(&rest[23..31]);
            Ok(DataWelcome {
                token,
                keep_ms,
                nonce: u64::from_le_bytes(nonce),
            })
        }
        _ => Err(Error::Protocol("malformed data welcome".into())),
    }
}

/// What to do after a data connection ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Next {
    /// Send a RESUME with the byte count: the stream waits for us.
    Resume,
    /// Get a new ticket and send a HELLO: a new stream, starting with a snapshot.
    Fresh,
    /// The stream is over; don't come back.
    End,
}

/// Close statuses (from the API's table) and what each asks of us. Any other close, or none, is a drop: resume.
const CLOSES: &[(u16, Next)] = &[
    (1000, Next::End),
    (4000, Next::End),
    (1001, Next::Resume),
    (1008, Next::Fresh),
    (1011, Next::Fresh),
    (1013, Next::Fresh),
];

pub fn after_close(status: Option<u16>) -> Next {
    status
        .and_then(|s| CLOSES.iter().find(|(c, _)| *c == s))
        .map_or(Next::Resume, |(_, n)| *n)
}

/// The wait before attempt `n` (from 1): the table's `n`th entry, its last one repeating.
pub fn backoff(table: &[u64], n: u32) -> u64 {
    let i = (n.max(1) as usize - 1).min(table.len().saturating_sub(1));
    table.get(i).copied().unwrap_or(1000)
}

/// Where a control event goes.
#[derive(Clone, Debug, PartialEq)]
pub enum Route {
    /// A block's own event, for the pane that shows it.
    Block {
        block: String,
        name: String,
        payload: Value,
    },
    /// Anything else, for the app: session changes, Rex's prompts and actions, host and keymap changes.
    App {
        name: String,
        session: Option<String>,
        payload: Value,
    },
}

/// Reads an event message's `payload` into where it goes.
pub fn route(event: &Value) -> Route {
    let name = event["type"].as_str().unwrap_or_default().to_owned();
    let payload = event.get("payload").cloned().unwrap_or(Value::Null);
    if name != "session_event" {
        return Route::App {
            name,
            session: None,
            payload,
        };
    }
    let session = payload["session_id"].as_str().map(str::to_owned);
    let inner = &payload["event"];
    let name = inner["type"].as_str().unwrap_or_default().to_owned();
    let p = inner.get("payload").cloned().unwrap_or(Value::Null);
    match (name.as_str(), p["block_id"].as_str()) {
        ("block_event", Some(block)) => Route::Block {
            block: block.to_owned(),
            name: p["name"].as_str().unwrap_or_default().to_owned(),
            payload: p.get("payload").cloned().unwrap_or(Value::Null),
        },
        _ => Route::App {
            name,
            session,
            payload: p,
        },
    }
}

/// A control response: its id, and its payload or error.
pub fn response(v: &Value) -> (String, Result<Value, Error>) {
    let id = v["id"].as_str().unwrap_or_default().to_owned();
    let answer = match v.get("error") {
        Some(e) if !e.is_null() => Err(Error::Rex {
            code: e["code"].as_str().unwrap_or("unknown").into(),
            message: e["message"].as_str().unwrap_or_default().into(),
        }),
        _ => Ok(v.get("payload").cloned().unwrap_or(Value::Null)),
    };
    (id, answer)
}

/// How a Rex window's tiled layer divides between its blocks.
#[derive(Clone, Debug, PartialEq)]
pub enum Layout {
    Block(String),
    /// `across` puts `before` left of `after`; otherwise above it. `ratio` is `before`'s share, 0 to 1.
    Split {
        across: bool,
        ratio: f32,
        before: Box<Layout>,
        after: Box<Layout>,
    },
}

/// One Rex window (a tab), from `session.view`.
#[derive(Clone, Debug, PartialEq)]
pub struct Window {
    pub id: String,
    pub label: String,
    pub focused: Option<String>,
    /// `None` when its tiled layer is empty.
    pub layout: Option<Layout>,
}

fn layout(v: &Value) -> Option<Layout> {
    if let Some(b) = v["block_id"].as_str() {
        return Some(Layout::Block(b.to_owned()));
    }
    let s = v["split"].as_object()?;
    Some(Layout::Split {
        // A direction we don't know draws as horizontal, as the API asks.
        across: s["direction"] != "vertical",
        // Without a ratio the two halves are even.
        ratio: s["ratio"].as_f64().unwrap_or(0.5) as f32,
        before: Box::new(layout(&s["before"])?),
        after: Box::new(layout(&s["after"])?),
    })
}

/// A session view's windows in order, each with its tiled layout (floating layers aren't shown).
pub fn windows(view: &Value) -> Vec<Window> {
    let none = Vec::new();
    view["windows"]
        .as_array()
        .unwrap_or(&none)
        .iter()
        .map(|w| Window {
            id: w["window_id"].as_str().unwrap_or_default().to_owned(),
            label: w["label"].as_str().unwrap_or_default().to_owned(),
            focused: w["focused_block_id"].as_str().map(str::to_owned),
            layout: w["layers"]
                .as_array()
                .and_then(|l| l.iter().find(|l| l["kind"] == "tiled").or(l.first()))
                .and_then(|l| layout(&l["layout"])),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handshake_bytes() {
        let t = [7u8; 16];
        assert_eq!(data_hello(&t).len(), 17);
        let r = data_resume(&t, 0x0102);
        assert_eq!((r.len(), r[0], r[17], r[18]), (25, 0x02, 0x02, 0x01));
        let mut w = vec![0x81];
        w.extend([9u8; 16]);
        w.extend([0, 0, 0]);
        w.extend(60_000u32.to_le_bytes());
        w.extend(42u64.to_le_bytes());
        let cases: &[(&[u8], Result<(u32, u64), &str>)] = &[
            (&w, Ok((60_000, 42))),
            (&[0x82, 0x03], Err("refused 3")),
            (&[0x81, 1, 2], Err("malformed")),
            (&[], Err("malformed")),
        ];
        for (bytes, want) in cases {
            let got = data_welcome(bytes);
            match (got, want) {
                (Ok(g), Ok((keep, nonce))) => {
                    assert_eq!((g.keep_ms, g.nonce, g.token), (*keep, *nonce, [9u8; 16]))
                }
                (Err(Error::Refused(r)), Err(w)) => assert_eq!(format!("refused {r}"), *w),
                (Err(Error::Protocol(_)), Err("malformed")) => {}
                (g, w) => panic!("{bytes:?}: got {g:?}, want {w:?}"),
            }
        }
    }

    #[test]
    fn closes_and_backoff() {
        let cases = [
            (Some(1000), Next::End),
            (Some(4000), Next::End),
            (Some(1013), Next::Fresh),
            (Some(1001), Next::Resume),
            (Some(1006), Next::Resume),
            (None, Next::Resume),
        ];
        for (status, next) in cases {
            assert_eq!(after_close(status), next, "{status:?}");
        }
        let table = [100, 200, 400];
        let waits: Vec<u64> = (0..6).map(|n| backoff(&table, n)).collect();
        assert_eq!(waits, [100, 100, 200, 400, 400, 400]);
        assert_eq!(backoff(&[], 3), 1000);
    }

    #[test]
    fn welcomes_and_hellos() {
        let ok = json!({"type": "welcome", "protocol": CONTROL, "api_revision": 31,
            "client": {"id": "client:1", "reconnect_token": "t2", "resumed": true}});
        let w = welcome(&ok).expect("welcome");
        assert_eq!(
            (w.token.as_deref(), w.resumed, w.revision),
            (Some("t2"), true, 31)
        );
        assert!(welcome(&json!({"type": "welcome", "protocol": "x"})).is_err());
        assert!(hello(None).get("reconnect_token").is_none());
        assert_eq!(hello(Some("t1"))["reconnect_token"], "t1");
        assert!(hello(Some(&"x".repeat(64))).to_string().len() < 512);
    }

    #[test]
    fn views() {
        let leaf = |b: &str| json!({"rect": [0, 0, 1, 1], "block_id": b});
        let split = |d: &str, r: f32, a: Value, b: Value| json!({"rect": [0, 0, 1, 1], "split": {"split_id": "s", "direction": d, "ratio": r, "before": a, "after": b}});
        let win = |id: &str, layout: Value| {
            json!({"window_id": id, "label": id, "focused_block_id": "b1",
            "layers": [{"layer_id": "l", "kind": "tiled", "bounds": [0, 0, 1, 1], "layout": layout, "blocks": []}]})
        };
        let b = |id: &str| Layout::Block(id.into());
        let s = |across, ratio, x, y| Layout::Split {
            across,
            ratio,
            before: Box::new(x),
            after: Box::new(y),
        };
        let cases = [
            (win("w1", leaf("b1")), Some(b("b1"))),
            (
                win(
                    "w2",
                    split(
                        "horizontal",
                        0.25,
                        leaf("b1"),
                        split("vertical", 0.5, leaf("b2"), leaf("b3")),
                    ),
                ),
                Some(s(true, 0.25, b("b1"), s(false, 0.5, b("b2"), b("b3")))),
            ),
            (
                win("w3", split("diagonal", 0.5, leaf("b1"), leaf("b2"))),
                Some(s(true, 0.5, b("b1"), b("b2"))),
            ),
            (win("w4", Value::Null), None),
        ];
        let view = json!({"windows": cases.iter().map(|(w, _)| w.clone()).collect::<Vec<_>>()});
        let got = windows(&view);
        assert_eq!(got.len(), cases.len());
        for (w, (_, want)) in got.iter().zip(&cases) {
            assert_eq!(&w.layout, want, "{}", w.id);
            assert_eq!(w.focused.as_deref(), Some("b1"));
        }
        assert!(windows(&json!({})).is_empty());
    }

    #[test]
    fn routes() {
        let block = json!({"type": "session_event", "payload": {"session_id": "s", "event": {"type": "block_event",
            "payload": {"block_id": "b", "name": "pwd_changed", "payload": {"pwd": "/"}}}}});
        let view = json!({"type": "session_event", "payload": {"session_id": "s", "event": {"type": "session_view_changed",
            "payload": {"revision": 4}}}});
        let prompt = json!({"type": "client_prompt_requested", "payload": {"call_id": "c"}});
        let cases = [
            (block, ("b", "pwd_changed", None)),
            (view, ("", "session_view_changed", Some("s"))),
            (prompt, ("", "client_prompt_requested", None)),
        ];
        for (event, (want_block, want_name, want_session)) in cases {
            match route(&event) {
                Route::Block { block, name, .. } => {
                    assert_eq!((block.as_str(), name.as_str()), (want_block, want_name))
                }
                Route::App { name, session, .. } => {
                    assert_eq!(
                        (name.as_str(), session.as_deref()),
                        (want_name, want_session)
                    )
                }
            }
        }
        let (id, err) = response(&json!({"type": "response", "id": "3", "seq": 0,
            "error": {"code": "not_found", "message": "no", "status": 404}}));
        assert_eq!(id, "3");
        assert!(matches!(err, Err(Error::Rex { code, .. }) if code == "not_found"));
    }
}
