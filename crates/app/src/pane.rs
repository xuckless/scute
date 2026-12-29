//! One terminal pane: a session's bytes in, the grid out. libghostty parses; we draw each row's runs at their
//! columns with GPUI's text system, and put shown things (pictures) over the rows `scee` reserved for them.

mod arrival;

use crate::drop::Put;
use crate::field::{Field, FieldEvent};
use crate::find::Find;
use crate::grid::paint;
use crate::inlay::{Effect, Shown, Stands};
use crate::look::{Look, caps, to_vt, vt};
use crate::menu::{Place, Row};
use crate::metrics::{Face, Metrics};
use crate::restore::Saved;
use crate::shell::Axis;
use arrival::{Arrival, Told};
use base64::Engine as _;
use parallax::gpui::{
    AppContext as _, Bounds, ClipboardItem, ClipboardKind, Context, CursorStyle,
    ElementInputHandler, EntityInputHandler, EventEmitter, ExternalPaths, FocusHandle,
    HitboxBehavior, IntoElement, KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement, Pixels, Point, Render,
    ScrollEvent, Size, Styled, Task, UTF16Selection, WeakEntity, Window, canvas, div, px,
};
use parallax::motion::{Curves, Timing};
use parallax::prelude::*;
use scute_config::scee::{Opens, Show};
use scute_config::{Allow, Chord, Platform, Rgb};
use scute_session::{
    Answers, Backend, Colours, Error, Input, Killed, LinkState, Output, Pane, Remote, open_first,
};
use scute_vt::keys::Stroke;
use scute_vt::links::path_and_place;
use scute_vt::scan::{Kind, fields};
use scute_vt::{
    Frame, Leave, News, Pasted, Pointer, Press, Progress, Replies, Scroll, Surface, Term,
};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// What an agent (or any program) last said about itself, from OSC 7501 or Rex's program status.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Status {
    pub state: String,
    pub message: String,
}

/// Where the pane's program is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Life {
    Running,
    /// The link to Rex dropped; the pane comes back by itself (attempt counts from 1).
    Reconnecting(u32),
    Exited(Option<i32>),
    Closed(String),
}

/// A pane about to be: how it opens (off the window's thread: a server may take its time), what it is called until
/// then, and what it is kept as meanwhile (`State`).
pub struct Opening {
    pub open: Box<dyn FnOnce() -> Result<Pane, Error> + Send>,
    pub place: String,
    pub saved: Saved,
}

impl Opening {
    /// On the first of `backends` that opens.
    pub fn first(backends: Vec<Backend>, place: &str, saved: Saved) -> Self {
        Self {
            open: Box::new(move || open_first(&backends, 80, 24)),
            place: place.to_owned(),
            saved,
        }
    }
}

/// Where the pane's program is reached.
enum Seat {
    /// On its way. What is typed meanwhile is held, in order, and goes to the program first.
    Opening {
        arrival: Arc<Mutex<Arrival>>,
        held: (async_channel::Sender<Input>, async_channel::Receiver<Input>),
        saved: Saved,
    },
    Open(Pane),
}

/// How long the window's thread feeds one pane before it draws and hears keys again, and the pause between two such
/// turns. The pause is a timer because GPUI runs every task that is ready before it looks at the window's events: a
/// pane that never waited would lock them out for as long as its program floods it.
const TURN: Duration = Duration::from_millis(4);
const PAUSE: Duration = Duration::from_millis(1);

/// What a pane asks of the window around it.
pub enum PaneEvent {
    /// Its program is reached: `TermPane::remote` and `at` are the real ones from here on.
    Opened,
    /// Its program said something. An event and no `notify`: the tab strip reads every pane, so GPUI would draw the
    /// whole window again for the output of one behind another tab. The window notifies the ones on show.
    Output,
    /// Run this program in a tab of its own.
    Run(Vec<String>),
    /// An app action by its `ui.json` name, such as `newTab`, from the pane's menu.
    Action(&'static str),
    /// The program rang the bell.
    Bell,
    /// The program asked for a desktop notification (OSC 9, OSC 777).
    Notify { title: String, body: String },
    /// The program's progress (OSC 9;4) changed; `Done` when it's gone.
    Progress(Progress),
    /// The program ended: its pane goes.
    Ended,
    /// A command ended, after running this long (OSC 133 marks).
    Finished(Duration),
}

/// A link under the pointer: its viewport row, first and last column, and where it goes.
#[derive(Clone, Debug, PartialEq)]
struct Link {
    row: u16,
    from: u16,
    to: u16,
    to_url: String,
}

/// What the mouse is doing on this pane: one of these, never two.
#[derive(Clone, Debug, PartialEq)]
enum Mouse {
    /// No button of ours is down; the link under the pointer, if one underlines.
    Idle(Option<Link>),
    /// This button went down over the grid and isn't up yet: its moves and its release are ours, wherever they
    /// land. Another button meanwhile is not heard.
    Pressed(Press),
    /// The scrollbar is held: moves scroll the view.
    Bar,
}

impl Mouse {
    /// What a press, a release or a move makes of the mouse, and whether the terminal hears of it. Every pair is
    /// written out: a new state or event gets its rows here (and in the test's table).
    fn after(&self, what: Pointer) -> (Mouse, bool) {
        match (what, self) {
            (Pointer::Down(p), Mouse::Idle(_)) => (Mouse::Pressed(p), true),
            // One button at a time: a second one while the first is held, or while the bar is, is not heard.
            (Pointer::Down(_), Mouse::Pressed(q)) => (Mouse::Pressed(*q), false),
            (Pointer::Down(_), Mouse::Bar) => (Mouse::Bar, false),
            (Pointer::Up(p), Mouse::Pressed(q)) if p == *q => (Mouse::Idle(None), true),
            // A release of a button that never went down here.
            (Pointer::Up(_), Mouse::Pressed(q)) => (Mouse::Pressed(*q), false),
            (Pointer::Up(_), Mouse::Idle(link)) => (Mouse::Idle(link.clone()), false),
            (Pointer::Up(Press::Left), Mouse::Bar) => (Mouse::Idle(None), false),
            (Pointer::Up(Press::Middle | Press::Right), Mouse::Bar) => (Mouse::Bar, false),
            (Pointer::Move, Mouse::Idle(link)) => (Mouse::Idle(link.clone()), true),
            (Pointer::Move, Mouse::Pressed(q)) => (Mouse::Pressed(*q), true),
            (Pointer::Move, Mouse::Bar) => (Mouse::Bar, false),
        }
    }
}

/// The one panel a pane shows over its grid.
#[derive(Clone, Debug, PartialEq)]
enum Popup {
    None,
    /// The right-click menu, where it opened, and the link it is about when it opened on one.
    Menu {
        at: Point<Pixels>,
        link: Option<String>,
    },
    /// Files dropped here, whose paths went to the prompt as `typed` letters: they can go `into` the pane's folder
    /// instead.
    Dropped {
        at: Point<Pixels>,
        paths: Vec<PathBuf>,
        typed: usize,
        /// How much had gone to the program by then: after anything more, the letters are no longer the last ones.
        sent: u64,
        into: PathBuf,
    },
    /// A paste that could run commands, waiting for a yes (`primary`: from the primary selection).
    Ask {
        text: String,
        primary: bool,
    },
}

pub struct TermPane {
    term: Term,
    seat: Seat,
    frame: Option<Rc<Frame>>,
    /// The colour the header wears, following a full-screen program's top row once a change has held.
    header: Header,
    /// The look at a header's change when it would have held; the next change's takes its place.
    _hold: Option<Task<()>>,
    pub focus: FocusHandle,
    look: Look,
    chords: Rc<Vec<(String, Chord)>>,
    zoom: f32,
    pub grid: (u16, u16),
    /// The grid's area as last laid out.
    area: Size<Pixels>,
    /// Where the grid starts in the window, and a cell's size, as last laid out (the wheel finds its cell by them).
    origin: Point<Pixels>,
    cell_size: (Pixels, Pixels),
    scroll_rows: f32,
    /// How far the rows stand higher than the view's top row, in pixels (scrolling by pixels, under a row).
    lift: f32,
    pub status: Status,
    /// When the running command started (OSC 133 C), if one runs.
    ran: Option<Instant>,
    /// The program in front, as the session last said (`Pane::look`); empty until it says, when the title stands in.
    command: String,
    /// When we last asked which program is in front.
    looked: Option<Instant>,
    /// Which look is the newest: a slower older `process()` reply must not overwrite it.
    look_gen: u64,
    /// The look owed for output that came before the last one's wait was over.
    look_later: Option<Task<()>>,
    pub life: Life,
    pub place: String,
    shown: Vec<Shown>,
    /// What `scee` shows in a split beside this terminal.
    pub(crate) aside: Option<Aside>,
    /// The last shown thing's id; each new one takes the next.
    shown_ids: u64,
    /// What the program says of its progress (OSC 9;4), while it says anything.
    pub progress: Option<Progress>,
    /// The program rang or notified since the pane last had the keys.
    pub unread: bool,
    /// The find bar, while it's open.
    find: Option<Find>,
    /// What gets the keys at the next draw (the find bar, or the grid when it closes).
    hand_keys: Option<FocusHandle>,
    mouse: Mouse,
    popup: Popup,
    /// How many times bytes have gone to the program.
    sent: std::cell::Cell<u64>,
    /// The end of the output so far: a clipboard query can come in two pieces.
    tail: Vec<u8>,
    /// When output last came: the caret doesn't glide while it streams.
    streamed: Instant,
    /// A resize waiting to settle, and the scrollback squeeze waiting for output to rest.
    _settle: Option<Task<()>>,
    _idle: Option<Task<()>>,
    /// Kitty graphics images made for drawing, and the next animation frame's wake-up.
    pictures: crate::kitty::Cache,
    /// Text the input method is still composing, drawn underlined at the cursor.
    preedit: Option<String>,
    /// The animations' clock starts here.
    born: Instant,
    _animate: Option<Task<()>>,
    /// The caret's half of its blink: shown or not. Output brings it back at once.
    caret_on: bool,
    /// Scrolls the view while a selection drag is past the top or bottom edge.
    _autoscroll: Option<Task<()>>,
    /// Whether the pane had the keys at its last draw, so a change is told to a program that asked (mode 1004).
    had_focus: bool,
    _pump: Task<()>,
    _blink: Task<()>,
}

impl EventEmitter<PaneEvent> for TermPane {}

/// A split beside a terminal with what its `scee` shows. It is the pane's own, no pane of the tab: it goes where its
/// terminal goes and closes with it, and Rex, which has no such thing, never hears of it.
pub(crate) struct Aside {
    pub shown: Shown,
    pub axis: Axis,
    /// The terminal's share of the two.
    pub share: f32,
    pub view: Entity<Viewer>,
}

/// Draws a pane's `Aside`.
pub struct Viewer {
    pane: WeakEntity<TermPane>,
}

impl Render for Viewer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let drawn = self.pane.update(cx, |p, cx| {
            let (remote, me) = (p.remote().cloned(), cx.entity().downgrade());
            let shown = &mut p.aside.as_mut()?.shown;
            let (stands, remote) = (Stands::Pane, remote.as_ref());
            Some(crate::inlay::draw(
                shown,
                stands,
                p.cell_size,
                &p.look,
                &me,
                remote,
                window,
                cx,
            ))
        });
        let pane = self.pane.clone();
        div()
            .relative()
            .size_full()
            .capture_key_down(move |ev, window, cx| {
                let _ = pane.update(cx, |p, cx| p.release_keys(ev, window, cx));
            })
            .children(drawn.ok().flatten())
    }
}

/// The pane's right-click menu: (label, action, icon); an empty label is a separator. Add a row to add an item; its
/// shortcut comes from the action's binding in `ui.json`.
const MENU: &[(&str, &str, &str)] = &[
    ("Copy", "copy", "copy"),
    ("Paste", "paste", "paste"),
    ("Select all", "selectAll", ""),
    ("Copy last output", "copyOutput", "copy"),
    ("", "", ""),
    ("Find", "find", "search"),
    ("Clear", "clear", ""),
    ("", "", ""),
    ("Split right", "splitRight", "split-right"),
    ("Split left", "splitLeft", ""),
    ("Split down", "splitDown", "split-down"),
    ("Split up", "splitUp", ""),
    ("Zoom pane", "zoomPane", "expand"),
    ("Close pane", "closePane", "x"),
    ("", "", ""),
    ("New tab", "newTab", "plus"),
    ("Close tab", "closeTab", "x"),
    ("", "", ""),
    ("Next theme", "theme", "contrast"),
];

/// `%XX` back to the byte it stands for; a `%` that starts none stays as it is.
fn unescape(path: &str) -> String {
    let mut parts = path.split('%');
    let mut out = parts.next().unwrap_or_default().as_bytes().to_vec();
    for part in parts {
        let byte = part.get(..2).and_then(|h| u8::from_str_radix(h, 16).ok());
        match byte {
            Some(b) => {
                out.push(b);
                out.extend_from_slice(&part.as_bytes()[2..]);
            }
            None => {
                out.push(b'%');
                out.extend_from_slice(part.as_bytes());
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// How much of the stream is kept from one chunk to the next: more than a clipboard query is long.
const QUERY: usize = 32;

/// Whether `chunk` brings the `?` of a clipboard query (`ESC ] 52 ; <which> ; ?`), however much of its start came
/// before. `tail` is the end of what did, and is left as the end of the stream with `chunk` on it.
fn asks_clipboard(tail: &mut Vec<u8>, chunk: &[u8]) -> bool {
    let is_query = |before: &[u8]| {
        let Some(mut head) = before.strip_suffix(b";") else {
            return false;
        };
        while let [rest @ .., c] = head
            && c.is_ascii_alphanumeric()
        {
            head = rest;
        }
        head.ends_with(b"\x1b]52;")
    };
    // Only a `?` near the start can have its own start in the chunk before.
    let kept = tail.len();
    tail.extend_from_slice(&chunk[..chunk.len().min(QUERY)]);
    let asks = (chunk.iter().enumerate())
        .filter(|(_, c)| **c == b'?')
        .any(|(i, _)| match i < QUERY {
            true => is_query(&tail[..kept + i]),
            false => is_query(&chunk[..i]),
        });
    if chunk.len() > QUERY {
        tail.clear();
        tail.extend_from_slice(&chunk[chunk.len() - QUERY..]);
    } else {
        tail.drain(..tail.len().saturating_sub(QUERY));
    }
    asks
}

/// A file an editor can show: no NUL in its first bytes.
fn is_text(path: &std::path::Path) -> bool {
    let mut head = [0; 1024];
    std::fs::File::open(path)
        .and_then(|mut f| std::io::Read::read(&mut f, &mut head))
        .is_ok_and(|n| !head[..n].contains(&0))
}

impl TermPane {
    pub fn new(
        opening: Opening,
        look: Look,
        chords: Rc<Vec<(String, Chord)>>,
        cx: &mut Context<Self>,
    ) -> Self {
        let replies = Replies::Drop;
        let mut term = Term::new(80, 24, look.ui.scroll.scrollback, replies).unwrap_or_else(|e| {
            // A setting the terminal core rejects costs one pane its fancy size, not the app.
            log::error!("terminal ({e:?}); retrying with the default scrollback");
            Term::new(80, 24, 10_000, replies).unwrap_or_else(|e| {
                log::error!("terminal: {e:?}");
                std::process::exit(1)
            })
        });
        Self::colour(&mut term, &look, None);
        let Opening { open, place, saved } = opening;
        let arrival = Arc::new(Mutex::new(Arrival::Coming));
        let (wake, woken) = async_channel::bounded(1);
        cx.background_executor()
            .spawn({
                let arrival = arrival.clone();
                async move {
                    let pane = open().inspect_err(|e| log::error!("no session: {e}"));
                    // With the pane gone meanwhile, what nobody takes is dropped with this: a local program goes with
                    // it, one in Rex stays there, as they do for an open pane.
                    Arrival::tell(&arrival, Told::Came(pane.ok()));
                    let _ = wake.send(()).await;
                }
            })
            .detach();
        let seat = Seat::Opening {
            arrival: arrival.clone(),
            held: async_channel::unbounded(),
            saved,
        };
        let pump = cx.spawn(async move |this, cx| {
            // An error is an opening that died: there is nothing to claim then, as when it failed.
            let _ = woken.recv().await;
            // Claimed and seated in one go on the window's thread: ending it finds it in one place or the other.
            let claimed = this.update(cx, |p, cx| match Arrival::tell(&arrival, Told::Claim) {
                Some(pane) => {
                    let output = pane.output.clone();
                    p.opened(pane, cx);
                    Some(output)
                }
                None => {
                    p.take(Output::Exited(None), cx);
                    None
                }
            });
            let Ok(Some(output)) = claimed else {
                return;
            };
            while let Ok(first) = output.recv().await {
                let alive = this.update(cx, |p, cx| {
                    let end = Instant::now() + TURN;
                    p.take(first, cx);
                    while Instant::now() < end
                        && let Ok(more) = output.try_recv()
                    {
                        p.take(more, cx);
                    }
                    if p.look.ui.scroll.idle > 0.0 {
                        p.rest(cx);
                    }
                    cx.emit(PaneEvent::Output);
                });
                if alive.is_err() {
                    break;
                }
                cx.background_executor().timer(PAUSE).await;
            }
        });
        let blink = Self::blink(look.ui.prompt.blink, cx);
        let mut pane = Self {
            term,
            caret_on: true,
            _autoscroll: None,
            had_focus: false,
            _blink: blink,
            place,
            seat,
            frame: None,
            header: Header::Own,
            _hold: None,
            focus: cx.focus_handle(),
            look,
            chords,
            zoom: 1.0,
            grid: (0, 0),
            area: Size::default(),
            origin: Point::default(),
            cell_size: (px(1.), px(1.)),
            scroll_rows: 0.0,
            lift: 0.0,
            status: Status::default(),
            life: Life::Running,
            shown: Vec::new(),
            aside: None,
            shown_ids: 0,
            progress: None,
            unread: false,
            ran: None,
            command: String::new(),
            looked: None,
            look_gen: 0,
            look_later: None,
            find: None,
            hand_keys: None,
            mouse: Mouse::Idle(None),
            popup: Popup::None,
            sent: Default::default(),
            tail: Vec::new(),
            streamed: Instant::now(),
            _settle: None,
            _idle: None,
            pictures: crate::kitty::Cache::new(),
            born: Instant::now(),
            preedit: None,
            _animate: None,
            _pump: pump,
        };
        pane.limits(cx);
        pane
    }

    /// The program is reached: it hears what was typed meanwhile, and its output comes from here on.
    fn opened(&mut self, pane: Pane, cx: &mut Context<Self>) {
        self.place = pane.place.clone();
        self.term.set_replies(match pane.answers {
            Answers::Us => Replies::Send,
            Answers::Server => Replies::Drop,
        });
        Self::colour(&mut self.term, &self.look, pane.remote.as_ref());
        match std::mem::replace(&mut self.seat, Seat::Open(pane)) {
            Seat::Opening {
                held: (_, held), ..
            } => {
                while let Ok(input) = held.try_recv() {
                    self.send(cx, input);
                }
            }
            Seat::Open(_) => {}
        }
        cx.emit(PaneEvent::Opened);
        cx.notify();
    }

    /// The caret's blink, a half every `period` ms; none at 0.
    fn blink(period: f32, cx: &mut Context<Self>) -> Task<()> {
        let period = Duration::from_millis(period as u64);
        cx.spawn(async move |this, cx| {
            if period.is_zero() {
                return;
            }
            loop {
                cx.background_executor().timer(period).await;
                // Only while something blinks (a focused blinking caret, SGR 5 text): an idle pane draws nothing.
                let alive = this.update(cx, |p, cx| {
                    let blinks = p.frame.as_ref().is_some_and(|f| {
                        (p.had_focus && f.cursor.is_some_and(|c| c.blinking))
                            || f.rows.iter().flatten().any(|r| r.look.blink)
                    });
                    if blinks || !p.caret_on {
                        p.caret_on = !p.caret_on;
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
    }

    /// The settings the terminal itself keeps: scrollback limits, and what trust lets programs do with the
    /// clipboard on this pane's host.
    fn limits(&mut self, cx: &mut Context<Self>) {
        let s = &self.look.ui.scroll;
        let bytes = (s.scrollback_bytes > 0).then_some(s.scrollback_bytes);
        if let Err(e) = self.term.set_scrollback(s.scrollback, bytes) {
            log::warn!("scrollback: {e:?}");
        }
        let option = OPTION_AS_ALT
            .iter()
            .find(|(n, _)| *n == self.look.ui.keyboard.option_as_alt)
            .map_or(scute_vt::OptionAsAlt::False, |(_, o)| *o);
        self.term.set_option_as_alt(option);
        let m = &self.look.ui.mouse;
        let click = Duration::from_millis(m.click as u64);
        if let Err(e) = self.term.set_selecting(&m.word_breaks, click) {
            log::warn!("selecting: {e:?}");
        }
        let images = (self.look.ui.pictures.memory * 1048576.) as u64;
        if let Err(e) = self.term.set_image_limit(images) {
            log::warn!("pictures: {e:?}");
        }
        let rules = crate::live::design(cx)
            .trust
            .rules_for(&self.whereabouts().0);
        let leave = |a: Allow| {
            if a == Allow::Show {
                Leave::Allow
            } else {
                Leave::Deny
            }
        };
        self.term
            .set_clipboard(leave(rules.clipboard_write), leave(rules.clipboard_read));
    }

    /// The trust rule for following links on this pane's host.
    fn follow(&self, cx: &Context<Self>) -> Allow {
        crate::live::design(cx)
            .trust
            .rules_for(&self.whereabouts().0)
            .follow_links
    }

    /// Wears the look's colours, and gives them to Rex too (`ui.json` `rex.pushTheme`). Gives what a program that
    /// asked to hear of light and dark (mode 2031) is owed: nothing before it has asked.
    fn colour(term: &mut Term, look: &Look, remote: Option<&Remote>) -> Vec<u8> {
        let r = &look.roles;
        let ansi = look.ansi.map(to_vt);
        if let Err(e) = term.set_colors(to_vt(r.ink), to_vt(r.ground), to_vt(r.accent), ansi) {
            log::warn!("terminal colours: {e:?}");
        }
        if let Some(remote) = remote.filter(|_| look.ui.rex.push_theme) {
            remote.set_theme(&Colours {
                foreground: r.ink.hex(),
                background: r.ground.hex(),
                cursor: r.accent.hex(),
                palette: (0..)
                    .zip(look.ansi)
                    .map(|(i, c)| format!("{i}={}", c.hex()))
                    .collect(),
                scheme: if look.light { "light" } else { "dark" }.into(),
            });
        }
        term.set_dark(!look.light).unwrap_or_else(|e| {
            log::warn!("light or dark: {e:?}");
            Vec::new()
        })
    }

    /// Ends its shell and every program in it. One still opening is ended as soon as it is there.
    pub fn kill(&self) -> std::sync::mpsc::Receiver<Killed> {
        match &self.seat {
            Seat::Open(pane) => pane.kill(),
            Seat::Opening { arrival, .. } => {
                let (done, gone) = std::sync::mpsc::channel();
                Arrival::tell(arrival, Told::End(done));
                gone
            }
        }
    }

    /// The Rex block behind this pane, for files, status and the rest; `None` for a local shell, and until it is open.
    pub fn remote(&self) -> Option<&Remote> {
        match &self.seat {
            Seat::Open(pane) => pane.remote.as_ref(),
            Seat::Opening { .. } => None,
        }
    }

    /// The Rex session and block it shows, or is opening on.
    pub fn at(&self) -> Option<(&str, &str)> {
        match &self.seat {
            Seat::Open(pane) => (pane.remote.as_ref()).map(|r| (&*r.at.session, &*r.at.block)),
            Seat::Opening { saved, .. } => match saved {
                Saved::Shell(_, session, block) => Some((session, block)),
                Saved::Pane(_) | Saved::Across(_) | Saved::Down(_) => None,
            },
        }
    }

    /// Whether its last drawing holds until it is notified. Pages, films and controls in it are placed anew by every
    /// draw, so a pane with any is drawn each time.
    pub fn keeps_still(&self) -> bool {
        self.shown.is_empty()
    }

    /// What it is kept as while it is still opening.
    pub fn opening(&self) -> Option<&Saved> {
        match &self.seat {
            Seat::Opening { saved, .. } => Some(saved),
            Seat::Open(_) => None,
        }
    }

    /// Whether Rex answers for the terminal, or it is ours to answer and size.
    fn answers(&self) -> Answers {
        match &self.seat {
            Seat::Open(pane) => pane.answers,
            Seat::Opening { .. } => Answers::Us,
        }
    }

    pub fn set_look(
        &mut self,
        look: Look,
        chords: Rc<Vec<(String, Chord)>>,
        cx: &mut Context<Self>,
    ) {
        let remote = self.remote().cloned();
        let told = Self::colour(&mut self.term, &look, remote.as_ref());
        // Rex answers its own programs.
        if !told.is_empty() && self.answers() == Answers::Us {
            self.send(cx, Input::Bytes(told));
        }
        if look.ui.prompt.blink != self.look.ui.prompt.blink {
            self._blink = Self::blink(look.ui.prompt.blink, cx);
        }
        if let Some(f) = &self.find {
            let l = look.clone();
            f.field.update(cx, |f, cx| f.set_look(l, cx));
        }
        self.chords = chords;
        self.look = look;
        self.limits(cx);
        self.frame = None;
        cx.notify();
    }

    /// Rex or this machine: who runs the program.
    pub fn via(&self) -> &'static str {
        match self.answers() {
            Answers::Server => "rex",
            Answers::Us => "local",
        }
    }

    /// (host, path) of the working directory from OSC 7 (`file://host/path`), home as `~`.
    pub fn whereabouts(&self) -> (String, String) {
        let url = self.term.pwd();
        let rest = url.strip_prefix("file://").unwrap_or(&url);
        let (host, path) = rest
            .split_once('/')
            .map_or((String::new(), rest.to_owned()), |(h, p)| {
                (h.to_owned(), format!("/{p}"))
            });
        // A file address percent-encodes every byte a path may hold that an address may not.
        let path = match url.starts_with("file://") {
            true => unescape(&path),
            false => path,
        };
        // A Windows drive comes as `/C:/...`; the slash before it is the address's, not the path's.
        let path = match path.as_bytes() {
            [b'/', _, b':', ..] if cfg!(windows) => path[1..].to_owned(),
            _ => path,
        };
        // `~` stands for home itself and what is in it, never a neighbour whose name only starts alike.
        let home = scute_config::store::home_dir().unwrap_or_default();
        let path = match path.strip_prefix(&*home.to_string_lossy()) {
            Some(tail)
                if !home.as_os_str().is_empty() && (tail.is_empty() || tail.starts_with('/')) =>
            {
                format!("~{tail}")
            }
            _ => path,
        };
        (host, path)
    }

    /// The colour the header wears (`Header`) and how solid it is: a program's own, solid as its cells are, else the
    /// terminal's ground, as see-through as the grid paints it (`pane.opacity`).
    pub fn header_ground(&self) -> (Rgb, f32) {
        let own = self
            .frame
            .as_ref()
            .map_or(to_vt(self.look.roles.ground), |f| f.bg);
        let (c, solid) = match self.header.worn() {
            Some(c) => (c, 1.),
            None => (own, self.look.ui.pane.opacity),
        };
        (Rgb([c.0, c.1, c.2]), solid)
    }

    /// The colour a full-screen program paints its top row in, none where that is mostly the terminal's own ground:
    /// the one over `TAKES` of the row, or the one the header wears while it keeps `KEEPS`. So two colours near half
    /// each never pass the header back and forth.
    fn top_ground(&self) -> Option<scute_vt::Rgb> {
        let frame = self.frame.as_ref()?;
        let mut cover: Vec<(scute_vt::Rgb, u16)> = Vec::new();
        for run in frame.rows.first()? {
            let bg = match run.look.inverse {
                true => Some(run.look.fg.unwrap_or(frame.fg)),
                false => run.look.bg,
            };
            let Some(bg) = bg else { continue };
            match cover.iter_mut().find(|(c, _)| *c == bg) {
                Some((_, n)) => *n += run.cols,
                None => cover.push((bg, run.cols)),
            }
        }
        leading(&cover, frame.cols, self.header.worn())
    }

    /// Takes the terminal's newest frame and moves the header on with it. The window calls this before it draws the
    /// pane's header, so header and grid show the same frame: a header moved on by the pane's own draw came a draw
    /// late, and GPUI drops a `notify` made while it draws, so "a draw late" was whenever something else drew next.
    pub fn catch_up(&mut self, cx: &mut Context<Self>) {
        let now = Instant::now();
        let ev = match self.term.frame() {
            Ok(Some(f)) => {
                self.frame = Some(Rc::new(f));
                match self.term.alternate_screen() {
                    true => HeaderEvent::Program(self.top_ground()),
                    false => HeaderEvent::Shell,
                }
            }
            Ok(None) => HeaderEvent::Tick,
            Err(e) => {
                log::warn!("frame: {e:?}");
                HeaderEvent::Tick
            }
        };
        let settle = Duration::from_millis(self.look.ui.pane.header_settle_ms);
        self.header = self.header.next(ev, now, settle);
        // A change that starts holding now is looked at again when it would have held.
        if let Header::Changing { since, hold, .. } = self.header
            && since == now
        {
            self._hold = Some(cx.spawn(async move |me, cx| {
                cx.background_executor().timer(hold).await;
                let _ = me.update(cx, |_, cx| cx.notify());
            }));
        }
    }

    /// What its session is called, or `local`.
    pub fn place(&self) -> &str {
        &self.place
    }

    /// What the tab is called and what is under its name. A shell's own `user@host:path` title becomes the folder,
    /// with the host under it; a program's title stays, with the path under it.
    pub fn names(&self) -> (String, String) {
        let (host, path) = self.whereabouts();
        let title = self.term.title();
        let prompt = title.contains('@') && title.contains(':') && !title.contains(' ');
        let folder = path
            .rsplit('/')
            .find(|s| !s.is_empty())
            .unwrap_or(&path)
            .to_owned();
        match (prompt || title.is_empty(), folder.is_empty()) {
            (true, false) => (
                folder,
                if path.len() > 1 && path.contains('/') {
                    path
                } else {
                    host
                },
            ),
            (true, true) => (self.place.clone(), host),
            (false, _) => (title, path),
        }
    }

    pub fn zoom(&mut self, by: f32, cx: &mut Context<Self>) {
        self.zoom = if by == 0.0 {
            1.0
        } else {
            (self.zoom + by).clamp(0.6, 3.0)
        };
        cx.notify();
    }

    /// The program in front, by its command (`ui.json` `programs`): what the session says when we know it, else what
    /// the title names when we know that (Rex never shows arguments, so `sh /usr/bin/command claude` is only `sh` to
    /// it, while the title says Claude Code), else what the session says.
    pub fn program(&self) -> String {
        let programs = &self.look.ui.programs;
        if programs.knows(&self.command) {
            return self.command.clone();
        }
        // The first plain word of the title that is a program (`✳ Claude Code`); a path (`~/Dev/git`) names a folder.
        let title = self.term.title();
        let titled = title
            .split_whitespace()
            .filter(|w| !w.contains(['/', '\\', ':']))
            .map(|w| programs.command([w]))
            .find(|c| programs.knows(c));
        match (titled, self.command.is_empty()) {
            (Some(titled), _) => titled,
            (None, true) => programs.command(title.split_whitespace()),
            (None, false) => self.command.clone(),
        }
    }

    /// Asks which program is in front: on output at most every `programs.lookMs`, at once on a prompt mark.
    fn look(&mut self, now: bool, cx: &mut Context<Self>) {
        let wait = Duration::from_millis(self.look.ui.programs.look_ms);
        let since = self.looked.map_or(wait, |t| t.elapsed());
        if !now && since < wait {
            // One look when the wait is over: a program that draws once and then sits still is seen too.
            if self.look_later.is_none() {
                self.look_later = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(wait - since).await;
                    let _ = this.update(cx, |p, cx| p.look(true, cx));
                }));
            }
            return;
        }
        self.looked = Some(Instant::now());
        // Dropping the task that is calling us is fine: it has nothing left to do.
        self.look_later = None;
        let Some(remote) = self.remote().cloned() else {
            return self.send(cx, Input::Look);
        };
        self.look_gen += 1;
        let stamp = self.look_gen;
        cx.spawn(async move |this, cx| {
            let Ok(process) = remote.process().await else {
                return;
            };
            // Rex names a process by its script, argv0 or name; a login shell's argv0 starts with `-`.
            let f = &process["foreground"];
            let first = f["argv0"].as_str().or(f["name"].as_str());
            let words = [
                first.map(|w| w.trim_start_matches('-')),
                f["script"].as_str(),
            ];
            let words: Vec<String> = words.into_iter().flatten().map(str::to_owned).collect();
            let _ = this.update(cx, |p, cx| p.front(words, stamp, cx));
        })
        .detach();
    }

    /// The program in front is the one `words` runs — unless this look was already superseded.
    fn front(&mut self, words: Vec<String>, stamp: u64, cx: &mut Context<Self>) {
        if stamp != self.look_gen {
            return;
        }
        let command = (self.look.ui.programs).command(words.iter().map(String::as_str));
        if command != self.command {
            self.command = command;
            cx.notify();
        }
    }

    /// One message from the session.
    fn take(&mut self, out: Output, cx: &mut Context<Self>) {
        match out {
            Output::Bytes(b) => {
                // The text moves under the pointer: the link it underlined is found again at its next move.
                if let Mouse::Idle(Some(_)) = self.mouse {
                    self.mouse = Mouse::Idle(None);
                }
                self.look(false, cx);
                self.caret_on = true;
                self.streamed = Instant::now();
                // A program asking for the clipboard (OSC 52 `?`) gets what is there now. Read only when asked:
                // every chunk of output comes through here.
                if asks_clipboard(&mut self.tail, &b)
                    && matches!(self.answers(), Answers::Us)
                    && crate::live::design(cx)
                        .trust
                        .rules_for(&self.whereabouts().0)
                        .clipboard_read
                        == Allow::Show
                {
                    let clip = cx.read_clipboard(ClipboardKind::Standard);
                    self.term
                        .set_clip(clip.and_then(|c| c.text()).unwrap_or_default());
                }
                let signals = self.term.feed(&b);
                // A Rex snapshot that could not be taken: the screen starts empty, and the person is told why.
                if let Some(why) = self.term.take_snapshot_fault() {
                    log::warn!("the session's history was dropped: {why:?}");
                    crate::toast::say(cx, "historyLost");
                }
                for s in signals {
                    match s.kind {
                        Kind::Scee => {
                            if let Some(mut show) = Show::decode(&fields(&s.body)) {
                                // A command that leaves its width out gets ours (`ui.json` `inlay.cols`).
                                if show.flag("cols").is_none() {
                                    show.cols = self.look.ui.inlay.cols;
                                }
                                self.shown_ids += 1;
                                let (host, opens) = (self.whereabouts().0, show.opens);
                                let anchor = self.term.anchor(s.row, s.col);
                                let at = (s.row, s.col);
                                let shown = Shown::new(self.shown_ids, at, anchor, show, host);
                                match opens {
                                    Opens::Line => self.shown.push(shown),
                                    Opens::Split => self.show_aside(shown, cx),
                                }
                            }
                        }
                        Kind::Status => self.status = status(&fields(&s.body)),
                        // A command starts (OSC 133 C) and ends (D): how long it ran, for "finished" notices.
                        Kind::Prompt => match s.body.first().inspect(|_| self.look(true, cx)) {
                            Some(b'C') => self.ran = Some(Instant::now()),
                            Some(b'D') => {
                                if let Some(t) = self.ran.take() {
                                    cx.emit(PaneEvent::Finished(t.elapsed()))
                                }
                            }
                            _ => {}
                        },
                        // `clear` or Ctrl+L: what showed on the screen's rows goes with them; the history keeps its own.
                        Kind::Erased => {
                            let term = &self.term;
                            self.shown
                                .retain(|s| s.anchor.as_ref().is_some_and(|a| !term.on_screen(a)));
                            // The split stays; the row its command was on is another's now.
                            if let Some(s) = self.aside.as_mut().map(|a| &mut a.shown)
                                && s.anchor.as_ref().is_some_and(|a| term.on_screen(a))
                            {
                                s.anchor = None;
                            }
                        }
                        Kind::Rex | Kind::Iterm | Kind::Sixel => {}
                    }
                }
                let reply = self.term.take_replies();
                if !reply.is_empty() {
                    self.send(cx, Input::Bytes(reply));
                }
                for news in self.term.take_news() {
                    match news {
                        News::Named => self.limits(cx),
                        News::Bell => {
                            self.unread = true;
                            cx.emit(PaneEvent::Bell)
                        }
                        News::Notify { title, body } => {
                            self.unread = true;
                            cx.emit(PaneEvent::Notify { title, body })
                        }
                        News::Progress(p) => {
                            self.progress = (p != Progress::Done).then_some(p);
                            cx.emit(PaneEvent::Progress(p))
                        }
                        News::Copy {
                            text,
                            primary: true,
                        } => to_primary(cx, text),
                        News::Copy { text, .. } => {
                            crate::toast::copy(cx, ClipboardItem::new_string(text))
                        }
                    }
                }
            }
            Output::Nonce(n) => self.term.set_nonce(n),
            Output::Event { name, payload } if name == "program_status_changed" => {
                let record = &payload["record"];
                let decoded = record["msg"]
                    .as_str()
                    .and_then(|m| base64::engine::general_purpose::STANDARD.decode(m).ok());
                self.status = Status {
                    state: record["state"].as_str().unwrap_or_default().to_owned(),
                    message: decoded
                        .map(|m| String::from_utf8_lossy(&m).into_owned())
                        .unwrap_or_default(),
                };
            }
            Output::Event { name, .. } if name == "program_status_removed" => {
                self.status = Status::default()
            }
            Output::Event { name, payload } if name == "foreground" => {
                let words = payload.as_array().into_iter().flatten();
                let words = words
                    .filter_map(|w| w.as_str().map(str::to_owned))
                    .collect();
                // Synchronous with the stream, so the newest look: an answer still on its way is older.
                self.look_gen += 1;
                let stamp = self.look_gen;
                self.front(words, stamp, cx)
            }
            Output::Event { .. } => {}
            Output::Link(link) => {
                // The link's news is the pane's life, which the tab shows (`ui.json` `programs` rows `reconnecting`
                // and `gone`); a program that has ended stays ended whatever the link does after.
                self.life = match (link, std::mem::replace(&mut self.life, Life::Running)) {
                    (_, ended @ (Life::Exited(_) | Life::Closed(_))) => ended,
                    (LinkState::Connected, Life::Running | Life::Reconnecting(_)) => Life::Running,
                    (
                        LinkState::Reconnecting { attempt },
                        Life::Running | Life::Reconnecting(_),
                    ) => Life::Reconnecting(attempt),
                    (LinkState::Gone(why), Life::Running | Life::Reconnecting(_)) => {
                        self.rest_hands();
                        Life::Closed(why)
                    }
                }
            }
            // Typing Rex could not take (it was away too long, or a write went unanswered): never sent twice, so said.
            Output::InputLost { bytes } => {
                log::warn!("{bytes} bytes of typing did not reach the session");
                crate::toast::say(cx, "typingLost");
            }
            Output::Exited(code) => {
                self.life = Life::Exited(code);
                if let Seat::Open(pane) = &mut self.seat {
                    pane.pid = None;
                }
                self.rest_hands();
                cx.emit(PaneEvent::Ended)
            }
            Output::Closed(why) => {
                if matches!(self.life, Life::Running | Life::Reconnecting(_)) {
                    self.life = Life::Closed(why);
                    self.rest_hands();
                }
            }
        }
    }

    /// Takes the terminal back from any other client of its session, at this pane's size.
    pub fn claim(&self, cx: &mut App) {
        self.send(cx, Input::Claim);
    }

    /// Types `text` into the program, as if keyed (a palette command at the prompt, an agent's answer).
    pub fn put(&self, text: &str, cx: &mut App) {
        self.send(cx, Input::Bytes(text.as_bytes().to_vec()));
    }

    /// The screen's last `n` rows as text, for an agent's choices.
    pub fn last_lines(&self, n: usize) -> Vec<String> {
        let rows = self
            .frame
            .as_ref()
            .map(|f| f.rows.as_slice())
            .unwrap_or_default();
        rows[rows.len().saturating_sub(n)..]
            .iter()
            .map(|runs| runs.iter().map(|r| r.text.as_str()).collect())
            .collect()
    }

    /// Hands input to the session. A full queue loses it, and the person is told; a closed one is a session
    /// already gone, which the pane shows by itself.
    fn send(&self, cx: &mut App, input: Input) {
        let to = match &self.seat {
            Seat::Open(pane) => &pane.input,
            Seat::Opening {
                held: (hold, _), ..
            } => hold,
        };
        if matches!(input, Input::Bytes(_)) {
            self.sent.set(self.sent.get() + 1);
        }
        match to.try_send(input) {
            Ok(()) => {}
            Err(async_channel::TrySendError::Full(_)) => crate::toast::say(cx, "typingLost"),
            Err(async_channel::TrySendError::Closed(_)) => {
                log::warn!("the session is gone; input dropped")
            }
        }
    }

    pub fn paste(&mut self, cx: &mut Context<Self>) {
        let text = cx
            .read_clipboard(ClipboardKind::Standard)
            .and_then(|c| c.text());
        self.paste_text(text, false, false, cx);
    }

    /// Pastes through libghostty; text that could run commands waits for a yes when `paste.askUnsafe` is on.
    fn paste_text(
        &mut self,
        text: Option<String>,
        primary: bool,
        sure: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(text) = text else {
            return;
        };
        let sure = sure || !self.look.ui.paste.ask_unsafe;
        match self.term.paste(&text, primary, sure) {
            Ok(Pasted::Bytes(bytes)) => {
                let _ = self.term.scroll_to_bottom();
                self.send(cx, Input::Bytes(bytes))
            }
            Ok(Pasted::Unsafe) => self.popup = Popup::Ask { text, primary },
            Err(e) => log::warn!("paste: {e:?}"),
        }
        cx.notify();
    }

    /// Squeezes the scrollback a step at a time once output has rested `scroll.idle` ms.
    fn rest(&mut self, cx: &mut Context<Self>) {
        let idle = Duration::from_millis(self.look.ui.scroll.idle as u64);
        self._idle = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(idle).await;
            while let Ok(true) = this.update(cx, |p, _| p.term.compress()) {
                cx.background_executor()
                    .timer(Duration::from_millis(1))
                    .await;
            }
        }));
    }

    /// Moves the view: by prompts, rows, or to an end.
    pub fn view(&mut self, to: Scroll, cx: &mut Context<Self>) {
        if let Err(e) = self.term.scroll_to(to) {
            log::warn!("scroll: {e:?}");
        }
        cx.notify();
    }

    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        let _ = self.term.select_all();
        cx.notify();
    }

    /// Puts the last command's output on the clipboard (and leaves it selected).
    pub fn copy_output(&mut self, cx: &mut Context<Self>) {
        if let Ok(true) = self.term.select_last_output() {
            self.copy(cx);
        }
        cx.notify();
    }

    /// Clears the screen the way the shell does (Ctrl+L) and forgets the scrollback.
    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.term.clear_history();
        match self.remote() {
            Some(r) => r.wipe("clear"),
            None if self.term.alternate_screen() => {}
            None => self.send(cx, Input::Bytes(b"\x0c".to_vec())),
        }
        self.shown.clear();
        if let Some(a) = &mut self.aside {
            a.shown.anchor = None;
        }
        cx.notify();
    }

    /// A fresh terminal, as `reset` would leave it.
    pub fn reset(&mut self, cx: &mut Context<Self>) {
        self.term.reset();
        if let Some(r) = self.remote() {
            r.wipe("reset");
        }
        self.shown.clear();
        if let Some(a) = &mut self.aside {
            a.shown.anchor = None;
        }
        self.frame = None;
        // Fresh means fresh: no pre-reset agent state survives on the tab.
        (
            self.status,
            self.progress,
            self.ran,
            self.unread,
            self.preedit,
        ) = (Status::default(), None, None, false, None);
        self.close_find(cx);
    }

    /// The program is gone: nothing is held, open or owed any more.
    fn rest_hands(&mut self) {
        (self.mouse, self.popup) = (Mouse::Idle(None), Popup::None);
        (self._autoscroll, self._settle, self.look_later) = (None, None, None);
        (self.status, self.progress, self.ran, self.preedit) =
            (Status::default(), None, None, None);
    }

    /// Opens the find bar (or gives it the keys again).
    pub fn open_find(&mut self, cx: &mut Context<Self>) {
        if self.find.is_none() {
            let look = self.look.clone();
            let field = cx.new(|cx| Field::new("", "Find", look, cx));
            let events = cx.subscribe(&field, |p, field, ev, cx| match ev {
                FieldEvent::Change => {
                    let needle = field.read(cx).text().to_owned();
                    p.search(needle, cx)
                }
                FieldEvent::Submit => p.find_step(true, cx),
                FieldEvent::Cancel => p.close_find(cx),
            });
            self.find = Some(Find {
                _events: events,
                field,
                needle: String::new(),
                at: None,
                total: 0,
            });
        }
        self.hand_keys = self.find.as_ref().map(|f| f.field.read(cx).focus.clone());
        cx.notify();
    }

    fn search(&mut self, needle: String, cx: &mut Context<Self>) {
        let total = self.term.find(&needle).unwrap_or(0);
        if let Some(f) = &mut self.find {
            (f.needle, f.total, f.at) = (needle, total, None);
        }
        cx.notify();
    }

    /// Picks the next older (`older`) or newer match and scrolls to it.
    pub fn find_step(&mut self, older: bool, cx: &mut Context<Self>) {
        if let (Some(f), Ok(step)) = (&mut self.find, self.term.find_step(older)) {
            f.at = step.map(|(at, _)| at);
            f.total = step.map_or(0, |(_, total)| total);
        }
        cx.notify();
    }

    pub fn close_find(&mut self, cx: &mut Context<Self>) {
        self.term.find_clear();
        self.find = None;
        self.hand_keys = Some(self.focus.clone());
        cx.notify();
    }

    /// The link an action is about: the one under the pointer.
    fn link_here(&self) -> Option<String> {
        match &self.mouse {
            Mouse::Idle(Some(link)) => Some(link.to_url.clone()),
            Mouse::Idle(None) | Mouse::Pressed(_) | Mouse::Bar => None,
        }
    }

    /// One of `LINK_ACTIONS` by name, on `to` (the menu's link) or else on the link under the pointer.
    pub fn link_act(&mut self, action: &str, to: Option<String>, cx: &mut Context<Self>) {
        let (Some(to), Some((_, act))) = (
            to.or_else(|| self.link_here()),
            LINK_ACTIONS.iter().find(|(n, _)| *n == action),
        ) else {
            return;
        };
        act(self, to, cx)
    }

    fn go(&self, to: &str, cx: &mut Context<Self>) {
        if self.follow(cx) == Allow::Never {
            return;
        }
        let in_skink = crate::live::design(cx).shell.open_files_in_skink;
        match self.local_path(to) {
            Some(path) if in_skink && is_text(&path) => {
                let place = to.split_once(path_and_place(to).0).map_or("", |(_, p)| p);
                let at = format!("{}{place}", path.display());
                cx.emit(PaneEvent::Run(vec!["skink".into(), at]))
            }
            Some(path) => cx.open_with_system(&path),
            None => cx.open_url(to),
        }
    }

    /// A link that is a path on this machine, made whole: `~` is home, a relative one is from the working folder.
    fn local_path(&self, link: &str) -> Option<std::path::PathBuf> {
        let (path, ..) = path_and_place(link.strip_prefix("file://").unwrap_or(link));
        if link.contains("://") && !link.starts_with("file://") || self.via() == "rex" {
            return None;
        }
        Some(match path.starts_with("~/") {
            true => crate::restore::real(path),
            false => crate::restore::real(&self.whereabouts().1).join(path),
        })
    }

    /// The viewport cell under a window point.
    fn cell_under(&self, at: Point<Pixels>) -> (u16, u16) {
        let local = at - self.origin;
        let (w, h) = self.cell_size;
        let cell = |v: Pixels, c: Pixels| (f32::from(v) / f32::from(c).max(1.)).max(0.) as u16;
        (cell(local.x, w), cell(local.y, h))
    }

    /// The link under a window point, with its extent on its row.
    fn link_under(&self, at: Point<Pixels>) -> Option<Link> {
        let (col, row) = self.cell_under(at);
        let schemes = &self.look.ui.links.schemes;
        let to_url = self.term.link_at(col, row, schemes)?;
        let same = |c: u16| self.term.link_at(c, row, schemes).as_ref() == Some(&to_url);
        let from = (0..col)
            .rev()
            .take_while(|c| same(*c))
            .last()
            .unwrap_or(col);
        let to = (col + 1..self.grid.0)
            .take_while(|c| same(*c))
            .last()
            .unwrap_or(col);
        Some(Link {
            row,
            from,
            to,
            to_url,
        })
    }

    /// The pointer moved with no button down: a link under it underlines (with `links.open` held, or always).
    fn hover(&mut self, at: Point<Pixels>, m: &Modifiers, cx: &mut Context<Self>) {
        let shown = self.look.ui.links.hover == "always" || held(&self.look.ui.links.open, m);
        let now = Mouse::Idle(shown.then(|| self.link_under(at)).flatten());
        if matches!(self.mouse, Mouse::Idle(_)) && now != self.mouse {
            self.mouse = now;
            cx.notify();
        }
    }

    /// Types `line` at the prompt (and Enter after it when `enter`), unless a full-screen program has the screen.
    fn type_line(&mut self, line: String, enter: bool, cx: &mut Context<Self>) {
        if !self.term.alternate_screen() {
            // Our own words (quoted), so no question first.
            self.paste_text(Some(line), false, true, cx);
            if enter {
                self.send(cx, Input::Bytes(b"\r".to_vec()));
            }
        }
    }

    /// Files dropped on the grid: their paths, quoted, at the prompt, and a small menu to copy or move them into the
    /// pane's folder instead (`mouse.dropMenu`); with Alt, shown with `scee`.
    fn dropped(&mut self, paths: &ExternalPaths, window: &mut Window, cx: &mut Context<Self>) {
        let words: Vec<String> = (paths.paths().iter())
            .map(|p| p.display().to_string())
            .collect();
        let line = scute_config::scee::quote(&words);
        if window.modifiers().alt {
            return self.type_line(format!("scee {line}"), true, cx);
        }
        let line = format!("{line} ");
        let programs = &self.look.ui.programs;
        // Only a shell's own prompt takes the letters back one by one; what a program made of them is its own.
        let at_prompt = programs.of(&self.program()) == &programs.shell;
        let typed = match at_prompt && !self.term.alternate_screen() {
            true => line.chars().count(),
            false => 0,
        };
        self.type_line(line, false, cx);
        if !self.look.ui.mouse.drop_menu {
            return;
        }
        let sent = self.sent.get();
        let (at, paths) = (window.mouse_position(), paths.paths().to_vec());
        let (host, folder) = self.whereabouts();
        let folder = (cx.background_executor())
            .spawn(async move { crate::drop::here(&host, crate::restore::real(&folder)) });
        cx.spawn(async move |this, cx| {
            if let Some(into) = folder.await {
                let _ = this.update(cx, |p, cx| {
                    p.popup = Popup::Dropped {
                        at,
                        paths,
                        typed,
                        sent,
                        into,
                    };
                    cx.notify()
                });
            }
        })
        .detach();
    }

    /// Copies or moves the files just dropped into the pane's folder; their paths leave the prompt.
    fn put_dropped(&mut self, how: Put, cx: &mut Context<Self>) {
        let Popup::Dropped {
            paths,
            typed,
            sent,
            into,
            ..
        } = std::mem::replace(&mut self.popup, Popup::None)
        else {
            return;
        };
        if sent == self.sent.get() {
            self.send(cx, Input::Bytes(vec![0x7f; typed]));
        }
        let done =
            (cx.background_executor()).spawn(async move { crate::drop::put(how, &paths, &into) });
        cx.spawn(async move |_, cx| {
            let word = match (done.await, how) {
                (Ok(()), Put::Copy) => "putCopy",
                (Ok(()), Put::Move) => "putMove",
                (Err(e), _) => {
                    log::warn!("dropped files: {e}");
                    "notPut"
                }
            };
            cx.update(|cx| crate::toast::say(cx, word))
        })
        .detach();
        cx.notify()
    }

    /// The menu after a drop.
    fn drop_menu(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let Popup::Dropped { at, .. } = &self.popup else {
            return None;
        };
        let rows = (crate::drop::ROWS.iter())
            .map(|(label, glyph, how)| Row::Item {
                icon: (*glyph).into(),
                label: (*label).into(),
                keys: String::new(),
                on: false,
                lit: false,
                pick: *how,
            })
            .collect();
        let (pick, close) = (cx.entity().downgrade(), cx.entity().downgrade());
        Some(crate::menu::panel(
            "drop-menu",
            &self.look,
            rows,
            Place::At(*at),
            move |how, _, cx| {
                let _ = pick.update(cx, |p, cx| p.put_dropped(how, cx));
            },
            move |_, cx| {
                let _ = close.update(cx, |p, cx| {
                    p.popup = Popup::None;
                    cx.notify()
                });
            },
        ))
    }

    /// Something the person did to a shown thing (or a film's news): it changes, and may type at the prompt.
    pub fn inlay(&mut self, id: u64, what: crate::inlay::Do, cx: &mut Context<Self>) {
        let look = self.look.clone();
        let aside = self.aside.iter_mut().map(|a| &mut a.shown);
        let Some(s) = self.shown.iter_mut().chain(aside).find(|s| s.id == id) else {
            return;
        };
        match s.act(what, &look, self.cell_size, cx) {
            Effect::Type(line) => self.type_line(line, false, cx),
            Effect::Run(line) => self.type_line(line, true, cx),
            Effect::Reveal(row) => {
                let by = i64::from(row) - i64::from(self.term.viewport_top());
                if let Err(e) = self.term.scroll(by as isize) {
                    log::warn!("inlay: {e:?}");
                }
            }
            Effect::None => {}
        }
        if self.aside.as_ref().is_some_and(|a| a.shown.removed()) {
            self.aside = None;
        }
        cx.notify();
    }

    /// Shows a thing in the split beside this terminal: the one already there keeps its size, a new one takes the
    /// longer side.
    fn show_aside(&mut self, shown: Shown, cx: &mut Context<Self>) {
        match &mut self.aside {
            Some(aside) => aside.shown = shown,
            None => {
                let pane = cx.entity().downgrade();
                self.aside = Some(Aside {
                    shown,
                    axis: match self.area.width >= self.area.height {
                        true => Axis::Across,
                        false => Axis::Down,
                    },
                    share: self.look.ui.inlay.share,
                    view: cx.new(|_| Viewer { pane }),
                });
            }
        }
    }

    /// Its tab closed but may come back: nothing in it plays on meanwhile.
    pub fn hush(&mut self, cx: &mut Context<Self>) {
        let aside = self.aside.iter_mut().map(|a| &mut a.shown);
        for s in self.shown.iter_mut().chain(aside) {
            s.rest(cx)
        }
    }

    /// Opens the right-click menu at `at`, about `link` when it is on one.
    pub fn open_menu(&mut self, at: Point<Pixels>, link: Option<String>, cx: &mut Context<Self>) {
        self.popup = Popup::Menu { at, link };
        cx.notify()
    }

    /// `keys.releaseKeys` gives the keys a page took back to the grid.
    fn release_keys(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let (k, m) = (&ev.keystroke, &ev.keystroke.modifiers);
        let release = self.chords.iter().any(|(name, c)| {
            name == "releaseKeys"
                && (c.ctrl, c.shift, c.alt, c.super_) == (m.control, m.shift, m.alt, m.platform)
                && c.key == k.key
        });
        if release {
            window.focus(&self.focus, cx);
            cx.stop_propagation();
        }
    }

    /// Puts the selection on the clipboard.
    pub fn copy(&mut self, cx: &mut Context<Self>) {
        match self.term.selected_text() {
            Ok(Some(text)) => crate::toast::copy(cx, ClipboardItem::new_string(text)),
            Ok(None) => {}
            Err(e) => log::warn!("copy: {e:?}"),
        }
    }

    /// The grid's size, for the pointer.
    fn surface(&self) -> Surface {
        let (cell_w, line) = self.cell_size;
        Surface {
            cell_w: f32::from(cell_w),
            cell_h: f32::from(line),
            width: f32::from(cell_w) * f32::from(self.grid.0),
            height: f32::from(line) * f32::from(self.grid.1),
        }
    }

    /// The pointer over (or, while a button is held, anywhere after a press on) the grid. A right press opens our
    /// menu and a middle press pastes the primary selection, unless the program reports the mouse and Shift isn't
    /// held; everything else goes to the terminal, which selects or reports it.
    fn pointer(&mut self, what: Pointer, at: Point<Pixels>, m: &Modifiers, cx: &mut Context<Self>) {
        let mut mods = mods(m);
        let take_back = held(&self.look.ui.mouse.take_back, m);
        let ours = !self.term.mouse_tracking() || take_back;
        // The terminal's own rule takes Shift back; the setting may name another key, which then counts as Shift.
        mods.shift |= take_back;
        // Every (what happened, what the mouse was doing) pair, written out: a new state or event must be placed here.
        match (what, &self.mouse) {
            (Pointer::Down(Press::Left), Mouse::Idle(_)) if held(&self.look.ui.links.open, m) => {
                if let Some(link) = self.link_under(at) {
                    // Through the table like every press: the button is down whatever it did.
                    self.mouse = self.mouse.after(what).0;
                    return self.go(&link.to_url, cx);
                }
            }
            (Pointer::Down(Press::Right), Mouse::Idle(_)) if ours => {
                self.mouse = self.mouse.after(what).0;
                let link = self.link_under(at).map(|l| l.to_url);
                return self.open_menu(at, link, cx);
            }
            (Pointer::Down(Press::Middle), Mouse::Idle(_))
                if ours && self.look.ui.mouse.middle_paste =>
            {
                self.mouse = self.mouse.after(what).0;
                // Only X11 and Wayland have a primary selection; elsewhere a middle press has nothing to paste.
                #[cfg(any(target_os = "linux", target_os = "freebsd"))]
                let text = cx
                    .read_clipboard(ClipboardKind::Primary)
                    .and_then(|c| c.text());
                #[cfg(not(any(target_os = "linux", target_os = "freebsd")))]
                let text = None::<String>;
                return self.paste_text(text, true, false, cx);
            }
            (Pointer::Move, Mouse::Bar) => return self.drag_bar(at, cx),
            (Pointer::Down(_) | Pointer::Up(_) | Pointer::Move, _) => {}
        }
        let (next, heard) = self.mouse.after(what);
        self.mouse = next;
        if !heard {
            return;
        }
        let local = at - self.origin;
        match self.term.pointer(
            what,
            (f32::from(local.x), f32::from(local.y)),
            mods,
            self.surface(),
        ) {
            Ok(bytes) if !bytes.is_empty() => self.send(cx, Input::Bytes(bytes)),
            Ok(_) => {}
            Err(e) => log::warn!("pointer: {e:?}"),
        }
        // A drag past the top or bottom edge scrolls on its own, a row every `mouse.autoscroll` ms (libghostty
        // suggests 15), until it comes back or ends.
        let every = Duration::from_millis(self.look.ui.mouse.autoscroll.max(1.) as u64);
        if self.term.wants_autoscroll() && self._autoscroll.is_none() {
            self._autoscroll = Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(every).await;
                    let more = this.update(cx, |p, cx| {
                        let more = p.term.autoscroll(p.surface()).unwrap_or(false);
                        if !more {
                            p._autoscroll = None;
                        }
                        cx.notify();
                        more
                    });
                    if !matches!(more, Ok(true)) {
                        break;
                    }
                }
            }));
        }
        // A finished selection is the primary selection, as on every Linux terminal.
        if what == Pointer::Up(Press::Left)
            && let Ok(Some(text)) = self.term.selected_text()
        {
            if self.look.ui.mouse.copy_on_select {
                cx.write_clipboard(
                    ClipboardKind::Standard,
                    ClipboardItem::new_string(text.clone()),
                );
            }
            to_primary(cx, text);
        }
        cx.notify();
    }

    fn key(&mut self, k: &Keystroke, stroke: Stroke, altgr: bool, cx: &mut Context<Self>) {
        let m = &k.modifiers;
        let app_key = self.chords.iter().any(|(_, c)| {
            c.ctrl == m.control
                && c.shift == m.shift
                && c.alt == m.alt
                && c.super_ == m.platform
                && c.key == k.key
        });
        if app_key {
            return; // bubbles up to the window's shortcuts
        }
        // Escape closes our own popup; the program only sees it when no popup is up.
        if k.key == "escape" && !m.modified() && self.popup != Popup::None {
            self.popup = Popup::None;
            cx.stop_propagation();
            cx.notify();
            return;
        }
        // Typing on is the answer to a drop's menu: the paths stay.
        if matches!(self.popup, Popup::Dropped { .. }) && stroke == Stroke::Press {
            self.popup = Popup::None;
            cx.notify();
        }
        // Plain typing goes on to the input method, which hands back the text (dead keys, compose, IME).
        let typing = k
            .key_char
            .as_deref()
            .is_some_and(|t| !t.chars().any(char::is_control))
            && !(m.control || m.alt || m.platform)
            && self.term.plain_typing();
        if typing || self.preedit.is_some() {
            return;
        }
        let mut held_down = mods(m);
        if altgr {
            (held_down.ctrl, held_down.alt) = (false, false);
        }
        match self
            .term
            .encode_stroke(stroke, &k.key, held_down, k.key_char.as_deref())
        {
            Ok(bytes) if !bytes.is_empty() => {
                if stroke != Stroke::Release {
                    let _ = self.term.scroll_to_bottom();
                    let _ = self.term.clear_selection();
                }
                self.send(cx, Input::Bytes(bytes));
                cx.stop_propagation();
            }
            Ok(_) => {}
            Err(e) => log::warn!("key {}: {e:?}", k.key),
        }
    }

    fn wheel(&mut self, ev: &ScrollEvent, line: Pixels, window: &Window, cx: &mut Context<Self>) {
        let moved = f32::from(ev.delta.pixel_delta(line, window.viewport_size()).y)
            * self.look.ui.scroll.speed;
        if self.look.ui.scroll.smooth && self.term.wheel_is_ours() {
            self.glide(moved, cx);
            return;
        }
        self.scroll_rows += moved / f32::from(line);
        let rows = self.scroll_rows.trunc();
        if rows == 0.0 {
            return;
        }
        // Bounded work per event; the rest stays in the accumulator for the next one.
        let rows = rows.clamp(-256.0, 256.0);
        self.scroll_rows -= rows;
        let at = ev.position - self.origin;
        let at = (f32::from(at.x), f32::from(at.y));
        for _ in 0..rows.abs() as usize {
            match self.term.encode_wheel(rows > 0.0, at, self.surface()) {
                Ok(Some(b)) => self.send(cx, Input::Bytes(b)),
                Ok(None) => {
                    if let Err(e) = self.term.scroll(-(rows.signum() as isize)) {
                        log::warn!("scroll: {e:?}");
                    }
                }
                Err(e) => log::warn!("wheel: {e:?}"),
            }
        }
        cx.notify();
    }

    /// Moves our history by pixels (positive: back): whole rows go to the terminal's view, the rest is `lift`,
    /// how far the rows stand higher with the next one showing under them.
    fn glide(&mut self, moved: f32, cx: &mut Context<Self>) {
        let line = f32::from(self.cell_size.1).max(1.);
        self.lift -= moved;
        let rows = (self.lift / line).floor();
        self.lift -= rows * line;
        if let Err(e) = self.term.scroll(rows as isize) {
            log::warn!("scroll: {e:?}");
        }
        let (top, shown, total) = self.term.span();
        if top + shown >= total {
            self.lift = 0.;
        }
        cx.notify();
    }

    /// The scrollbar held at a window point: the thumb's middle goes there.
    fn drag_bar(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let (_, shown, total) = self.term.span();
        let h = f32::from(self.area.height);
        // The thumb's length as grid.rs draws it.
        let len = (h * shown as f32 / total.max(1) as f32).max(24.);
        let y = f32::from(at.y - self.origin.y) - len / 2.;
        let share = (y / (h - len).max(1.)).clamp(0., 1.);
        let row = (share * total.saturating_sub(shown) as f32).round() as usize;
        self.lift = 0.;
        self.view(Scroll::Row(row), cx);
    }

    /// The cell for the current type and zoom, from the font's own metrics, in whole device pixels.
    fn cell(&self, window: &mut Window) -> Metrics {
        let t = &self.look.ui.kind;
        let size = px(t.size * self.zoom);
        let text = window.text_system();
        let id = text.resolve_font(&self.look.mono(false, false));
        let face = Face {
            advance: text
                .advance(id, size, 'M')
                .map_or(f32::from(size) * 0.6, |a| f32::from(a.width)),
            ascent: f32::from(text.ascent(id, size)).abs(),
            descent: f32::from(text.descent(id, size)).abs(),
            x_height: f32::from(text.x_height(id, size)).abs(),
        };
        Metrics::new(face, t, self.zoom, window.scale_factor())
    }

    /// The pane was laid out at `bounds`: fit the grid to it and tell the session.
    fn fit(&mut self, bounds: Bounds<Pixels>, m: &Metrics, cx: &mut Context<Self>) {
        self.area = bounds.size;
        self.origin = bounds.origin;
        let (cols, rows) = m.fit(f32::from(bounds.size.width), f32::from(bounds.size.height));
        let (cell_w, line) = m.cell();
        self.cell_size = (px(cell_w), px(line));
        if (cols, rows) == self.grid {
            return;
        }
        // The first size is the program's from the start; later ones settle.
        let first = self.grid == (0, 0);
        self.grid = (cols, rows);
        let (w, h) = (cell_w.round() as u16, line.round() as u16);
        // While an edge is dragged the program follows at a beat of `scroll.settle` ms, always to the newest size.
        let beat = Duration::from_millis(self.look.ui.scroll.settle as u64);
        if first || beat.is_zero() {
            self.resize_now(cols, rows, w, h, cx);
            return;
        }
        if self._settle.is_some() {
            return;
        }
        self._settle = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(beat).await;
            let _ = this.update(cx, |p, cx| {
                p._settle = None;
                let ((cols, rows), (w, h)) = (p.grid, p.cell_size);
                p.resize_now(
                    cols,
                    rows,
                    f32::from(w).round() as u16,
                    f32::from(h).round() as u16,
                    cx,
                );
                cx.notify()
            });
        }));
    }

    /// Sizes the screen (a local one at once, a Rex one when Rex says so) and tells the session.
    fn resize_now(&mut self, cols: u16, rows: u16, w: u16, h: u16, cx: &mut App) {
        if self.answers() == Answers::Us
            && let Err(e) = self.term.resize(cols, rows, u32::from(w), u32::from(h))
        {
            log::warn!("resize: {e:?}");
        }
        self.send(
            cx,
            Input::Resize {
                cols,
                rows,
                cell_w: w,
                cell_h: h,
            },
        );
    }
}

fn status(f: &[(String, String)]) -> Status {
    let get = |k: &str| {
        f.iter()
            .find(|(key, _)| key == k)
            .map(|(_, v)| v.as_str())
            .unwrap_or_default()
    };
    let msg = base64::engine::general_purpose::STANDARD
        .decode(get("msg"))
        .unwrap_or_default();
    Status {
        state: get("state").to_owned(),
        message: String::from_utf8_lossy(&msg).into_owned(),
    }
}

/// How much of the top row (%) a colour must cover for the header to take it, and to keep it once worn.
const TAKES: u32 = 60;
const KEEPS: u32 = 40;

/// How many times `pane.headerSettleMs` the top row must have rested for its next change to count as a new look, not
/// as one more turn of a row that keeps changing.
const CALM: u32 = 8;

/// The colour of a top row `cols` wide that the header follows, given how many columns each covers and what it wears.
fn leading(
    cover: &[(scute_vt::Rgb, u16)],
    cols: u16,
    worn: Option<scute_vt::Rgb>,
) -> Option<scute_vt::Rgb> {
    let over = |share: u32| move |n: u16| u32::from(n) * 100 >= share * u32::from(cols);
    let (takes, keeps) = (over(TAKES), over(KEEPS));
    (cover.iter().find(|(_, n)| takes(*n)))
        .or_else(|| cover.iter().find(|(c, n)| Some(*c) == worn && keeps(*n)))
        .map(|(c, _)| *c)
}

/// The colour the header wears: `None` is the terminal's own ground. Only a program that holds the whole screen dresses
/// it; the shell's output scrolling by is text, whatever its colours. Every pair of state and event is a row of
/// `next`: a new behaviour is a new state or event there (and rows in the test's table).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Header {
    /// The terminal's own ground: the shell has the screen, or a program that hasn't painted its top row yet.
    Own,
    /// A program's top row, that way since `since`.
    Settled {
        worn: Option<scute_vt::Rgb>,
        since: Instant,
    },
    /// The top row turned `to` at `since`; `worn` stays until that has held for `hold`.
    Changing {
        worn: Option<scute_vt::Rgb>,
        to: Option<scute_vt::Rgb>,
        since: Instant,
        hold: Duration,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum HeaderEvent {
    /// A new frame of the main screen.
    Shell,
    /// A new frame of a full-screen program, with this top row.
    Program(Option<scute_vt::Rgb>),
    /// A draw with no new frame: time passed.
    Tick,
}

impl Header {
    /// What the header wears now.
    fn worn(self) -> Option<scute_vt::Rgb> {
        match self {
            Header::Own => None,
            Header::Settled { worn, .. } | Header::Changing { worn, .. } => worn,
        }
    }

    fn next(self, ev: HeaderEvent, now: Instant, settle: Duration) -> Header {
        use HeaderEvent::{Program, Shell, Tick};
        let turn = |worn, to, hold: Duration| match hold.is_zero() {
            true => Header::Settled {
                worn: to,
                since: now,
            },
            false => Header::Changing {
                worn,
                to,
                since: now,
                hold,
            },
        };
        match (self, ev) {
            // The program left (or never came): its colours go with it.
            (Header::Own | Header::Settled { .. } | Header::Changing { .. }, Shell) => Header::Own,
            (Header::Own, Program(None) | Tick) => Header::Own,
            (Header::Own, Program(to)) => turn(None, to, settle),
            (Header::Settled { .. }, Tick) => self,
            (Header::Settled { worn, .. }, Program(to)) if to == worn => self,
            // A row that keeps changing must hold for longer: the header rests while it blinks.
            (Header::Settled { worn, since }, Program(to)) => {
                let calm = settle * CALM;
                match now.duration_since(since) >= calm {
                    true => turn(worn, to, settle),
                    false => turn(worn, to, calm),
                }
            }
            // Back to what shows before it held: the blink that never was.
            (Header::Changing { worn, .. }, Program(to)) if to == worn => {
                Header::Settled { worn, since: now }
            }
            // Something else again: it starts holding from now.
            (Header::Changing { worn, to, hold, .. }, Program(top)) if top != to => {
                turn(worn, top, hold)
            }
            (
                Header::Changing {
                    to, since, hold, ..
                },
                Program(_) | Tick,
            ) => match now.duration_since(since) >= hold {
                true => Header::Settled { worn: to, since },
                false => self,
            },
        }
    }
}

impl Render for TermPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let metrics = self.cell(window);
        let line = px(metrics.cell().1);
        if let Some(keys) = self.hand_keys.take() {
            window.focus(&keys, cx);
        }
        let focused = self.focus.is_focused(window);
        let frame = self.frame.clone();
        let look = self.look.clone();
        let this = cx.entity().downgrade();
        let mouse = this.clone();
        // A program that asked (mode 1004) hears when this pane gains or loses the keys.
        if focused != self.had_focus {
            self.had_focus = focused;
            // Seen, once, as the keys arrive: marking it unread while it has them holds until they come back.
            self.unread &= !focused;
            match self.term.encode_focus(focused) {
                Ok(bytes) if !bytes.is_empty() => self.send(cx, Input::Bytes(bytes)),
                Ok(_) => {}
                Err(e) => log::warn!("focus: {e:?}"),
            }
        }
        let top = self.term.viewport_top();
        let rows_on_screen = u32::from(self.grid.1);
        // The cursor glides to its new cell (`prompt.glide` ms); it jumps under reduce motion.
        let glide_ms = Duration::from_millis(look.ui.prompt.glide as u64);
        // While output streams the caret jumps: gliding behind every character reads as lag.
        let streaming = self.streamed.elapsed() < glide_ms * 2;
        let glide = Timing::new(
            if streaming { Duration::ZERO } else { glide_ms },
            Curves::EASE_OUT,
        );
        let id = cx.entity_id();
        let caret_on = self.caret_on || !focused;
        let blink_on = self.caret_on;
        let cursor_at = frame
            .as_ref()
            .and_then(|f| f.cursor)
            .filter(|c| caret_on || !c.blinking)
            .map(|c| {
                (
                    window.animated(
                        ("cursor-x", id.as_u64()),
                        f32::from(c.col),
                        glide.clone(),
                        cx,
                    ),
                    window.animated(
                        ("cursor-y", id.as_u64()),
                        f32::from(c.row),
                        glide.clone(),
                        cx,
                    ),
                )
            });
        let span = self.term.span();
        // Pixels of scroll only while looking back, where the row under the screen exists to show.
        if frame.as_ref().is_none_or(|f| f.below == 0) {
            self.lift = 0.;
        }
        let lift = self.lift;
        // `scroll.bar` off: grid.rs draws no thumb.
        let thumb = if look.ui.scroll.bar { span } else { (0, 0, 0) };
        // The history thumb (grid.rs draws it) takes a press and a drag over a wider strip, only while looking back.
        let (offset, shown, total) = span;
        let scrollbar =
            (look.ui.scroll.bar && total > shown && offset + shown < total).then(|| {
                div()
                    .id("scrollbar")
                    .occlude()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .right_0()
                    .w(px(look.ui.scroll.grab))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|p, ev: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            if matches!(p.mouse, Mouse::Idle(_)) {
                                p.mouse = Mouse::Bar;
                                p.drag_bar(ev.position, cx)
                            }
                        }),
                    )
            });

        // What `scee` showed, wherever its rows are on screen now; none over a full-screen program. A playing film
        // scrolled off follows in the corner (the latest one); the rest off screen stop.
        let me = cx.entity().downgrade();
        let alt = self.term.alternate_screen();
        // Each follows its anchor; one whose rows are gone (trimmed, cleared) goes too.
        let term = &self.term;
        self.shown
            .retain_mut(|s| match s.anchor.as_ref().map(|a| term.row_of(a)) {
                Some(Some((row, col))) => {
                    (s.row, s.col) = (u32::try_from(row).unwrap_or(0), col);
                    true
                }
                Some(None) => false,
                None => true,
            });
        // The split's thing has a command in the history too; with its row gone there is none to rewrite (row 0).
        if let Some(s) = self.aside.as_mut().map(|a| &mut a.shown) {
            let at = s.anchor.as_ref().and_then(|a| term.row_of(a));
            (s.row, s.col) = at.map_or((0, 0), |(row, col)| (u32::try_from(row).unwrap_or(0), col));
        }
        // Found once the gone ones are out: a position from before would name another.
        let follow = (look.ui.inlay.follow_film && !alt)
            .then(|| {
                self.shown
                    .iter()
                    .rposition(|s| s.playing() && !s.visible(top, rows_on_screen))
            })
            .flatten();
        let mut pictures = Vec::new();
        let remote = self.remote().cloned();
        let remote = remote.as_ref();
        let ground = frame.as_ref().map(|f| vt(f.bg));
        let aside = self.aside.iter().map(|a| &a.shown);
        for s in self.shown.iter().chain(aside) {
            let runs = s
                .row
                .checked_sub(top + 1)
                .and_then(|r| frame.as_ref()?.rows.get(r as usize));
            if let (Some(runs), Some(ground), false) = (runs, ground, alt) {
                pictures.extend(crate::inlay::retold(
                    s,
                    runs,
                    top,
                    self.cell_size,
                    px(metrics.size),
                    ground,
                    &look,
                ));
            }
        }
        for (i, s) in self.shown.iter_mut().enumerate() {
            let stands = if Some(i) == follow {
                Some(Stands::Corner(self.area.width))
            } else {
                (s.visible(top, rows_on_screen) && !alt).then_some(Stands::Rows(top))
            };
            match stands {
                Some(stands) => pictures.push(crate::inlay::draw(
                    s,
                    stands,
                    self.cell_size,
                    &look,
                    &me,
                    remote,
                    window,
                    cx,
                )),
                None => s.rest(cx),
            }
        }

        pictures.extend(crate::kitty::draw(
            &mut self.term,
            &mut self.pictures,
            self.cell_size,
        ));
        // A playing Kitty animation wakes the pane for its next frame.
        if self._animate.is_none()
            && let Some(wait) = self
                .term
                .tick_pictures(self.born.elapsed().as_millis() as u64)
        {
            self._animate = Some(cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(wait.max(8)))
                    .await;
                let _ = this.update(cx, |p, cx| {
                    p._animate = None;
                    cx.notify()
                });
            }));
        }

        let (menu_at, menu_link, asks) = match &self.popup {
            Popup::None | Popup::Dropped { .. } => (None, None, false),
            Popup::Menu { at, link } => (Some(*at), link.clone(), false),
            Popup::Ask { .. } => (None, None, true),
        };
        let is_path = menu_link
            .as_deref()
            .is_some_and(|l| self.local_path(l).is_some());
        let link_rows = LINK_MENU
            .iter()
            .filter(|_| menu_link.is_some())
            .filter(|(.., path)| !path || is_path)
            .map(|(label, action, glyph, _)| (*label, *action, *glyph))
            .chain(menu_link.as_ref().map(|_| ("", "", "")));
        let menu = menu_at.map(|at| {
            let rows = link_rows
                .chain(MENU.iter().copied())
                .map(|(label, action, glyph)| match label {
                    "" => Row::Line,
                    _ => Row::Item {
                        icon: glyph.into(),
                        label: label.into(),
                        keys: caps(&self.chords, action).join(" "),
                        on: false,
                        lit: false,
                        pick: action,
                    },
                })
                .collect();
            let (pick, close) = (me.clone(), me.clone());
            crate::menu::panel(
                "pane-menu",
                &self.look,
                rows,
                Place::At(at),
                move |action, _, cx| {
                    let _ = pick.update(cx, |p, cx| {
                        // A link row acts on the link the menu opened on, which goes with the menu.
                        match std::mem::replace(&mut p.popup, Popup::None) {
                            Popup::Menu { link: Some(to), .. }
                                if LINK_ACTIONS.iter().any(|(n, _)| *n == action) =>
                            {
                                p.link_act(action, Some(to), cx)
                            }
                            Popup::Menu { .. }
                            | Popup::Dropped { .. }
                            | Popup::Ask { .. }
                            | Popup::None => cx.emit(PaneEvent::Action(action)),
                        }
                        cx.notify()
                    });
                },
                move |_, cx| {
                    let _ = close.update(cx, |p, cx| {
                        p.popup = Popup::None;
                        cx.notify()
                    });
                },
            )
        });
        // A paste that could run commands asks first, in place, in the menu's words.
        let ask = asks.then(|| {
            let rows = std::iter::once(Row::Head("This paste can run commands".into()))
                .chain(ASK.iter().map(|(label, yes)| Row::Item {
                    icon: "".into(),
                    label: (*label).into(),
                    keys: String::new(),
                    on: false,
                    lit: false,
                    pick: *yes,
                }))
                .collect();
            let (pick, close) = (me.clone(), me.clone());
            crate::menu::panel(
                "paste-ask",
                &self.look,
                rows,
                Place::At(self.origin + parallax::gpui::point(self.look.g(2.), self.look.g(2.))),
                move |yes, _, cx| {
                    let _ = pick.update(cx, |p, cx| {
                        match std::mem::replace(&mut p.popup, Popup::None) {
                            Popup::Ask { text, primary } if yes => {
                                p.paste_text(Some(text), primary, true, cx)
                            }
                            Popup::Ask { .. }
                            | Popup::Menu { .. }
                            | Popup::Dropped { .. }
                            | Popup::None => {}
                        }
                        cx.notify()
                    });
                },
                move |_, cx| {
                    let _ = close.update(cx, |p, cx| {
                        p.popup = Popup::None;
                        cx.notify()
                    });
                },
            )
        });
        // Find matches washed in the accent, and the hovered link underlined.
        let (cw, ch) = (f32::from(self.cell_size.0), f32::from(self.cell_size.1));
        let mark = |row: u16, from: u16, to: u16, top_frac: f32, h: f32| {
            div()
                .absolute()
                .left(px(f32::from(from) * cw))
                .top(px((f32::from(row) + top_frac) * ch))
                .w(px(f32::from(to.saturating_sub(from) + 1) * cw))
                .h(px(h))
        };
        let wash = crate::look::hsla(look.roles.accent).opacity(look.ui.find.highlight);
        let found = if self.find.is_some() {
            self.term.found()
        } else {
            Vec::new()
        };
        let link = match &self.mouse {
            Mouse::Idle(link) => link.as_ref(),
            Mouse::Pressed(_) | Mouse::Bar => None,
        };
        let marks =
            found
                .into_iter()
                .map(|(row, from, to)| mark(row, from, to, 0., ch).bg(wash))
                .chain(link.map(|l| {
                    mark(l.row, l.from, l.to, 1., 1.).bg(crate::look::hsla(look.roles.ink))
                }))
                .collect::<Vec<_>>();
        let bar = self.find.as_ref().map(|f| {
            let me = me.clone();
            crate::find::bar(f, &look, move |action, _, cx| {
                let _ = me.update(cx, |p, cx| match action {
                    "findNext" => p.find_step(true, cx),
                    "findPrev" => p.find_step(false, cx),
                    _ => p.close_find(cx),
                });
            })
        });
        let drop = self.drop_menu(cx);
        let (typing, keys) = (cx.entity().downgrade(), self.focus.clone());
        // What the input method is composing, underlined at the cursor in the grid's type.
        let composing = self
            .preedit
            .clone()
            .zip(frame.as_ref().and_then(|f| f.cursor))
            .map(|(text, c)| {
                div()
                    .absolute()
                    .left(px(f32::from(c.col) * cw))
                    .top(px(f32::from(c.row) * ch))
                    .h(px(ch))
                    .flex()
                    .items_center()
                    .bg(crate::look::hsla(look.roles.ground))
                    .text_color(crate::look::hsla(look.roles.ink))
                    .font_family(SharedString::from(look.ui.kind.mono.clone()))
                    .text_size(px(metrics.size))
                    .underline()
                    .child(text)
            });
        let pointer_shape = if link.is_some() {
            Some(CursorStyle::PointingHand)
        } else {
            self.term
                .pointer_shape()
                .and_then(|s| SHAPES.iter().find(|(k, _)| *k == s).map(|(_, c)| *c))
        };
        div()
            .id("pane")
            .track_focus(&self.focus)
            .key_context("Terminal")
            .size_full()
            .flex()
            .flex_col()
            // Keys typed in the find bar bubble through here: only the grid's own go to the program.
            .on_key_down(cx.listener(|p, ev: &KeyDownEvent, window, cx| {
                let stroke = if ev.is_held {
                    Stroke::Repeat
                } else {
                    Stroke::Press
                };
                if p.focus.is_focused(window) {
                    let m = &ev.keystroke.modifiers;
                    // AltGr comes as Ctrl+Alt with a character to type; a real chord has none, and stays one.
                    let altgr = ev.prefer_character_input && m.control && m.alt;
                    p.key(&ev.keystroke, stroke, altgr, cx)
                }
            }))
            .on_key_up(cx.listener(|p, ev: &KeyUpEvent, window, cx| {
                if p.focus.is_focused(window) {
                    p.key(&ev.keystroke, Stroke::Release, false, cx)
                }
            }))
            // A page in the grid keeps the keys until `keys.releaseKeys` gives them back to the grid.
            .capture_key_down(cx.listener(Self::release_keys))
            .on_drop(
                cx.listener(|p, paths: &ExternalPaths, window, cx| p.dropped(paths, window, cx)),
            )
            .on_scroll(
                cx.listener(move |p, ev: &ScrollEvent, window, cx| p.wheel(ev, line, window, cx)),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|p, _, window, cx| window.focus(&p.focus, cx)),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|p, _, window, cx| window.focus(&p.focus, cx)),
            )
            .children(menu)
            .children(drop)
            .children(ask)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .child(
                        canvas(
                            move |bounds, window, cx| {
                                let _ = this.update(cx, |p, cx| p.fit(bounds, &metrics, cx));
                                window.insert_hitbox(bounds, HitboxBehavior::Normal)
                            },
                            move |bounds, hitbox, window, cx| {
                                // The arrow over the grid (owner, 2026-12-18), unless a link or the program
                                // asks for another shape.
                                window.set_cursor_style(
                                    pointer_shape.unwrap_or(CursorStyle::Arrow),
                                    &hitbox,
                                );
                                if let Some(me) = typing.upgrade() {
                                    window.handle_input(
                                        &keys,
                                        ElementInputHandler::new(bounds, me),
                                        cx,
                                    );
                                }
                                // A press starts over the grid; its drag and release follow wherever they go.
                                let (down, up, moved) =
                                    (mouse.clone(), mouse.clone(), mouse.clone());
                                let over = hitbox.clone();
                                window.on_mouse_event(
                                    move |ev: &MouseDownEvent, phase, window, cx| {
                                        if phase.bubble() && over.is_hovered(window) {
                                            let what = Pointer::Down(press(ev.button));
                                            let _ = down.update(cx, |p, cx| {
                                                p.pointer(what, ev.position, &ev.modifiers, cx)
                                            });
                                        }
                                    },
                                );
                                window.on_mouse_event(move |ev: &MouseUpEvent, phase, _, cx| {
                                    if phase.bubble() {
                                        let what = Pointer::Up(press(ev.button));
                                        let _ = up.update(cx, |p, cx| {
                                            p.pointer(what, ev.position, &ev.modifiers, cx)
                                        });
                                    }
                                });
                                window.on_mouse_event(
                                    move |ev: &MouseMoveEvent, phase, window, cx| {
                                        if phase.bubble() {
                                            let _ = moved.update(cx, |p, cx| {
                                                let over = hitbox.is_hovered(window);
                                                // A release that never reached us (the window lost the pointer
                                                // mid-drag): the first move with no button down is that release.
                                                let lost = match (&p.mouse, ev.pressed_button) {
                                                    (Mouse::Pressed(q), None) => Some(*q),
                                                    (Mouse::Bar, None) => Some(Press::Left),
                                                    (
                                                        Mouse::Idle(_)
                                                        | Mouse::Pressed(_)
                                                        | Mouse::Bar,
                                                        _,
                                                    ) => None,
                                                };
                                                if let Some(q) = lost {
                                                    p.pointer(
                                                        Pointer::Up(q),
                                                        ev.position,
                                                        &ev.modifiers,
                                                        cx,
                                                    );
                                                }
                                                match (&p.mouse, over) {
                                                    (Mouse::Idle(_), true) => {
                                                        p.hover(ev.position, &ev.modifiers, cx)
                                                    }
                                                    (Mouse::Idle(Some(_)), false) => {
                                                        p.mouse = Mouse::Idle(None);
                                                        cx.notify()
                                                    }
                                                    (Mouse::Idle(None), false)
                                                    | (Mouse::Pressed(_) | Mouse::Bar, _) => {}
                                                }
                                                if !matches!(p.mouse, Mouse::Idle(_))
                                                    || (p.term.mouse_tracking() && over)
                                                {
                                                    p.pointer(
                                                        Pointer::Move,
                                                        ev.position,
                                                        &ev.modifiers,
                                                        cx,
                                                    );
                                                }
                                            });
                                        }
                                    },
                                );
                                if let Some(frame) = frame {
                                    paint(
                                        &frame,
                                        &look,
                                        bounds,
                                        &metrics,
                                        focused,
                                        cursor_at,
                                        blink_on,
                                        thumb,
                                        px(lift),
                                        window,
                                        cx,
                                    );
                                }
                            },
                        )
                        .absolute()
                        .inset_0(),
                    )
                    .child(
                        div()
                            .absolute()
                            .left_0()
                            .right_0()
                            .top(px(-lift))
                            .bottom(px(lift))
                            .children(pictures)
                            .children(marks)
                            .children(composing),
                    )
                    .children(scrollbar)
                    .children(bar)
                    .children(crate::card::row(
                        &self.place,
                        self.term.alternate_screen(),
                        {
                            let me = cx.entity().downgrade();
                            Box::new(move |cx| {
                                let _ = me.update(cx, |_, cx| {
                                    cx.emit(PaneEvent::Action("recommendations"))
                                });
                            })
                        },
                        &self.look,
                        cx,
                    )),
            )
    }
}

/// The input method's view of the pane: no text of its own, only what it is composing, at the cursor.
impl EntityInputHandler for TermPane {
    fn text_for_range(
        &mut self,
        range: std::ops::Range<usize>,
        actual: &mut Option<std::ops::Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let units: Vec<u16> = self
            .preedit
            .as_deref()
            .unwrap_or("")
            .encode_utf16()
            .collect();
        let end = range.end.min(units.len());
        let r = range.start.min(end)..end;
        actual.replace(r.clone());
        Some(String::from_utf16_lossy(units.get(r)?))
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let end = self.preedit.as_deref().unwrap_or("").encode_utf16().count();
        Some(UTF16Selection {
            range: end..end,
            reversed: false,
        })
    }

    fn set_selected_text_range(
        &mut self,
        _: std::ops::Range<usize>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) {
    }

    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.preedit.as_deref().unwrap_or("").encode_utf16().count())
    }

    fn marked_text_range(
        &self,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<std::ops::Range<usize>> {
        self.preedit.as_ref().map(|t| 0..t.encode_utf16().count())
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.preedit = None;
        cx.notify()
    }

    /// Text the input method committed: typed, as the program hears typing.
    fn replace_text_in_range(
        &mut self,
        _: Option<std::ops::Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.preedit = None;
        if !text.is_empty() {
            let _ = self.term.scroll_to_bottom();
            let _ = self.term.clear_selection();
            self.send(cx, Input::Bytes(text.as_bytes().to_vec()));
        }
        cx.notify()
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<std::ops::Range<usize>>,
        text: &str,
        _: Option<std::ops::Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.preedit = (!text.is_empty()).then(|| text.to_owned());
        cx.notify()
    }

    /// Where the composing text sits: the cursor's cell, so the input method's window opens beside it.
    fn bounds_for_range(
        &mut self,
        _: std::ops::Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let c = self.frame.as_ref()?.cursor?;
        let (w, h) = self.cell_size;
        Some(Bounds::new(
            bounds.origin + parallax::gpui::point(w * f32::from(c.col), h * f32::from(c.row)),
            parallax::gpui::size(w, h),
        ))
    }

    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}

/// Makes `text` the primary selection, which only X11 and Wayland have: elsewhere there is none to write.
#[cfg(any(target_os = "linux", target_os = "freebsd"))]
fn to_primary(cx: &mut parallax::gpui::App, text: String) {
    cx.write_clipboard(ClipboardKind::Primary, ClipboardItem::new_string(text))
}
#[cfg(not(any(target_os = "linux", target_os = "freebsd")))]
fn to_primary(_: &mut parallax::gpui::App, _: String) {}

/// What each link action does with its link. Open: as trust's `follow_links` allows. Copy: whole, or the path without
/// its `:line:col`. Show here: types `scee <path>` at the prompt, for the person to run.
type LinkAct = fn(&mut TermPane, String, &mut Context<TermPane>);
const LINK_ACTIONS: &[(&str, LinkAct)] = &[
    ("openLink", |p, to, cx| p.go(&to, cx)),
    ("copyLink", |_, to, cx| {
        crate::toast::copy(cx, ClipboardItem::new_string(to))
    }),
    ("copyPath", |_, to, cx| {
        crate::toast::copy(
            cx,
            ClipboardItem::new_string(path_and_place(&to).0.to_owned()),
        )
    }),
    ("showHere", |p, to, cx| {
        let line = format!("scee {}", path_and_place(&to).0);
        p.paste_text(Some(line), false, true, cx)
    }),
];

/// The menu's rows over a link: (label, action, icon, only for a path). Above `MENU`.
const LINK_MENU: &[(&str, &str, &str, bool)] = &[
    ("Open link", "openLink", "globe", false),
    ("Copy link", "copyLink", "copy", false),
    ("Copy path", "copyPath", "copy", true),
    ("Show here", "showHere", "eye", true),
];

/// `keyboard.optionAsAlt` by name.
const OPTION_AS_ALT: &[(&str, scute_vt::OptionAsAlt)] = &[
    ("none", scute_vt::OptionAsAlt::False),
    ("both", scute_vt::OptionAsAlt::True),
    ("left", scute_vt::OptionAsAlt::Left),
    ("right", scute_vt::OptionAsAlt::Right),
];

/// The question a paste that could run commands asks: (label, what it does).
const ASK: &[(&str, bool)] = &[("Paste anyway", true), ("Don't paste", false)];

/// Whether the modifier a setting names (`shift`, `ctrl`, `alt`, `super`, `mod`, joined by `+`) is held.
fn held(spec: &str, m: &Modifiers) -> bool {
    scute_config::Chord::parse(&format!("{spec}+x"), Platform::current()).is_some_and(|c| {
        (!c.ctrl || m.control)
            && (!c.shift || m.shift)
            && (!c.alt || m.alt)
            && (!c.super_ || m.platform)
    })
}

/// The pointer shape a program asked for (OSC 22), as GPUI's.
const SHAPES: &[(scute_vt::Shape, CursorStyle)] = &[
    (scute_vt::Shape::Pointer, CursorStyle::PointingHand),
    // libghostty starts every terminal on `Text`, so this row is what the pointer is over a plain shell: the arrow
    // (owner, 2026-12-18), never the I-beam.
    (scute_vt::Shape::Text, CursorStyle::Arrow),
    (scute_vt::Shape::Crosshair, CursorStyle::Crosshair),
    (scute_vt::Shape::Grab, CursorStyle::OpenHand),
    (scute_vt::Shape::Grabbing, CursorStyle::ClosedHand),
    (scute_vt::Shape::Move, CursorStyle::ClosedHand),
    (
        scute_vt::Shape::NotAllowed,
        CursorStyle::OperationNotAllowed,
    ),
    (scute_vt::Shape::NoDrop, CursorStyle::OperationNotAllowed),
    (scute_vt::Shape::ContextMenu, CursorStyle::ContextualMenu),
    (scute_vt::Shape::Copy, CursorStyle::DragCopy),
    (scute_vt::Shape::Alias, CursorStyle::DragLink),
    (scute_vt::Shape::ColResize, CursorStyle::ResizeColumn),
    (scute_vt::Shape::EwResize, CursorStyle::ResizeLeftRight),
    (scute_vt::Shape::EResize, CursorStyle::ResizeRight),
    (scute_vt::Shape::WResize, CursorStyle::ResizeLeft),
    (scute_vt::Shape::RowResize, CursorStyle::ResizeRow),
    (scute_vt::Shape::NsResize, CursorStyle::ResizeUpDown),
    (scute_vt::Shape::NResize, CursorStyle::ResizeUp),
    (scute_vt::Shape::SResize, CursorStyle::ResizeDown),
    (
        scute_vt::Shape::NwseResize,
        CursorStyle::ResizeUpLeftDownRight,
    ),
    (
        scute_vt::Shape::NeswResize,
        CursorStyle::ResizeUpRightDownLeft,
    ),
];

/// GPUI's modifiers as the terminal's.
fn mods(m: &Modifiers) -> scute_vt::keys::Mods {
    scute_vt::keys::Mods {
        shift: m.shift,
        ctrl: m.control,
        alt: m.alt,
        super_: m.platform,
    }
}

/// GPUI's buttons as the terminal's (the back and forward buttons count as middle).
fn press(b: MouseButton) -> Press {
    match b {
        MouseButton::Left => Press::Left,
        MouseButton::Right => Press::Right,
        _ => Press::Middle,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The header takes a colour that leads clearly and keeps it until it clearly doesn't: a near tie never flips it.
    #[test]
    fn the_header_follows_the_colour_that_leads() {
        let (red, blue) = (scute_vt::Rgb(160, 40, 40), scute_vt::Rgb(30, 60, 150));
        // (red's columns, blue's columns of 100, worn, what leads).
        let rows = [
            (0, 0, None, None),
            (0, 0, Some(red), None),
            (100, 0, None, Some(red)),
            (60, 40, None, Some(red)),
            (59, 41, None, None),
            (52, 48, Some(red), Some(red)),
            (48, 52, Some(red), Some(red)),
            (48, 52, Some(blue), Some(blue)),
            (40, 59, Some(red), Some(red)),
            (39, 59, Some(red), None),
            (40, 60, Some(red), Some(blue)),
        ];
        for (r, b, worn, want) in rows {
            assert_eq!(
                leading(&[(red, r), (blue, b)], 100, worn),
                want,
                "{r} {b} {worn:?}"
            );
        }
    }

    /// The header follows a full-screen program's top row once a colour holds, and rests while the row keeps changing.
    #[test]
    fn every_header_state_meets_every_event() {
        use HeaderEvent::{Program, Shell, Tick};
        let settle = Duration::from_millis(150);
        let calm = settle * CALM;
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let colour = |r| Some(scute_vt::Rgb(r, 40, 40));
        let (green, grey, blue) = (colour(1), colour(2), colour(3));
        let settled = |worn, ms| Header::Settled {
            worn,
            since: at(ms),
        };
        let changing = |worn, to, ms, hold| Header::Changing {
            worn,
            to,
            since: at(ms),
            hold,
        };
        let own = Header::Own;
        // (what, from, event, at ms, to).
        let rows = [
            ("a shell stays bare", own, Shell, 50, own),
            ("time passes over a shell", own, Tick, 50, own),
            (
                "a program that painted nothing yet",
                own,
                Program(None),
                50,
                own,
            ),
            (
                "a program paints",
                own,
                Program(green),
                50,
                changing(None, green, 50, settle),
            ),
            ("the program left", settled(green, 0), Shell, 50, own),
            (
                "time passes",
                settled(green, 0),
                Tick,
                5000,
                settled(green, 0),
            ),
            (
                "the same again",
                settled(green, 0),
                Program(green),
                50,
                settled(green, 0),
            ),
            (
                "a new look after rest",
                settled(green, 0),
                Program(grey),
                1200,
                changing(green, grey, 1200, settle),
            ),
            (
                "another change too soon",
                settled(green, 0),
                Program(grey),
                1199,
                changing(green, grey, 1199, calm),
            ),
            (
                "its row cleared too soon",
                settled(green, 0),
                Program(None),
                400,
                changing(green, None, 400, calm),
            ),
            (
                "the program left mid-change",
                changing(green, grey, 0, settle),
                Shell,
                50,
                own,
            ),
            (
                "back before it held",
                changing(green, grey, 0, settle),
                Program(green),
                50,
                settled(green, 50),
            ),
            (
                "a third colour",
                changing(green, grey, 0, settle),
                Program(blue),
                50,
                changing(green, blue, 50, settle),
            ),
            (
                "a third colour, restless",
                changing(green, grey, 0, calm),
                Program(blue),
                50,
                changing(green, blue, 50, calm),
            ),
            (
                "holding",
                changing(green, grey, 0, settle),
                Program(grey),
                149,
                changing(green, grey, 0, settle),
            ),
            (
                "held",
                changing(green, grey, 0, settle),
                Program(grey),
                150,
                settled(grey, 0),
            ),
            (
                "holding, no new frame",
                changing(green, grey, 0, settle),
                Tick,
                149,
                changing(green, grey, 0, settle),
            ),
            (
                "held, no new frame",
                changing(green, grey, 0, settle),
                Tick,
                150,
                settled(grey, 0),
            ),
            (
                "restless, not held yet",
                changing(green, grey, 0, calm),
                Tick,
                150,
                changing(green, grey, 0, calm),
            ),
        ];
        for (what, from, ev, ms, want) in rows {
            assert_eq!(from.next(ev, at(ms), settle), want, "{what}");
        }
        // `headerSettleMs` 0: every change shows at once.
        for from in [own, settled(green, 0)] {
            assert_eq!(
                from.next(Program(grey), at(50), Duration::ZERO),
                settled(grey, 50)
            );
        }
    }

    #[test]
    fn every_mouse_state_meets_every_event() {
        use Pointer::{Down, Move, Up};
        use Press::{Left, Middle, Right};
        let link = || {
            Some(Link {
                row: 1,
                from: 2,
                to: 5,
                to_url: "https://example.org".into(),
            })
        };
        let idle = || Mouse::Idle(None);
        // (name, state, event, state after, the terminal hears it)
        let rows = [
            (
                "press from rest",
                idle(),
                Down(Left),
                Mouse::Pressed(Left),
                true,
            ),
            (
                "press over a link drops its underline",
                Mouse::Idle(link()),
                Down(Right),
                Mouse::Pressed(Right),
                true,
            ),
            (
                "release at rest is nobody's",
                idle(),
                Up(Left),
                idle(),
                false,
            ),
            (
                "release at rest keeps the link",
                Mouse::Idle(link()),
                Up(Middle),
                Mouse::Idle(link()),
                false,
            ),
            ("move at rest is heard", idle(), Move, idle(), true),
            (
                "move at rest keeps the link",
                Mouse::Idle(link()),
                Move,
                Mouse::Idle(link()),
                true,
            ),
            (
                "second button while one is held",
                Mouse::Pressed(Left),
                Down(Middle),
                Mouse::Pressed(Left),
                false,
            ),
            (
                "same button again while held",
                Mouse::Pressed(Left),
                Down(Left),
                Mouse::Pressed(Left),
                false,
            ),
            (
                "its own release lets go",
                Mouse::Pressed(Left),
                Up(Left),
                idle(),
                true,
            ),
            (
                "right's own release lets go",
                Mouse::Pressed(Right),
                Up(Right),
                idle(),
                true,
            ),
            (
                "another button's release holds on",
                Mouse::Pressed(Left),
                Up(Middle),
                Mouse::Pressed(Left),
                false,
            ),
            (
                "another button's release holds on (right)",
                Mouse::Pressed(Middle),
                Up(Right),
                Mouse::Pressed(Middle),
                false,
            ),
            (
                "drag is heard",
                Mouse::Pressed(Left),
                Move,
                Mouse::Pressed(Left),
                true,
            ),
            (
                "press while the bar is held",
                Mouse::Bar,
                Down(Left),
                Mouse::Bar,
                false,
            ),
            (
                "other press while the bar is held",
                Mouse::Bar,
                Down(Right),
                Mouse::Bar,
                false,
            ),
            (
                "left release lets the bar go",
                Mouse::Bar,
                Up(Left),
                idle(),
                false,
            ),
            (
                "middle release keeps the bar",
                Mouse::Bar,
                Up(Middle),
                Mouse::Bar,
                false,
            ),
            (
                "right release keeps the bar",
                Mouse::Bar,
                Up(Right),
                Mouse::Bar,
                false,
            ),
            (
                "bar drag is ours, not the terminal's",
                Mouse::Bar,
                Move,
                Mouse::Bar,
                false,
            ),
        ];
        for (name, from, what, to, heard) in rows {
            assert_eq!(from.after(what), (to, heard), "{name}");
        }
    }
}
