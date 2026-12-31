//! One terminal pane: a session's bytes in, the grid out. libghostty parses; we draw each row's runs at their
//! columns with GPUI's text system, and put shown things (pictures) over the rows `scee` reserved for them.

mod acts;
mod arrival;
mod aside;
mod drops;
mod hands;
mod header;
mod ime;
mod links;
mod output;
mod view;
use hands::{Mouse, held, press};
use header::Header;
use links::{LINK_ACTIONS, Link};

use crate::drop::Put;
use crate::field::{Field, FieldEvent};
use crate::find::Find;
use crate::grid::paint;
use crate::inlay::{Asked, Effect, Shown, Source, Stands, source};
use crate::look::{Look, caps, pressed, to_vt};
use crate::menu::{Place, Row};
use crate::metrics::{Face, Metrics};
use crate::restore::Saved;
use arrival::{Arrival, Told};
pub(crate) use aside::{Aside, Keys, Reach, bind};
use base64::Engine as _;
use parallax::gpui::{
    AppContext as _, Bounds, ClipboardItem, ClipboardKind, Context, CursorStyle,
    ElementInputHandler, EntityInputHandler, EventEmitter, ExternalPaths, FocusHandle,
    HitboxBehavior, IntoElement, KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement, Pixels, Point, Render,
    ScrollEvent, Size, Styled, Task, UTF16Selection, Window, canvas, div, px,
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
    Anchor, Frame, Leave, News, Pasted, Pointer, Press, Progress, Replies, Scroll, Surface, Term,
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
    /// Given the size it starts at, in columns and rows.
    pub open: Box<dyn FnOnce(u16, u16) -> Result<Pane, Error> + Send>,
    pub place: String,
    pub saved: Saved,
}

impl Opening {
    /// On the first of `backends` that opens.
    pub fn first(backends: Vec<Backend>, place: &str, saved: Saved) -> Self {
        Self {
            open: Box::new(move |cols, rows| open_first(&backends, cols, rows)),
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
        /// Told the size the pane is first laid out at, which its program then starts at.
        laid: async_channel::Sender<(u16, u16)>,
        saved: Saved,
    },
    Open(Pane),
}

/// How long the window's thread feeds one pane before it draws and hears keys again, and the pause between two such
/// turns. The pause is a timer because GPUI runs every task that is ready before it looks at the window's events: a
/// pane that never waited would lock them out for as long as its program floods it.
const TURN: Duration = Duration::from_millis(4);

const PAUSE: Duration = Duration::from_millis(1);

/// The size of a pane that isn't laid out, and how long its program waits to hear a real one: a shell started wider than
/// its pane leaves zsh's `%` on the first line. A tab behind another is laid out
/// when it is gone to, so its program goes without.
const UNSEEN: (u16, u16) = (80, 24);
const LAID_WITHIN: Duration = Duration::from_secs(1);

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
    /// Whether that is the program the pane began with (its shell, as a rule), not one started from it.
    first: bool,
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
    /// Whether the pane has the keys, as the last focus event said.
    had_focus: bool,
    _pump: Task<()>,
    _blink: Task<()>,
}

impl EventEmitter<PaneEvent> for TermPane {}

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

impl TermPane {
    pub fn new(
        opening: Opening,
        look: Look,
        chords: Rc<Vec<(String, Chord)>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let replies = Replies::Drop;
        let mut term = Term::new(UNSEEN.0, UNSEEN.1, look.ui.scroll.scrollback, replies)
            .unwrap_or_else(|e| {
                // A setting the terminal core rejects costs one pane its fancy size, not the app.
                log::error!("terminal ({e:?}); retrying with the default scrollback");
                Term::new(UNSEEN.0, UNSEEN.1, 10_000, replies).unwrap_or_else(|e| {
                    log::error!("terminal: {e:?}");
                    std::process::exit(1)
                })
            });
        Self::colour(&mut term, &look, None);
        let Opening { open, place, saved } = opening;
        let arrival = Arc::new(Mutex::new(Arrival::Coming));
        let (wake, woken) = async_channel::bounded(1);
        let (laid, size) = async_channel::bounded(1);
        // Whichever size comes first is the one.
        let (late, wait) = (laid.clone(), cx.background_executor().timer(LAID_WITHIN));
        cx.background_executor()
            .spawn(async move {
                wait.await;
                let _ = late.try_send(UNSEEN);
            })
            .detach();
        cx.background_executor()
            .spawn({
                let arrival = arrival.clone();
                async move {
                    let (cols, rows) = size.recv().await.unwrap_or(UNSEEN);
                    let pane = open(cols, rows).inspect_err(|e| log::error!("no session: {e}"));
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
            laid,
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
        let focus = cx.focus_handle();
        cx.on_focus(&focus, window, |p, _, cx| p.keys_came_or_went(true, cx))
            .detach();
        cx.on_blur(&focus, window, |p, _, cx| p.keys_came_or_went(false, cx))
            .detach();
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
            focus,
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
            first: true,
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
        let bytes = match s.scrollback_bytes {
            0 => scute_vt::NO_BYTE_LIMIT,
            most => most,
        };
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
                Saved::Pane(_) | Saved::Across(_) | Saved::Down(_) | Saved::Whole(..) => None,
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

    /// What its session is called, or `local`.
    pub fn place(&self) -> &str {
        &self.place
    }

    /// What the tab is called and what is under its name. A shell's own `user@host:path` title becomes the folder,
    /// with the host under it; a program's title stays, with the path under it.
    pub fn names(&self) -> (String, String) {
        let (host, path) = self.whereabouts();
        let title = self.term.title();
        let title = program_of(&title).map_or(title.clone(), str::to_owned);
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

    /// Whether closing the pane would end something: a program runs in it, not only a shell at its prompt.
    pub fn busy(&self) -> bool {
        self.look.ui.programs.busy(&self.command, self.first)
    }

    /// The program in front, by its command (`ui.json` `programs`): what the session says when we know it, else what
    /// the title names when we know that (Rex never shows arguments, so `sh /usr/bin/command claude` is only `sh` to
    /// it, while the title says Claude Code), else what the session says.
    pub fn program(&self) -> String {
        let programs = &self.look.ui.programs;
        if programs.knows(&self.command) {
            return self.command.clone();
        }
        // What runs says what the tab wears. A title only stands in where a script hides its program or nothing is
        // known of it, and only when it is a program's whole name: words in it are about the work (`Fix the go build`).
        (programs.named(&self.term.title())).map_or_else(|| self.command.clone(), str::to_owned)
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
            let mut lines = scute_session::command_lines(&process);
            let first = scute_session::first(&process);
            let known = this.update(cx, |p, _| {
                let programs = &p.look.ui.programs;
                programs.knows(&programs.shown(&lines))
            });
            // A script hides the program it runs from Rex; the program may have said its own name since.
            if let Ok(false) = known {
                let said = remote.program_status().await.unwrap_or_default();
                let pid = process["foreground"]["pid"].as_i64();
                let mine = (said.into_iter())
                    .filter(|s| pid.is_some() && s.owner.as_ref().map(|o| o.pid) == pid);
                let app = mine.filter_map(|s| s.effective_app).next();
                let _ = this.update(cx, |p, _| {
                    let named = app.and_then(|a| p.look.ui.programs.named(&a).map(str::to_owned));
                    lines.extend(named.map(|n| vec![n]));
                });
            }
            let _ = this.update(cx, |p, cx| p.front(&lines, first, stamp, cx));
        })
        .detach();
    }

    /// The program in front is the one these command lines show, and `first` whether the pane began with it — unless
    /// this look was already superseded.
    fn front(&mut self, lines: &[Vec<String>], first: bool, stamp: u64, cx: &mut Context<Self>) {
        if stamp != self.look_gen {
            return;
        }
        self.first = first;
        let command = self.look.ui.programs.shown(lines);
        if command != self.command {
            self.command = command;
            cx.notify();
        }
    }
}

/// Makes `text` the primary selection, which only X11 and Wayland have: elsewhere there is none to write.
#[cfg(any(target_os = "linux", target_os = "freebsd"))]
fn to_primary(cx: &mut parallax::gpui::App, text: String) {
    cx.write_clipboard(ClipboardKind::Primary, ClipboardItem::new_string(text))
}

#[cfg(not(any(target_os = "linux", target_os = "freebsd")))]
fn to_primary(_: &mut parallax::gpui::App, _: String) {}

/// `keyboard.optionAsAlt` by name.
const OPTION_AS_ALT: &[(&str, scute_vt::OptionAsAlt)] = &[
    ("none", scute_vt::OptionAsAlt::False),
    ("both", scute_vt::OptionAsAlt::True),
    ("left", scute_vt::OptionAsAlt::Left),
    ("right", scute_vt::OptionAsAlt::Right),
];

/// The program a title is only the file of: Windows calls a console by it (`Administrator: C:\…\powershell.exe`) until
/// what runs says more.
fn program_of(title: &str) -> Option<&str> {
    let (_, file) = title.rsplit_once('\\')?;
    let (name, kind) = file.rsplit_once('.')?;
    kind.eq_ignore_ascii_case("exe").then_some(name)
}

#[cfg(test)]
mod tests {
    use super::program_of;

    #[test]
    fn a_title_that_is_only_a_program() {
        for (title, want) in [
            (
                r"C:\WINDOWS\System32\WindowsPowerShell\v1.0\powershell.exe",
                Some("powershell"),
            ),
            (r"Administrator: C:\WINDOWS\system32\cmd.EXE", Some("cmd")),
            (r"C:\WINDOWS\system32\cmd.exe - ping example.com", None),
            (r"C:\Users\dev", None),
            ("notes.exe", None),
            ("vim", None),
        ] {
            assert_eq!(program_of(title), want, "{title}");
        }
    }
}
