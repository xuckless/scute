//! Rex's wire, as plain data: the control hello and welcome, the data connection's handshake bytes, what a close
//! means, and where an event goes. No I/O here, so every rule is a table test.

use crate::Error;
use serde_json::{Value, json};
use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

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
        "client": {"kind": "app", "platform": std::env::consts::OS, "name": "Scute", "version": env!("CARGO_PKG_VERSION")},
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

/// The close status of a stream whose block has no such data.
pub const NO_DATA: u16 = 1008;

/// Close statuses (from the API's table) and what each asks of us. Any other close, or none, is a drop: resume.
const CLOSES: &[(u16, Next)] = &[
    (1000, Next::End),
    (4000, Next::End),
    (1001, Next::Resume),
    (NO_DATA, Next::Fresh),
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

impl Layout {
    pub fn blocks(&self) -> Vec<&str> {
        match self {
            Layout::Block(b) => vec![b],
            Layout::Split { before, after, .. } => [before.blocks(), after.blocks()].concat(),
        }
    }

    /// The borders to move for the blocks to stand at `places` ([x, y, w, h], in any one unit).
    pub fn shares(&self, places: &HashMap<String, [f32; 4]>) -> Vec<Change> {
        let Layout::Split {
            across,
            ratio,
            before,
            after,
        } = self
        else {
            return Vec::new();
        };
        let axis = usize::from(!across);
        // How long a side is along the split, over all its blocks.
        let long = |side: &Layout| {
            let ends = (side.blocks().into_iter())
                .filter_map(|b| places.get(b))
                .map(|p| (p[axis], p[axis] + p[axis + 2]));
            let all = ends.reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)));
            all.map_or(0., |(from, to)| to - from)
        };
        let (one, two) = (long(before), long(after));
        let want = one / (one + two);
        let moved = one > 0. && two > 0. && (want - ratio).abs() > SAME_SHARE;
        let border = moved.then(|| Change::Share {
            across: *across,
            before: before.blocks()[0].to_owned(),
            after: after.blocks()[0].to_owned(),
            ratio: want,
        });
        (border.into_iter())
            .chain(before.shares(places))
            .chain(after.shares(places))
            .collect()
    }
}

/// Splits in one direction, seen as the run a person sees: Rex keeps three in a row as two splits, one in the other.
impl Layout {
    /// The parts of the run along `across` from here down, each with its share of `share`.
    fn run(&self, across: bool, share: f32) -> Vec<(f32, &Layout)> {
        match self {
            Layout::Split {
                across: way,
                ratio,
                before,
                after,
            } if *way == across => [
                before.run(across, share * ratio),
                after.run(across, share * (1. - ratio)),
            ]
            .concat(),
            Layout::Block(_) | Layout::Split { .. } => vec![(share, self)],
        }
    }

    /// The borders to move so that the run `new` was just split into is even, when it was before: Rex halves the block
    /// it splits, and a run a person has sized keeps that.
    pub fn evened(&self, new: &str, across: bool, after: bool) -> Vec<Change> {
        let run = self.run(across, 1.);
        let own = |(_, part): &(f32, &Layout)| matches!(part, Layout::Block(b) if b == new);
        let Some(at) = run.iter().position(own) else {
            // It is in a part split the other way.
            let inside = run.iter().filter_map(|(_, part)| match part {
                Layout::Split { before, after, .. } => Some([before, after]),
                Layout::Block(_) => None,
            });
            return (inside.flatten())
                .flat_map(|side| side.evened(new, across, after))
                .collect();
        };
        let Some(split) = (if after {
            at.checked_sub(1)
        } else {
            Some(at + 1)
        }) else {
            return Vec::new();
        };
        let was: f32 = [at, split]
            .iter()
            .filter_map(|i| run.get(*i))
            .map(|(share, _)| share)
            .sum();
        let even = (run.iter().enumerate())
            .filter(|(i, _)| ![at, split].contains(i))
            .all(|(_, (share, _))| (share - was).abs() < SAME_SHARE);
        match even {
            true => self.even(across),
            false => Vec::new(),
        }
    }

    /// The borders to move for every part of the run from here down to have the same share.
    fn even(&self, across: bool) -> Vec<Change> {
        match self {
            Layout::Split {
                across: way,
                ratio,
                before,
                after,
            } if *way == across => {
                let parts = |side: &Layout| side.run(across, 1.).len() as f32;
                let want = parts(before) / (parts(before) + parts(after));
                let border = ((want - ratio).abs() > SAME_SHARE).then(|| Change::Share {
                    across,
                    before: before.blocks()[0].to_owned(),
                    after: after.blocks()[0].to_owned(),
                    ratio: want,
                });
                (border.into_iter())
                    .chain(before.even(across))
                    .chain(after.even(across))
                    .collect()
            }
            Layout::Block(_) | Layout::Split { .. } => Vec::new(),
        }
    }
}

/// Shares closer than this are the same: less than a pixel of any window.
const SAME_SHARE: f32 = 0.0001;

/// What a person changed in a session, for Rex to keep and show wherever else the session is open.
#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    Focus(String),
    Zoom {
        block: String,
        on: bool,
    },
    Swap(String, String),
    /// The border between blocks on its two sides moves, so the first side has `ratio` of the two.
    Share {
        across: bool,
        before: String,
        after: String,
        ratio: f32,
    },
    /// A block goes to one end of another one.
    Beside {
        block: String,
        anchor: String,
        across: bool,
        after: bool,
    },
    /// No name goes back to Rex's own.
    Name {
        window: String,
        name: Option<String>,
    },
    /// A window goes before another, or last.
    Order {
        window: String,
        before: Option<String>,
    },
    /// A window closes, its programs held for about a minute so `Link::undo_close` can bring it back.
    Close(String),
}

impl Change {
    /// The call that makes it in `session`: its method and payload.
    pub fn call(&self, session: &str) -> (&'static str, Value) {
        let way = |across: &bool| if *across { "horizontal" } else { "vertical" };
        let (method, mut payload) = match self {
            Change::Focus(block) => ("session.focus_block", json!({"block_id": block})),
            Change::Zoom { block, on } => {
                ("session.zoom_block", json!({"block_id": block, "zoom": on}))
            }
            Change::Swap(a, b) => (
                "session.swap_blocks",
                json!({"block_id": a, "other_block_id": b}),
            ),
            Change::Share {
                across,
                before,
                after,
                ratio,
            } => (
                "session.resize_pane",
                json!({"direction": way(across), "before_block_id": before, "after_block_id": after, "ratio": ratio}),
            ),
            Change::Beside {
                block,
                anchor,
                across,
                after,
            } => (
                "session.move_block",
                json!({"block_id": block, "anchor_block_id": anchor, "direction": way(across),
                    "side": if *after { "after" } else { "before" }}),
            ),
            Change::Name { window, name } => (
                "session.set_window_label",
                json!({"window_id": window, "label": name.as_deref().unwrap_or_default()}),
            ),
            Change::Order { window, before } => (
                "session.move_window",
                json!({"window_id": window, "before_window_id": before}),
            ),
            Change::Close(window) => (
                "session.close_window",
                json!({"window_id": window, "undoable": true}),
            ),
        };
        payload["session_id"] = session.into();
        (method, payload)
    }
}

/// One Rex window (a tab), from `session.view`.
#[derive(Clone, Debug, PartialEq)]
pub struct Window {
    pub id: String,
    /// The name someone gave it; `None` while it has the one Rex makes from its id.
    pub name: Option<String>,
    pub focused: Option<String>,
    /// The block that fills the window, its layout behind it.
    pub zoomed: Option<String>,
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

/// Whether a window's label is the one Rex makes itself: `Window ` and the end of its id.
fn own_label(label: &str, id: &Value) -> bool {
    (label.strip_prefix("Window "))
        .is_some_and(|end| !end.is_empty() && id.as_str().is_some_and(|id| id.ends_with(end)))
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
            name: w["label"]
                .as_str()
                .filter(|l| !l.is_empty() && !own_label(l, &w["window_id"]))
                .map(str::to_owned),
            focused: w["focused_block_id"].as_str().map(str::to_owned),
            zoomed: w["tiled_zoomed_block_id"].as_str().map(str::to_owned),
            layout: w["layers"]
                .as_array()
                .and_then(|l| l.iter().find(|l| l["kind"] == "tiled").or(l.first()))
                .and_then(|l| layout(&l["layout"])),
        })
        .collect()
}

/// A kind of block the server can make.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Flavor {
    /// Its full name, which a layout asks for it by.
    pub flavor: String,
    /// What people call it: its creator's title and its own.
    pub title: String,
}

/// Blocks Rex 1.0 makes that have nothing to look at: file copies, tunnels and its own app's walkthrough. Anything a
/// newer Rex or a plugin adds is offered.
const UNSEEN: &[&str] = &[
    "com.superlogical.fs.fs",
    "com.superlogical.onboarding.onboarding",
    "com.superlogical.tunnel.dial",
    "com.superlogical.tunnel.listen",
];

/// The flavors in a `block_creator.list` answer that show something, start with no options and whose plugin runs.
pub fn flavors(made: &Value) -> Vec<Flavor> {
    let list = |v: &Value| v.as_array().cloned().unwrap_or_default();
    (list(&made["creators"]).into_iter())
        // A creator is given an availability only while its plugin is down.
        .filter(|c| c["availability"].is_null())
        .flat_map(|c| {
            let creator = c["title"].as_str().unwrap_or_default().to_owned();
            (list(&c["flavors"]).into_iter())
                .filter(|f| !UNSEEN.iter().any(|u| f["flavor"] == **u))
                .filter(|f| list(&f["options_schema"]["required"]).is_empty())
                .filter_map(move |f| {
                    let own = f["title"].as_str().unwrap_or_default();
                    Some(Flavor {
                        flavor: f["flavor"].as_str()?.to_owned(),
                        title: match own == creator {
                            true => creator.clone(),
                            false => format!("{creator} {own}").trim().to_owned(),
                        },
                    })
                })
                .collect::<Vec<_>>()
        })
        .collect()
}

/// Where a control event sits among those sent on its connection (they count 1, 2, 3... with no gaps).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Seq {
    Apply,
    /// Seen already (at or below the last one): skip it.
    Duplicate,
    /// Some were skipped: apply it, and read what they may have changed again.
    Gap,
}

/// What an event with `got` is, after the connection's `last`, and the new `last`. An event with no seq is applied.
pub fn seq(last: u64, got: Option<u64>) -> (Seq, u64) {
    match got {
        None => (Seq::Apply, last),
        Some(g) if g <= last => (Seq::Duplicate, last),
        Some(g) if g == last + 1 => (Seq::Apply, g),
        Some(g) => (Seq::Gap, g),
    }
}

/// Most bytes of typing held while Rex is away, and how long they are held before they are given up.
pub const HOLD_BYTES: usize = 256 * 1024;
pub const HOLD_AGE: Duration = Duration::from_secs(90);
/// One write's most bytes: JSON escaping can grow a chunk several-fold, and the server only promises 64 KiB.
const WRITE_CHUNK: usize = 8192;

/// `keys` as the text Rex's write takes, cut into writes of at most `WRITE_CHUNK` bytes, never inside a character.
pub fn chunk_text(keys: &[u8]) -> VecDeque<String> {
    let text = String::from_utf8_lossy(keys);
    let mut rest: &str = &text;
    let mut chunks = VecDeque::new();
    while !rest.is_empty() {
        let mut end = rest.len().min(WRITE_CHUNK);
        while !rest.is_char_boundary(end) {
            end -= 1;
        }
        let (now, later) = rest.split_at(end);
        chunks.push_back(now.to_owned());
        rest = later;
    }
    chunks
}

/// What became of a call that carried input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Delivery {
    Ok,
    /// Never sent (Rex is away): safe to send again later.
    Refused,
    /// Sent, but no good answer (timeout, dropped connection, Rex's error): Rex may have run it, so never again.
    Lost,
}

/// The way a pane's typing reaches Rex. Every transition is a row of `Wire::on`: add behaviour as a state or a row,
/// never as a branch beside it.
#[derive(Clone, Debug, PartialEq)]
pub enum Wire {
    Live,
    /// Rex is away: typing waits here, the newest size, and whether the block is to be claimed again.
    Down {
        queue: Vec<u8>,
        size: Option<Value>,
        claim: bool,
        since: Instant,
    },
    /// Writes go out one at a time; the front one is in flight until it is answered.
    Flushing {
        chunks: VecDeque<String>,
        size: Option<Value>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// Everything typed since the last event, in order.
    Bytes(Vec<u8>),
    Resize(Value),
    /// The window is in front: the block is to be ours.
    Claim,
    /// Whether the `Act::Claim` made last was sent.
    Claimed(bool),
    /// The control connection is up (again).
    Linked,
    /// The control connection is given up.
    Gone,
    /// Time passed: the hold may have run out.
    Tick,
    /// The answer to the `Act::Write` made last.
    Wrote(Delivery),
    /// The answer to the `Act::Resize` made last, with the size it carried.
    Resized(Delivery, Value),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    Idle,
    Claim,
    Write(String),
    Resize(Value),
}

impl Wire {
    /// When a held queue is given up, if one is held.
    pub fn expires(&self) -> Option<Instant> {
        match self {
            Wire::Down { since, .. } => Some(*since + HOLD_AGE),
            Wire::Live | Wire::Flushing { .. } => None,
        }
    }

    /// The next state, what to do now, and how many bytes of typing were lost on the way.
    pub fn on(self, event: Event, now: Instant) -> (Wire, Act, usize) {
        let down = |queue, size, claim| Wire::Down {
            queue,
            size,
            claim,
            since: now,
        };
        match (self, event) {
            (Wire::Live, Event::Bytes(b)) => Self::send(chunk_text(&b), None),
            (Wire::Live, Event::Resize(v)) => (Wire::Live, Act::Resize(v), 0),
            (Wire::Live, Event::Resized(Delivery::Refused, v)) => {
                (down(Vec::new(), Some(v), false), Act::Idle, 0)
            }
            (Wire::Live, Event::Claim) => (Wire::Live, Act::Claim, 0),
            (Wire::Live, Event::Claimed(false)) => (down(Vec::new(), None, true), Act::Idle, 0),
            (
                Wire::Live,
                Event::Claimed(true)
                | Event::Linked
                | Event::Gone
                | Event::Tick
                | Event::Wrote(_)
                | Event::Resized(Delivery::Ok | Delivery::Lost, _),
            ) => (Wire::Live, Act::Idle, 0),

            (
                Wire::Down {
                    mut queue,
                    size,
                    claim,
                    since,
                },
                Event::Bytes(b),
            ) => {
                let mut take = b.len().min(HOLD_BYTES.saturating_sub(queue.len()));
                // Never cut a character: the newest typing is what goes.
                while take > 0 && take < b.len() && b[take] & 0xC0 == 0x80 {
                    take -= 1;
                }
                queue.extend_from_slice(&b[..take]);
                let held = Wire::Down {
                    queue,
                    size,
                    claim,
                    since,
                };
                (held, Act::Idle, b.len() - take)
            }
            (
                Wire::Down {
                    queue,
                    claim,
                    since,
                    ..
                },
                Event::Resize(v),
            ) => (
                Wire::Down {
                    queue,
                    size: Some(v),
                    claim,
                    since,
                },
                Act::Idle,
                0,
            ),
            (
                Wire::Down {
                    queue, size, since, ..
                },
                Event::Claim | Event::Claimed(false),
            ) => (
                Wire::Down {
                    queue,
                    size,
                    claim: true,
                    since,
                },
                Act::Idle,
                0,
            ),
            // The claim goes first, so what follows is ours; its answer brings the rest.
            (
                Wire::Down {
                    queue,
                    size,
                    claim: true,
                    since,
                },
                Event::Linked,
            ) => (
                Wire::Down {
                    queue,
                    size,
                    claim: false,
                    since,
                },
                Act::Claim,
                0,
            ),
            (
                Wire::Down {
                    queue,
                    size,
                    claim: false,
                    ..
                },
                Event::Linked,
            )
            | (Wire::Down { queue, size, .. }, Event::Claimed(true)) => {
                Self::send(chunk_text(&queue), size)
            }
            (
                Wire::Down {
                    queue, size, claim, ..
                },
                Event::Gone,
            ) => (down(Vec::new(), size, claim), Act::Idle, queue.len()),
            (
                Wire::Down {
                    queue,
                    size,
                    claim,
                    since,
                },
                Event::Tick,
            ) if now.duration_since(since) >= HOLD_AGE => {
                (down(Vec::new(), size, claim), Act::Idle, queue.len())
            }
            (held @ Wire::Down { .. }, Event::Tick | Event::Wrote(_) | Event::Resized(..)) => {
                (held, Act::Idle, 0)
            }

            (Wire::Flushing { mut chunks, size }, Event::Bytes(b)) => {
                chunks.extend(chunk_text(&b));
                (Wire::Flushing { chunks, size }, Act::Idle, 0)
            }
            (Wire::Flushing { chunks, .. }, Event::Resize(v)) => (
                Wire::Flushing {
                    chunks,
                    size: Some(v),
                },
                Act::Idle,
                0,
            ),
            (flushing @ Wire::Flushing { .. }, Event::Claim) => (flushing, Act::Claim, 0),
            (
                flushing @ Wire::Flushing { .. },
                Event::Claimed(_) | Event::Linked | Event::Tick | Event::Resized(..),
            ) => (flushing, Act::Idle, 0),
            (Wire::Flushing { chunks, .. }, Event::Gone) => {
                (Wire::Live, Act::Idle, chunks.iter().map(String::len).sum())
            }
            (Wire::Flushing { mut chunks, size }, Event::Wrote(Delivery::Ok)) => {
                chunks.pop_front();
                Self::send(chunks, size)
            }
            // Not sent: all that is left waits for Rex, in order.
            (Wire::Flushing { chunks, size }, Event::Wrote(Delivery::Refused)) => {
                let queue = chunks.into_iter().flat_map(String::into_bytes).collect();
                (down(queue, size, false), Act::Idle, 0)
            }
            // Rex may have run it: the rest is dropped with it, so no middle is skipped.
            (Wire::Flushing { chunks, size }, Event::Wrote(Delivery::Lost)) => {
                let (wire, act, _) = Self::send(VecDeque::new(), size);
                (wire, act, chunks.iter().map(String::len).sum())
            }
        }
    }

    /// Writes `chunks` front first; with none left, the size that waited goes out and the wire is live.
    fn send(chunks: VecDeque<String>, size: Option<Value>) -> (Wire, Act, usize) {
        match (chunks.front().cloned(), size) {
            (Some(first), size) => (Wire::Flushing { chunks, size }, Act::Write(first), 0),
            (None, Some(v)) => (Wire::Live, Act::Resize(v), 0),
            (None, None) => (Wire::Live, Act::Idle, 0),
        }
    }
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
    fn flavors_that_can_be_made() {
        let one = |creator: Value| json!({"creators": [creator]});
        #[rustfmt::skip]
        let rows = [
            ("a shell", one(json!({"title": "Terminal", "flavors": [{"flavor": "t.shell", "title": "Shell", "options_schema": {"properties": {"cwd": {}}}}]})), vec![("t.shell", "Terminal Shell")]),
            ("the same title twice", one(json!({"title": "Files", "flavors": [{"flavor": "f.b", "title": "Files"}]})), vec![("f.b", "Files")]),
            ("needs an option", one(json!({"title": "Viewer", "flavors": [{"flavor": "v.f", "title": "File", "options_schema": {"required": ["path"]}}]})), vec![]),
            ("its plugin is down", one(json!({"title": "X", "availability": "plugin_crashed", "flavors": [{"flavor": "x.y", "title": "Y"}]})), vec![]),
            ("nothing to see", one(json!({"title": "Files", "flavors": [{"flavor": "com.superlogical.fs.fs", "title": "Filesystem"}, {"flavor": "com.superlogical.fs.browser", "title": "Browser"}]})), vec![("com.superlogical.fs.browser", "Files Browser")]),
            ("no flavors", one(json!({"title": "X", "flavors": null})), vec![]),
            ("nothing", json!({"creators": null}), vec![]),
        ];
        for (what, made, want) in rows {
            let got = flavors(&made);
            let got: Vec<_> = got.iter().map(|f| (&*f.flavor, &*f.title)).collect();
            assert_eq!(got, want, "{what}");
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
    fn window_names_and_zooms() {
        let rows = [
            (
                json!({"window_id": "window:12ab34cd", "label": "Window 12ab34cd"}),
                (None, None),
            ),
            (
                json!({"window_id": "window:12ab34cd", "label": ""}),
                (None, None),
            ),
            (json!({"window_id": "window:12ab34cd"}), (None, None)),
            (
                json!({"window_id": "window:1", "label": "Window shopping"}),
                (Some("Window shopping"), None),
            ),
            (
                json!({"window_id": "window:1", "label": "editor", "tiled_zoomed_block_id": "b"}),
                (Some("editor"), Some("b")),
            ),
        ];
        for (w, want) in rows {
            let got = windows(&json!({"windows": [w.clone()]})).remove(0);
            assert_eq!((got.name.as_deref(), got.zoomed.as_deref()), want, "{w}");
        }
    }

    #[test]
    fn changes_are_calls() {
        let b = |s: &str| s.to_owned();
        let share = |across| Change::Share {
            across,
            before: b("a"),
            after: b("b"),
            ratio: 0.25,
        };
        let beside = |across, after| Change::Beside {
            block: b("a"),
            anchor: b("b"),
            across,
            after,
        };
        let name = |name: Option<&str>| Change::Name {
            window: b("w"),
            name: name.map(str::to_owned),
        };
        let order = |before: Option<&str>| Change::Order {
            window: b("w"),
            before: before.map(str::to_owned),
        };
        #[rustfmt::skip]
        let rows = [
            (Change::Focus(b("a")), "session.focus_block", json!({"block_id": "a"})),
            (Change::Zoom { block: b("a"), on: false }, "session.zoom_block", json!({"block_id": "a", "zoom": false})),
            (Change::Swap(b("a"), b("b")), "session.swap_blocks", json!({"block_id": "a", "other_block_id": "b"})),
            (share(true), "session.resize_pane", json!({"direction": "horizontal", "before_block_id": "a", "after_block_id": "b", "ratio": 0.25})),
            (share(false), "session.resize_pane", json!({"direction": "vertical", "before_block_id": "a", "after_block_id": "b", "ratio": 0.25})),
            (beside(true, true), "session.move_block", json!({"block_id": "a", "anchor_block_id": "b", "direction": "horizontal", "side": "after"})),
            (beside(false, false), "session.move_block", json!({"block_id": "a", "anchor_block_id": "b", "direction": "vertical", "side": "before"})),
            (name(Some("x")), "session.set_window_label", json!({"window_id": "w", "label": "x"})),
            (name(None), "session.set_window_label", json!({"window_id": "w", "label": ""})),
            (order(Some("v")), "session.move_window", json!({"window_id": "w", "before_window_id": "v"})),
            (order(None), "session.move_window", json!({"window_id": "w", "before_window_id": null})),
            (Change::Close(b("w")), "session.close_window", json!({"window_id": "w", "undoable": true})),
        ];
        for (change, method, mut payload) in rows {
            payload["session_id"] = "s".into();
            assert_eq!(change.call("s"), (method, payload), "{change:?}");
        }
    }

    #[test]
    fn an_even_run_stays_even_when_split() {
        let b = |id: &str| Box::new(Layout::Block(id.into()));
        let split = |across, ratio, before, after| {
            Box::new(Layout::Split {
                across,
                ratio,
                before,
                after,
            })
        };
        let share = |before: &str, after: &str, ratio| Change::Share {
            across: true,
            before: before.into(),
            after: after.into(),
            ratio,
        };
        let pair = |ratio| split(true, ratio, b("b"), b("new"));
        #[rustfmt::skip]
        let rows = [
            ("the first split", pair(0.5), true, vec![]),
            ("the last of two", split(true, 0.5, b("a"), pair(0.5)), true, vec![share("a", "b", 1. / 3.)]),
            ("the first of two, before it", split(true, 0.5, split(true, 0.5, b("new"), b("b")), b("a")), false, vec![share("new", "a", 2. / 3.)]),
            ("sized by hand", split(true, 0.7, b("a"), pair(0.5)), true, vec![]),
            ("in a part split the other way", split(false, 0.3, b("z"), split(true, 0.5, b("a"), pair(0.5))), true, vec![share("a", "b", 1. / 3.)]),
            ("beside a part split the other way", split(true, 0.5, split(false, 0.3, b("a"), b("z")), pair(0.5)), true, vec![share("a", "b", 1. / 3.)]),
            ("not there", split(true, 0.5, b("a"), b("b")), true, vec![]),
        ];
        for (what, layout, after, want) in rows {
            assert_eq!(layout.evened("new", true, after), want, "{what}");
        }
    }

    #[test]
    fn borders_move_to_where_the_blocks_stand() {
        let b = |id: &str| Box::new(Layout::Block(id.into()));
        let split = |across, ratio, before, after| {
            Box::new(Layout::Split {
                across,
                ratio,
                before,
                after,
            })
        };
        let share = |across, before: &str, after: &str, ratio| Change::Share {
            across,
            before: before.into(),
            after: after.into(),
            ratio,
        };
        // Three in a row are two splits to Rex, whichever way it nests them.
        let left = split(true, 0.5, split(true, 0.5, b("a"), b("b")), b("c"));
        let right = split(true, 0.5, b("a"), split(true, 0.5, b("b"), b("c")));
        let row = [
            ("a", [0., 0., 1., 1.]),
            ("b", [1., 0., 1., 1.]),
            ("c", [2., 0., 2., 1.]),
        ];
        let stack = [("a", [0., 0., 1., 3.]), ("b", [0., 3., 1., 1.])];
        #[rustfmt::skip]
        let rows = [
            ("nested left, already so", &left, &row[..], vec![]),
            ("nested right", &right, &row[..], vec![share(true, "a", "b", 0.25), share(true, "b", "c", 1. / 3.)]),
            ("down", &split(false, 0.5, b("a"), b("b")), &stack[..], vec![share(false, "a", "b", 0.75)]),
            ("one block", &b("a"), &row[..], vec![]),
            ("a side not on show", &split(true, 0.5, b("a"), b("z")), &row[..], vec![]),
        ];
        for (what, layout, places, want) in rows {
            let places = places.iter().map(|(b, p)| ((*b).to_owned(), *p)).collect();
            assert_eq!(layout.shares(&places), want, "{what}");
        }
    }

    #[test]
    fn typing_is_cut_into_whole_characters() {
        let at =
            |s: &str| -> Vec<usize> { chunk_text(s.as_bytes()).iter().map(String::len).collect() };
        // An emoji (4 bytes) over the boundary goes whole into the next write.
        let straddle = format!("{}{}", "a".repeat(WRITE_CHUNK - 2), "😀");
        let cases: [(&str, String, Vec<usize>); 6] = [
            ("empty", String::new(), vec![]),
            ("short", "ls\r".into(), vec![3]),
            (
                "exactly one write",
                "a".repeat(WRITE_CHUNK),
                vec![WRITE_CHUNK],
            ),
            (
                "one over",
                "a".repeat(WRITE_CHUNK + 1),
                vec![WRITE_CHUNK, 1],
            ),
            ("emoji straddling", straddle, vec![WRITE_CHUNK - 2, 4]),
            (
                "three writes of emoji",
                "😀".repeat(WRITE_CHUNK / 2 + 1),
                vec![WRITE_CHUNK, WRITE_CHUNK, 4],
            ),
        ];
        for (name, text, want) in cases {
            assert_eq!(at(&text), want, "{name}");
            let joined: String = chunk_text(text.as_bytes()).into_iter().collect();
            assert_eq!(joined, text, "{name} loses nothing");
        }
    }

    #[test]
    fn events_count_from_one_without_gaps() {
        let cases = [
            ("first", 0, Some(1), (Seq::Apply, 1)),
            ("next", 4, Some(5), (Seq::Apply, 5)),
            ("again", 5, Some(5), (Seq::Duplicate, 5)),
            ("older", 5, Some(2), (Seq::Duplicate, 5)),
            ("skipped", 5, Some(8), (Seq::Gap, 8)),
            ("none", 5, None, (Seq::Apply, 5)),
            ("first, but not the first sent", 0, Some(3), (Seq::Gap, 3)),
        ];
        for (name, last, got, want) in cases {
            assert_eq!(seq(last, got), want, "{name}");
        }
    }

    /// Every (state, event) pair of the typing path: what it becomes, what it asks for, how many bytes it loses.
    #[test]
    fn typing_path_rows() {
        let t0 = Instant::now();
        let aged = t0 + HOLD_AGE;
        let size = || json!({"columns": 80, "rows": 24});
        let newer = || json!({"columns": 90, "rows": 30});
        let flushing = |chunks: &[&str], size: Option<Value>| Wire::Flushing {
            chunks: chunks.iter().map(|c| (*c).to_owned()).collect(),
            size,
        };
        let down = |queue: &[u8], size: Option<Value>| Wire::Down {
            queue: queue.to_vec(),
            size,
            claim: false,
            since: t0,
        };
        let owed = |queue: &[u8], size: Option<Value>| Wire::Down {
            queue: queue.to_vec(),
            size,
            claim: true,
            since: t0,
        };
        let full = vec![b'x'; HOLD_BYTES];
        let write = |c: &str| Act::Write(c.to_owned());
        use Delivery::{Lost, Ok as Done, Refused};
        // (row, from, event, at, to, act, lost)
        let rows: Vec<(&str, Wire, Event, Instant, Wire, Act, usize)> = vec![
            (
                "live+bytes",
                Wire::Live,
                Event::Bytes(b"ls".to_vec()),
                t0,
                flushing(&["ls"], None),
                write("ls"),
                0,
            ),
            (
                "live+nothing typed",
                Wire::Live,
                Event::Bytes(vec![]),
                t0,
                Wire::Live,
                Act::Idle,
                0,
            ),
            (
                "live+resize",
                Wire::Live,
                Event::Resize(size()),
                t0,
                Wire::Live,
                Act::Resize(size()),
                0,
            ),
            (
                "live+resized ok",
                Wire::Live,
                Event::Resized(Done, size()),
                t0,
                Wire::Live,
                Act::Idle,
                0,
            ),
            (
                "live+resized lost",
                Wire::Live,
                Event::Resized(Lost, size()),
                t0,
                Wire::Live,
                Act::Idle,
                0,
            ),
            (
                "live+resized refused",
                Wire::Live,
                Event::Resized(Refused, size()),
                t0,
                down(b"", Some(size())),
                Act::Idle,
                0,
            ),
            (
                "live+linked",
                Wire::Live,
                Event::Linked,
                t0,
                Wire::Live,
                Act::Idle,
                0,
            ),
            (
                "live+gone",
                Wire::Live,
                Event::Gone,
                t0,
                Wire::Live,
                Act::Idle,
                0,
            ),
            (
                "live+tick",
                Wire::Live,
                Event::Tick,
                t0,
                Wire::Live,
                Act::Idle,
                0,
            ),
            (
                "live+stray wrote",
                Wire::Live,
                Event::Wrote(Done),
                t0,
                Wire::Live,
                Act::Idle,
                0,
            ),
            (
                "down+bytes appends",
                down(b"ab", None),
                Event::Bytes(b"cd".to_vec()),
                t0,
                down(b"abcd", None),
                Act::Idle,
                0,
            ),
            (
                "down+bytes over the hold",
                down(&full[..HOLD_BYTES - 1], None),
                Event::Bytes(b"abc".to_vec()),
                t0,
                down(&[&full[..HOLD_BYTES - 1], b"a"].concat(), None),
                Act::Idle,
                2,
            ),
            (
                "down+bytes never cut a character",
                down(&full[..HOLD_BYTES - 2], None),
                Event::Bytes("é€".as_bytes().to_vec()),
                t0,
                down(&[&full[..HOLD_BYTES - 2], "é".as_bytes()].concat(), None),
                Act::Idle,
                3,
            ),
            (
                "down+resize keeps the newest",
                down(b"a", Some(size())),
                Event::Resize(newer()),
                t0,
                down(b"a", Some(newer())),
                Act::Idle,
                0,
            ),
            (
                "down+linked flushes",
                down(b"ab", Some(size())),
                Event::Linked,
                t0,
                flushing(&["ab"], Some(size())),
                write("ab"),
                0,
            ),
            (
                "down+linked, only a size",
                down(b"", Some(size())),
                Event::Linked,
                t0,
                Wire::Live,
                Act::Resize(size()),
                0,
            ),
            (
                "down+linked, nothing held",
                down(b"", None),
                Event::Linked,
                t0,
                Wire::Live,
                Act::Idle,
                0,
            ),
            (
                "down+gone drops",
                down(b"abc", Some(size())),
                Event::Gone,
                aged,
                Wire::Down {
                    queue: vec![],
                    size: Some(size()),
                    claim: false,
                    since: aged,
                },
                Act::Idle,
                3,
            ),
            (
                "down+tick, young",
                down(b"abc", None),
                Event::Tick,
                t0 + HOLD_AGE / 2,
                down(b"abc", None),
                Act::Idle,
                0,
            ),
            (
                "down+tick, aged",
                down(b"abc", None),
                Event::Tick,
                aged,
                Wire::Down {
                    queue: vec![],
                    size: None,
                    claim: false,
                    since: aged,
                },
                Act::Idle,
                3,
            ),
            (
                "down+stray wrote",
                down(b"a", None),
                Event::Wrote(Done),
                t0,
                down(b"a", None),
                Act::Idle,
                0,
            ),
            (
                "down+stray resized",
                down(b"a", None),
                Event::Resized(Done, size()),
                t0,
                down(b"a", None),
                Act::Idle,
                0,
            ),
            (
                "flushing+bytes queue behind",
                flushing(&["a"], None),
                Event::Bytes(b"b".to_vec()),
                t0,
                flushing(&["a", "b"], None),
                Act::Idle,
                0,
            ),
            (
                "flushing+resize keeps the newest",
                flushing(&["a"], None),
                Event::Resize(size()),
                t0,
                flushing(&["a"], Some(size())),
                Act::Idle,
                0,
            ),
            (
                "flushing+linked",
                flushing(&["a"], None),
                Event::Linked,
                t0,
                flushing(&["a"], None),
                Act::Idle,
                0,
            ),
            (
                "flushing+tick",
                flushing(&["a"], None),
                Event::Tick,
                aged,
                flushing(&["a"], None),
                Act::Idle,
                0,
            ),
            (
                "flushing+stray resized",
                flushing(&["a"], None),
                Event::Resized(Done, size()),
                t0,
                flushing(&["a"], None),
                Act::Idle,
                0,
            ),
            (
                "flushing+gone loses what is left",
                flushing(&["ab", "c"], None),
                Event::Gone,
                t0,
                Wire::Live,
                Act::Idle,
                3,
            ),
            (
                "flushing+wrote ok, more",
                flushing(&["a", "b"], None),
                Event::Wrote(Done),
                t0,
                flushing(&["b"], None),
                write("b"),
                0,
            ),
            (
                "flushing+wrote ok, last",
                flushing(&["a"], None),
                Event::Wrote(Done),
                t0,
                Wire::Live,
                Act::Idle,
                0,
            ),
            (
                "flushing+wrote ok, last, size waits",
                flushing(&["a"], Some(size())),
                Event::Wrote(Done),
                t0,
                Wire::Live,
                Act::Resize(size()),
                0,
            ),
            (
                "flushing+wrote refused holds all in order",
                flushing(&["ab", "c"], Some(size())),
                Event::Wrote(Refused),
                aged,
                Wire::Down {
                    queue: b"abc".to_vec(),
                    size: Some(size()),
                    claim: false,
                    since: aged,
                },
                Act::Idle,
                0,
            ),
            (
                "flushing+wrote lost drops the rest, never resends",
                flushing(&["ab", "c"], None),
                Event::Wrote(Lost),
                t0,
                Wire::Live,
                Act::Idle,
                3,
            ),
            (
                "flushing+wrote lost, size still goes",
                flushing(&["ab"], Some(size())),
                Event::Wrote(Lost),
                t0,
                Wire::Live,
                Act::Resize(size()),
                2,
            ),
            (
                "live+claim",
                Wire::Live,
                Event::Claim,
                t0,
                Wire::Live,
                Act::Claim,
                0,
            ),
            (
                "live+claim sent",
                Wire::Live,
                Event::Claimed(true),
                t0,
                Wire::Live,
                Act::Idle,
                0,
            ),
            (
                "live+claim refused",
                Wire::Live,
                Event::Claimed(false),
                t0,
                owed(b"", None),
                Act::Idle,
                0,
            ),
            (
                "down+claim is owed",
                down(b"a", None),
                Event::Claim,
                t0,
                owed(b"a", None),
                Act::Idle,
                0,
            ),
            (
                "down+claim refused",
                down(b"a", None),
                Event::Claimed(false),
                t0,
                owed(b"a", None),
                Act::Idle,
                0,
            ),
            (
                "down+linked, the claim goes first",
                owed(b"a", Some(size())),
                Event::Linked,
                t0,
                down(b"a", Some(size())),
                Act::Claim,
                0,
            ),
            (
                "down+claim sent, then what was held",
                down(b"a", Some(size())),
                Event::Claimed(true),
                t0,
                flushing(&["a"], Some(size())),
                write("a"),
                0,
            ),
            (
                "flushing+claim",
                flushing(&["a"], None),
                Event::Claim,
                t0,
                flushing(&["a"], None),
                Act::Claim,
                0,
            ),
            (
                "flushing+claim sent",
                flushing(&["a"], None),
                Event::Claimed(true),
                t0,
                flushing(&["a"], None),
                Act::Idle,
                0,
            ),
        ];
        for (row, from, event, at, to, act, lost) in rows {
            assert_eq!(from.on(event, at), (to, act, lost), "{row}");
        }
        assert_eq!(down(b"a", None).expires(), Some(aged));
        assert_eq!(
            (Wire::Live.expires(), flushing(&["a"], None).expires()),
            (None, None)
        );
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
