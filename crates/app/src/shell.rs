//! The window: our frame, the tabs (along the top or down the side, `ui.json` `tabs.side`) and the sheets the active
//! tab's panes sit on. Every app key is an action named in `ui.json`; `ACTIONS` maps each name to what it does.

mod actions;
mod closed;
mod frame;
mod kept;
mod menus;
mod motion;
mod rex;
mod sheets;
mod tabdrag;
mod tabs;
mod view;
mod window;

pub use rex::tuning;

use closed::Closed;

pub(crate) use actions::{ACTIONS, clash};
use actions::{MENUS, TYPING};
use tabs::state_of;
pub use window::{another, fonts, open, quit};
use window::{grid_chords, next_theme, window_for};

use crate::field::Field;
use crate::look::{Look, pressed};
use crate::palette::Step;
use crate::pane::{Keys, Opening, PaneEvent, Reach, TermPane};
use crate::restore::Saved;
use crate::settings::Open;
use crate::wallpaper;
use parallax::gpui::{
    App, AppContext, Context, Entity, EntityId, KeyDownEvent, Pixels, Point, ScrollHandle,
    ShaderId, Size, Subscription, Task, Window,
};
use parallax::gpui::{Image, RenderImage};
use scute_config::{Chord, Side};
use scute_session::{
    Backend, Flavor, Link, New, On, Remote, SessionRow, Window as RexWindow, default_socket, there,
};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

/// The label of a Rex session of ours; the next ones are `scute-2`, `scute-3`...
const SESSION: &str = "scute";

/// A session on one server: its socket and its id, as two servers number theirs alike.
type RexSession = (PathBuf, String);

/// What the row of tabs was when the active one was last brought in sight: its room, that tab, its place, and how many.
type StripSeen = (Size<Pixels>, Option<u64>, usize, usize);

/// How far a Rex session opened whole is followed.
enum Followed {
    /// After a restart, until Rex says how it is now: the panes opened for it at the start, by the block each was on.
    Asked(HashMap<EntityId, String>),
    /// Its windows, as last shown.
    Shown(Vec<RexWindow>),
}

/// The session a remote pane is in.
fn session_of(r: &Remote) -> RexSession {
    (r.link.socket().to_owned(), r.at.session.clone())
}

/// The session id and block a pane is on, or is still opening on.
fn on_block(pane: &Entity<TermPane>, cx: &App) -> Option<(String, String)> {
    let p = pane.read(cx);
    let own = |(s, b): (&str, &str)| (s.to_owned(), b.to_owned());
    p.at().map(own).or_else(|| match p.opening()? {
        Saved::Shell(_, s, b) => Some((s.clone(), b.clone())),
        Saved::Pane(_) | Saved::Across(_) | Saved::Down(_) | Saved::Whole(..) => None,
    })
}

/// How a run of splits lays its panes: side by side, or one above the other.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Axis {
    Across,
    Down,
}

/// Which side of a pane a new split goes on: before it (left or above) or after it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum End {
    Before,
    After,
}

/// The shares of a run's split `i` and of the one that comes beside it: an even run stays even, and in one a person has
/// sized the two take half of what the one had.
fn beside(shares: &[f32], i: usize) -> f32 {
    let was = shares[i];
    match shares.iter().all(|s| (s - was).abs() < f32::EPSILON) {
        true => was,
        false => was / 2.,
    }
}

/// A tab's panes: one, or a run of splits along an axis, each with its weight (its share of the run) and a split again.
enum Split {
    Pane(Entity<TermPane>),
    Run(Axis, Vec<(f32, Split)>),
}

impl Split {
    fn panes(&self) -> Vec<Entity<TermPane>> {
        match self {
            Split::Pane(p) => vec![p.clone()],
            Split::Run(_, kids) => kids.iter().flat_map(|(_, k)| k.panes()).collect(),
        }
    }

    /// Puts `new` (a pane, or a whole tab's splits) on the `end` side of the pane `at` along `axis`: into the run
    /// `at` is in when that run goes the same way (`beside` says their shares), else into a new run of the two.
    /// Gives `new` back when `at` isn't here.
    fn split(&mut self, at: EntityId, axis: Axis, end: End, new: Split) -> Option<Split> {
        match self {
            Split::Pane(p) if p.entity_id() == at => {
                let here = Split::Pane(p.clone());
                let pair = match end {
                    End::Before => [new, here],
                    End::After => [here, new],
                };
                *self = Split::Run(axis, pair.into_iter().map(|s| (1., s)).collect());
                None
            }
            Split::Pane(_) => Some(new),
            Split::Run(along, kids) => {
                let mut new = new;
                for i in 0..kids.len() {
                    if *along == axis && matches!(&kids[i].1, Split::Pane(p) if p.entity_id() == at)
                    {
                        let shares: Vec<f32> = kids.iter().map(|(s, _)| *s).collect();
                        let share = beside(&shares, i);
                        kids[i].0 = share;
                        let to = match end {
                            End::Before => i,
                            End::After => i + 1,
                        };
                        kids.insert(to, (share, new));
                        return None;
                    }
                    new = kids[i].1.split(at, axis, end, new)?;
                }
                Some(new)
            }
        }
    }

    /// Takes the pane `at` out; a run left with one split becomes that split. True when nothing is left here.
    fn remove(&mut self, at: EntityId) -> bool {
        match self {
            Split::Pane(p) => p.entity_id() == at,
            Split::Run(_, kids) => {
                kids.retain_mut(|(_, k)| !k.remove(at));
                match kids.len() {
                    0 => true,
                    1 => {
                        if let Some((_, only)) = kids.pop() {
                            *self = only;
                        }
                        false
                    }
                    _ => false,
                }
            }
        }
    }

    /// The run at `path` (child indices from here), if it is one.
    fn run_at(&mut self, path: &[usize]) -> Option<(Axis, &mut Vec<(f32, Split)>)> {
        match (self, path.split_first()) {
            (Split::Run(axis, kids), None) => Some((*axis, kids)),
            (Split::Run(_, kids), Some((i, rest))) => kids.get_mut(*i)?.1.run_at(rest),
            (Split::Pane(_), _) => None,
        }
    }

    /// The child indices down to the pane `at`.
    fn path_to(&self, at: EntityId) -> Option<Vec<usize>> {
        match self {
            Split::Pane(p) => (p.entity_id() == at).then(Vec::new),
            Split::Run(_, kids) => kids.iter().enumerate().find_map(|(i, (_, k))| {
                k.path_to(at).map(|mut p| {
                    p.insert(0, i);
                    p
                })
            }),
        }
    }

    /// Every run's panes back to even shares.
    fn equalize(&mut self) {
        if let Split::Run(_, kids) = self {
            for (w, k) in kids {
                *w = 1.;
                k.equalize();
            }
        }
    }

    /// Trades the places of panes `a` and `b`.
    fn swap(&mut self, a: &Entity<TermPane>, b: &Entity<TermPane>) {
        match self {
            Split::Pane(p) if p == a => *p = b.clone(),
            Split::Pane(p) if p == b => *p = a.clone(),
            Split::Pane(_) => {}
            Split::Run(_, kids) => kids.iter_mut().for_each(|(_, k)| k.swap(a, b)),
        }
    }
}

struct Tab {
    /// Its own number for as long as it lives: what is open over the window names a tab by it, never by its place,
    /// which changes as tabs close and move.
    id: u64,
    root: Split,
    /// The pane that has (or last had) the keys; the tab is named after it.
    focused: Entity<TermPane>,
    /// Only the focused pane shows, filling the tab.
    zoomed: bool,
    /// The name given by hand (double click, `renameTab`); `None` follows the focused pane.
    name: Option<String>,
    /// No bell, attention or notifications from it (`muteTab`).
    muted: bool,
}

/// Tabs leaving one window for another, with the sessions followed through them and the one to show.
struct Moved {
    tabs: Vec<Tab>,
    followed: HashMap<RexSession, Followed>,
    show: u64,
}

/// What the pointer is dragging: the window by its bare frame, the rail's edge, the gap after child `.1` of the run at
/// path `.0`, or a tab; and the one frame a dragged tab lands in, drawn `by` from its new place with nothing easing,
/// before it eases in.
#[derive(Clone, Debug, PartialEq)]
enum Drag {
    /// Pressed, not moved yet: the first move hands it to the system.
    Window,
    Rail,
    Gap(Vec<usize>, usize),
    /// The gap between a pane and what its `scee` shows beside it.
    Aside(EntityId),
    Tab(tabdrag::TabDrag),
    Landing {
        tab: u64,
        by: [f32; 2],
    },
}

/// What's measured on screen each frame, for the pointer and the direction keys.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Spot {
    Pane(EntityId),
    /// A run of splits by its path from the tab's root.
    Run(Vec<usize>),
    /// A pane and its `Aside` together.
    Aside(EntityId),
    /// The panel of a pane's `Aside`.
    Panel(EntityId),
    /// A tab in the row, by its `Tab::id`.
    Tab(u64),
}

/// What a close is of; a tab by its `Tab::id`. Every way of closing goes through `Scute::shut` with one of these.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Shut {
    Pane(EntityId),
    Tab(u64),
    /// Every tab but this one.
    Others(u64),
    /// A Rex session, with all that runs in it.
    Session(RexSession),
    Window,
    /// Scute, with every window.
    App,
}

/// The closing actions: a held key does them once, or it would close tab after tab.
const ONCE: [&str; 4] = ["closePane", "closeTab", "closeOthers", "endSession"];

/// What is open over the window: one of these, never two. It changes only in `Scute::open` (and `answer`, which
/// takes a question away), so leaving a state always does that state's leaving.
enum Over {
    None,
    /// The palette: its step, its query and the lit row. The keys type into the query.
    Palette {
        step: Step,
        query: String,
        lit: usize,
    },
    /// A tab's new name, typed in its place.
    Rename {
        tab: u64,
        was: String,
        field: Entity<Field>,
        /// What the field says, and the keys leaving it.
        _events: [Subscription; 2],
    },
    /// Every tab by what its program is doing; the keys type into the filter.
    Activity {
        query: String,
    },
    /// The sessions menu: what its field does with Enter, the field, why the last try failed, and the session or
    /// machine a right click is about with where its small menu hangs.
    Sessions {
        ask: Ask,
        field: Entity<Field>,
        _events: Subscription,
        error: Option<String>,
        held: Option<(Held, Point<Pixels>)>,
    },
    Commands,
    /// A tab's own menu (right click), hung under it.
    Tab(u64),
    /// Asking before a close ends a program: under the tab it is about (`Scute::asked_under`), else where the pointer
    /// was.
    Confirm(Shut, Point<Pixels>),
    /// A question from a Rex action: its link, call id and what it asks, with the field a text answer is typed in.
    Prompt {
        link: Link,
        call: String,
        asks: serde_json::Value,
        field: Option<(Entity<Field>, Subscription)>,
    },
}

impl Over {
    /// The text the keys type into, in the states that have one outside a field.
    fn text(&mut self) -> Option<&mut String> {
        match self {
            Over::Palette { query, .. } | Over::Activity { query } => Some(query),
            Over::None
            | Over::Rename { .. }
            | Over::Sessions { .. }
            | Over::Commands
            | Over::Tab(_)
            | Over::Confirm(..)
            | Over::Prompt { .. } => None,
        }
    }
}

/// A film under the frame: what plays it, its frame on show, and what takes each next one.
struct Film {
    player: wallpaper::Player,
    on_show: Option<Arc<RenderImage>>,
    _reel: Task<()>,
}

pub struct Scute {
    look: Look,
    chords: Rc<Vec<(String, Chord)>>,
    tabs: Vec<Tab>,
    active: usize,
    /// Where the tabs are (starts as `ui.json` `tabs.side`; `tabsPlace` moves them).
    side: Side,
    tabs_open: bool,
    /// Where the tabs are scrolled to, when more are there than fit.
    strip: ScrollHandle,
    /// In any other, the active tab is brought back in sight.
    strip_room: Rc<Cell<Option<StripSeen>>>,
    /// The side rail's width, and whether its edge is being dragged.
    rail_w: Pixels,
    /// Each program's own icon, looked up once by name (`app_icon`); `None` when it has none and wears our glyph.
    app_icons: HashMap<String, Option<Arc<Image>>>,
    /// What the pointer is dragging, if anything.
    drag: Option<Drag>,
    over: Over,
    /// The next tab's `Tab::id`.
    next_tab: u64,
    /// Closed tabs, newest last, for `reopenTab`.
    closed: Vec<Closed>,
    /// Folders worked in lately (the state file's), for the palette.
    folders: Vec<String>,
    /// Where panes and runs landed last frame, window px (x, y, w, h).
    spots: Rc<RefCell<HashMap<Spot, [f32; 4]>>>,
    /// What the chrome last heard of each pane.
    known: HashMap<EntityId, Known>,
    /// The window title last set.
    title: String,
    /// Actions run from the palette, newest first.
    recent: Vec<&'static str>,
    /// The sessions on the Rex server, with the link they were read through; read again each time the sessions menu
    /// opens.
    rex: Option<(Link, Vec<SessionRow>)>,
    /// What the active pane's Rex can make, as last asked (`new_block`).
    flavors: Vec<Flavor>,
    /// How each listed machine answered, by its endpoint in `ui.json` `rex.hosts`.
    host_sessions: HashMap<String, Reached>,
    /// The machines of the person's ssh config, read each time the sessions menu opens.
    saved_hosts: Vec<String>,
    /// A folder or program to start with (the command line's, or a file for skink), until the next tab takes it.
    launch: Option<crate::args::Launch>,
    /// Each Rex session opened whole, to follow changes made elsewhere.
    followed: HashMap<RexSession, Followed>,
    /// The frame's material, once registered, and the source it was registered from (`Look::frame_shader`);
    /// `None` draws the frame colour.
    frame_shader: Option<ShaderId>,
    frame_source: String,
    /// The wallpaper under the frame, as last read from the settings.
    wallpaper: wallpaper::Shown,
    /// The film under the frame while one plays.
    film: Option<Film>,
    /// The parts of the window drawn apart from the frame.
    bar: Entity<frame::Part>,
    body: Entity<frame::Part>,
    /// The frame's field where it is painted in strips; told of each step (`Frame`).
    frame: Entity<frame::Frame>,
    /// When the window opened: the field's time runs from it.
    born: Instant,
    /// The field's time in this drawing, seconds, in whole steps: read once, or what is painted on either side of a
    /// step would differ.
    time: f32,
    /// Steps the frame's field (ui.json `backdrop.fps`) while the window is in front.
    _tick: Option<Task<()>>,
    /// Where the body, the sheets and the pill landed last frame (`measure`).
    seen: Rc<Cell<[[f32; 4]; 2]>>,
    /// What is on its way on screen: a tab sliding in, panes popping and gliding.
    stage: Rc<RefCell<motion::Stage>>,
    /// What hides the field, so its shader isn't run there.
    covers: Rc<RefCell<frame::Covers>>,
    /// Claims the shown panes' terminals back whenever this window comes to the front.
    _activation: Option<Subscription>,
    /// The window is being resized (until it rests this long, when it is saved).
    resizing: Option<Task<()>>,
    _bounds: Option<Subscription>,
    /// Wears the design again whenever a setting changes (`live`).
    _design: Subscription,
    /// The settings pane, shown in place of the sheets while open.
    settings: Option<(Entity<crate::settings::Settings>, Subscription)>,
    /// The Rex servers this window serves (`serve_rex`): one serving loop per socket.
    served_rex: HashMap<PathBuf, Task<()>>,
    /// The short word at the window's edge (`toast.rs`).
    toast: crate::toast::Toast<Task<()>>,
}

/// What the chrome shows of a pane, so it draws again only when that changes and a change to `blocked` is told once.
#[derive(Clone, PartialEq)]
struct Known {
    state: String,
    /// When the state last changed.
    since: std::time::Instant,
    message: String,
    name: String,
    program: String,
}

/// The bar's menus.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Menu {
    /// Where the tabs live, new tabs and windows, where the tabs sit.
    Sessions,
    /// Every tab by what its program is doing.
    Activity,
    /// Every action with its keys.
    Commands,
    /// A tab's own menu (right click), hung under it, by the tab's id.
    Tab(u64),
    /// Asking before closing what runs a program (`Over::Confirm`).
    Confirm,
    /// A question from a Rex action, hung from the sessions button.
    Prompt,
}

/// What a menu row does when picked. Rows over a list that refreshes while the menu is open (tabs, Rex sessions,
/// machines, folders) carry ids, resolved when picked (gone: nothing happens). `Theme`, `Type` and `Reply` index
/// lists that only the menu's own picks change (or that are fixed for the menu's life), so their places hold.
#[derive(Clone)]
enum Pick {
    Act(&'static str),
    Place(Side),
    /// Goes to the tab with this id (ids, not places: the tab may have moved since the menu drew).
    Tab(u64),
    /// "Keep": only closes the menu; going anywhere is the Tab row's business.
    Keep,
    Theme(usize),
    /// A command from `commands.json`, typed at the prompt.
    Type(usize),
    /// A new tab in a recent folder.
    Folder(String),
    Rename(u64),
    Duplicate(u64),
    /// Closes what's named, without asking (`true` asks first).
    Shut(Shut, bool),
    /// Types choice `.1` of the agent in the tab with id `.0`.
    Answer(u64, usize),
    /// Goes to a known folder (`cd`) in the active pane.
    Cd(String),
    /// A Rex block of this flavor beside the active pane.
    Block(String),
    /// A session on the Rex server, by its id.
    Session(String),
    /// A new session on a machine from `ui.json` `rex.hosts` (by endpoint), or (`Some`) one of its sessions, by id.
    Host(String, Option<String>),
    /// A machine of the person's ssh config, by its name there.
    Saved(String),
    /// Starts this machine's Rex server.
    StartRex,
    /// Fetches Rex, and shows the page that says how far that is.
    InstallRex,
    /// A right click on a session or machine, or a choice about it.
    Hold(Held),
    /// Closes the tab with this id from the activity menu, which stays open for the next (unless it asks).
    CloseHere(u64),
    RenameHeld,
    RemoveHost(String),
    /// Ends this Rex session, asking first where that is set.
    EndSession(RexSession),
    /// An item of Rex's question, by its place.
    Reply(usize),
}

/// How another machine answered.
enum Reached {
    /// Asked, not answered yet.
    Asking,
    /// Its sessions, and the socket they were read through.
    Up(PathBuf, Vec<SessionRow>),
    /// It wasn't reached: why.
    Down(String),
}

/// What the sessions menu's field does with Enter.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Ask {
    /// Filters the sessions; opens the first match, or makes a session by that name.
    Filter,
    /// Adds a machine (`user@host`), once it answers.
    AddHost,
    RenameSession(RexSession),
    /// Renames a machine, by its endpoint in `ui.json` `rex.hosts`.
    RenameHost(String),
}

/// What a right click in the sessions menu is about.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Held {
    /// A session of this server's, by its id.
    Session(String),
    /// A machine, by its endpoint in `ui.json` `rex.hosts`.
    Host(String),
}

impl Scute {
    /// A new pane: the Rex session `at` names (a server's socket, a session's label or id, and maybe one of its
    /// blocks), or a session of its own, the next of ours (`scute`, `scute-2`, ...) on this machine's Rex; a local
    /// shell when there is no Rex.
    ///
    /// How Scute maps onto Rex: tabs and splits made here are sessions of their own, found again by label when
    /// Scute comes back. A session made elsewhere, opened from the sessions menu, comes in whole: each Rex window a
    /// tab, its splits ours (in equal shares), each block a pane.
    fn open_pane(
        &mut self,
        at: Option<(PathBuf, String, Option<String>)>,
        folder: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<TermPane> {
        let dir = (folder.as_ref()).map_or(String::new(), |f| f.display().to_string());
        // What the command line asked for runs on this machine, never in a session already doing something.
        if let Some(l) = self.launch.take() {
            let local = Backend::Local {
                command: l.command,
                cwd: l.folder.or(folder),
            };
            let opening = Opening::first(vec![local], "local", Saved::Pane(dir));
            return self.show(opening, window, cx);
        }
        let (backends, name, saved) = match at {
            None => (self.new_shell(folder), SESSION.to_owned(), Saved::Pane(dir)),
            Some((socket, name, block)) => {
                let on = block.clone().map_or(On::Focused, On::Block);
                let rex = self.on_rex(Some(socket), &name, on);
                let local = Backend::Local {
                    command: Vec::new(),
                    cwd: folder,
                };
                let saved = match block {
                    Some(block) => Saved::Shell(dir, name.clone(), block),
                    None => Saved::Pane(dir),
                };
                (rex.into_iter().chain([local]).collect(), name, saved)
            }
        };
        self.show(Opening::first(backends, &name, saved), window, cx)
    }

    /// Where a new shell in `folder` opens: a session of its own in this machine's Rex, else here.
    pub(super) fn new_shell(&self, folder: Option<PathBuf>) -> Vec<Backend> {
        let fresh = On::Fresh {
            cwd: folder.clone(),
        };
        let local = Backend::Local {
            command: Vec::new(),
            cwd: folder,
        };
        (self.on_rex(default_socket(), SESSION, fresh).into_iter())
            .chain([local])
            .collect()
    }

    /// The session `label` (a label or an id) on the Rex at `socket`, when there is one.
    pub(super) fn on_rex(&self, socket: Option<PathBuf>, label: &str, on: On) -> Option<Backend> {
        Some(Backend::Rex {
            socket: socket.filter(|s| there(s))?,
            label: label.to_owned(),
            on,
            tuning: self.tuning(),
        })
    }

    /// Shows a pane at once; its program is reached meanwhile (`PaneEvent::Opened`).
    pub(super) fn show(
        &mut self,
        opening: Opening,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<TermPane> {
        let (look, chords) = (self.look.clone(), grid_chords(&self.chords));
        let pane = cx.new(|cx| TermPane::new(opening, look, chords, window, cx));
        self.wire(&pane, window, cx);
        pane
    }

    /// Hears `pane`'s news and actions for as long as one of this window's tabs holds it.
    fn wire(&mut self, pane: &Entity<TermPane>, window: &mut Window, cx: &mut Context<Self>) {
        let held = |s: &Self, id| {
            s.tabs
                .iter()
                .any(|t| t.root.panes().iter().any(|p| p.entity_id() == id))
        };
        cx.observe_in(pane, window, move |s, pane, window, cx| {
            if held(s, pane.entity_id()) {
                s.hear(&pane, window, cx)
            }
        })
        .detach();
        cx.subscribe_in(pane, window, move |s, from, ev: &PaneEvent, window, cx| {
            if !held(s, from.entity_id()) {
                return;
            }
            match ev {
                PaneEvent::Output if s.on_show(from) => from.update(cx, |_, cx| cx.notify()),
                PaneEvent::Output => s.hear(from, window, cx),
                PaneEvent::Opened => {
                    if s.tabs.get(s.active).is_some_and(|t| t.focused == *from) {
                        s.keep_focus(cx)
                    }
                    s.serve_rex(window, cx, None);
                    s.save(window, cx)
                }
                PaneEvent::Action(name) => s.act(name, window, cx),
                PaneEvent::Run(command) => {
                    s.launch = Some(crate::args::Launch {
                        folder: None,
                        command: command.clone(),
                    });
                    s.new_tab(None, window, cx)
                }
                news => s.told(from, news, window, cx),
            }
        })
        .detach();
        // A Rex pane may be the first in this window (Rex started after the window did).
        self.serve_rex(window, cx, Some(pane));
    }

    /// A new tab: on the Rex block `at`, else a new session in the active pane's folder.
    fn new_tab(
        &mut self,
        at: Option<(PathBuf, String, Option<String>)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A program waiting to be started runs here, on this machine: its tab is never Rex's to make, or the
        // program would start in whichever pane came next.
        let here = at.is_none().then(|| self.here(window, cx)).flatten();
        if let (None, None, Some(r)) = (&at, &self.launch, self.followed_remote(window, cx)) {
            return cx
                .spawn_in(window, async move |this, cx| {
                    let made = r.new_window(here.as_deref()).await;
                    let _ = this.update_in(cx, |s, window, cx| match made {
                        Ok(made) => s.go_to_block(&r.link, made, window, cx),
                        Err(e) => log::warn!("Rex: {e}"),
                    });
                })
                .detach();
        }
        self.tab_in(at, here, window, cx);
    }

    /// Tab `i` when there is one.
    fn jump(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        if i < self.tabs.len() {
            self.select(i, window, cx);
        }
    }

    fn close_tab(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        if i >= self.tabs.len() {
            return;
        }
        let saved = self.saved_tab(&self.tabs[i], cx);
        let gone = self.tabs.remove(i);
        self.forget_tabs();
        if self.tabs.is_empty() {
            // The app may quit with its last window: its shells go first.
            let ends = self.look.ui.tabs.end_programs;
            let dying: Vec<_> = (gone.root.panes().into_iter().filter(|_| ends)).collect();
            self.end_closed(&dying, cx);
            self.save(window, cx);
            self.forget(window);
            window.remove_window();
            return;
        }
        self.put_away(gone, saved, cx);
        // The tab being looked at stays the one looked at, and an open menu keeps the typing.
        if i == self.active {
            self.select(i.min(self.tabs.len() - 1), window, cx);
        } else {
            // A tab that wasn't on show closed: the one on show stays, with the keys and the settings where they
            // were.
            self.active -= usize::from(i < self.active);
            self.save(window, cx);
            cx.notify();
        }
        self.focus_asking(window, cx);
    }

    /// What was open about a tab or a pane that has left goes with it, or the keys would still type into it.
    fn forget_tabs(&mut self) {
        let gone = match &self.over {
            Over::Tab(id) | Over::Rename { tab: id, .. } => self.at(*id).is_none(),
            Over::Confirm(shut, _) => match shut {
                Shut::Pane(_) | Shut::Tab(_) | Shut::Others(_) => self.asked_under(shut).is_none(),
                Shut::Session(_) | Shut::Window | Shut::App => false,
            },
            Over::None
            | Over::Palette { .. }
            | Over::Activity { .. }
            | Over::Sessions { .. }
            | Over::Commands
            | Over::Prompt { .. } => false,
        };
        if gone {
            self.over = Over::None;
        }
    }

    fn select(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.tabs.is_empty() {
            return;
        }
        self.active = i % self.tabs.len();
        self.strip.scroll_to_item(self.active);
        // Going to a tab shows it: the settings were over it. A split's gap being dragged was the old tab's.
        self.settings = None;
        self.drag = None;
        let pane = self.tabs[self.active].focused.clone();
        self.claim(cx);
        self.focus_pane(pane, window, cx);
    }

    /// Stops what plays in every pane off the screen: another tab's, or behind the zoomed one.
    fn quiet_unseen(&self, cx: &mut Context<Self>) {
        for (i, t) in self.tabs.iter().enumerate() {
            for p in t.root.panes() {
                if i != self.active || (t.zoomed && t.focused != p) {
                    p.update(cx, |p, cx| p.hush(cx));
                }
            }
        }
    }

    /// Takes the shown panes' terminals back from any other client of their sessions.
    fn claim(&self, cx: &mut Context<Self>) {
        for p in self
            .tabs
            .get(self.active)
            .map(|t| t.root.panes())
            .unwrap_or_default()
        {
            p.update(cx, |p, cx| p.claim(cx));
        }
    }

    /// Gives the keys to a half of `pane`: its terminal, or the panel beside it.
    fn give(
        &mut self,
        pane: Entity<TermPane>,
        to: Keys,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        pane.update(cx, |p, cx| p.reach(Reach::To(to), cx));
        self.focus_pane(pane, window, cx);
    }

    /// The keys to `pane`, to the half of it that had them last; a panel of another pane lets go of them.
    fn focus_pane(&mut self, pane: Entity<TermPane>, window: &mut Window, cx: &mut Context<Self>) {
        let focus = pane.read(cx).hears();
        if let Some(t) = self.tabs.get_mut(self.active) {
            let past = std::mem::replace(&mut t.focused, pane.clone());
            if past != pane {
                past.update(cx, |p, cx| p.reach(Reach::Elsewhere, cx));
            }
        }
        window.focus(&focus, cx);
        self.quiet_unseen(cx);
        self.keep_focus(cx);
        // Kept as it goes, so a crash or a killed app loses no tab or split.
        self.save(window, cx);
        cx.notify();
    }

    /// The active tab's pane with the keys (the last one that had them, when none has).
    fn focused(&self, window: &Window, cx: &App) -> Option<Entity<TermPane>> {
        let t = self.tabs.get(self.active)?;
        let panes = t.root.panes();
        let has_keys = panes.into_iter().find(|p| p.read(cx).has_focus(window, cx));
        Some(has_keys.unwrap_or_else(|| t.focused.clone()))
    }

    /// Splits the active pane, `end` side of it, with a new shell in its folder, or with a `block` of Rex's (a flavor).
    fn split(
        &mut self,
        axis: Axis,
        end: End,
        block: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let here = self.here(window, cx);
        let new = block.map_or_else(|| New::Shell(here.clone()), New::Block);
        let (across, after) = (axis == Axis::Across, end == End::After);
        if let Some(r) = self.followed_remote(window, cx) {
            let told = async move { r.split(across, after, &new).await };
            return Self::tell_rex(told, cx);
        }
        let Some(at) = self.focused(window, cx) else {
            return;
        };
        // A split of a Rex shell is in its session, not a session of its own.
        let new = match at.read(cx).remote().cloned() {
            Some(r) => {
                let (place, tuning) = (at.read(cx).place().to_owned(), self.tuning());
                let saved =
                    Saved::Pane((here.as_ref()).map_or(String::new(), |f| f.display().to_string()));
                let called = place.clone();
                let open = move |cols, rows| {
                    r.split_pane(across, after, &new, &called, (cols, rows), &tuning)
                };
                let opening = Opening {
                    open: Box::new(open),
                    place,
                    saved,
                };
                self.show(opening, window, cx)
            }
            None => self.open_pane(None, here, window, cx),
        };
        if let Some(t) = self.tabs.get_mut(self.active) {
            t.root
                .split(at.entity_id(), axis, end, Split::Pane(new.clone()));
            t.zoomed = false;
        }
        self.focus_pane(new, window, cx);
    }

    /// The focused pane's Rex block when its session is followed whole: tabs, splits and closes there go to Rex,
    /// and come back as its view changes, so the session is the same wherever it is opened next.
    fn followed_remote(&self, window: &Window, cx: &App) -> Option<scute_session::Remote> {
        self.followed_block(&self.focused(window, cx)?, cx)
    }

    fn followed_block(&self, pane: &Entity<TermPane>, cx: &App) -> Option<scute_session::Remote> {
        let r = pane.read(cx).remote()?.clone();
        self.followed.contains_key(&session_of(&r)).then_some(r)
    }

    /// Sends a change to Rex without waiting for it; a failure is logged.
    fn tell_rex(
        change: impl std::future::Future<Output = Result<(), scute_session::Error>> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        cx.background_executor()
            .spawn(async move {
                if let Err(e) = change.await {
                    log::warn!("Rex: {e}");
                }
            })
            .detach();
    }

    /// Waits, off the window's thread, for shells being ended, and says so in place when one could not be.
    fn tell_ended(
        ends: Vec<std::sync::mpsc::Receiver<scute_session::Killed>>,
        cx: &mut Context<Self>,
    ) {
        let wait = cx.background_executor().spawn(async move {
            (ends.into_iter())
                .filter_map(
                    |e| match e.recv_timeout(std::time::Duration::from_secs(60)) {
                        Ok(scute_session::Killed::Failed(why)) => Some(why),
                        Ok(scute_session::Killed::Closed | scute_session::Killed::AlreadyGone) => {
                            None
                        }
                        // No answer, in time or at all, is no word that it went.
                        Err(e) => Some(e.to_string()),
                    },
                )
                .collect::<Vec<_>>()
        });
        cx.spawn(async move |_, cx| {
            let failed = wait.await;
            if !failed.is_empty() {
                log::warn!("not ended: {}", failed.join("; "));
                cx.update(|cx| crate::toast::say(cx, "notEnded"));
            }
        })
        .detach();
    }

    fn close_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The panel is a pane beside its terminal: with the keys, it is what closes.
        if let Some(at) = self.focused(window, cx)
            && at.read(cx).keys() == Keys::Panel
        {
            return at.update(cx, |p, cx| p.shut_aside(cx));
        }
        if let Some(at) = self.focused(window, cx) {
            self.shut(Shut::Pane(at.entity_id()), true, window, cx)
        }
    }

    /// Closes pane `id`, and its tab with the last one.
    fn end_pane(&mut self, id: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        let on = (self.tabs.iter().map(|t| t.root.panes()))
            .find(|panes| panes.iter().any(|p| p.entity_id() == id));
        let Some(panes) = on else {
            return;
        };
        // Rex lays a followed split out again without the block. A tab's last pane closes as its tab does
        // (`tabs.keepClosed`), and with `tabs.endPrograms` off nothing is ended.
        let pane = panes.iter().find(|p| p.entity_id() == id);
        if panes.len() > 1
            && self.look.ui.tabs.end_programs
            && let Some(r) = pane.and_then(|p| self.followed_block(p, cx))
        {
            let (told, ends) = std::sync::mpsc::channel();
            cx.background_executor()
                .spawn(async move {
                    let _ = told.send(r.kill().await);
                })
                .detach();
            return Self::tell_ended(vec![ends], cx);
        }
        if let Some(pane) = pane {
            self.drop_pane(pane, window, cx);
        }
    }

    /// Takes a pane away (closed, or its program ended), and its tab with the last one.
    pub(super) fn drop_pane(
        &mut self,
        pane: &Entity<TermPane>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(i) = (self.tabs.iter()).position(|t| t.root.panes().contains(pane)) else {
            return;
        };
        let t = &mut self.tabs[i];
        if t.root.panes().len() == 1 {
            return self.close_tab(i, window, cx);
        }
        t.root.remove(pane.entity_id());
        self.forget_tabs();
        let t = &mut self.tabs[i];
        if self.look.ui.tabs.end_programs {
            let ends = pane.read(cx).kill();
            Self::tell_ended(vec![ends], cx);
        }
        // Zoom stays on its pane while there is a split behind it.
        t.zoomed &= t.focused != *pane && t.root.panes().len() > 1;
        if t.focused == *pane
            && let Some(next) = t.root.panes().into_iter().next()
        {
            t.focused = next.clone();
            if i == self.active {
                self.focus_pane(next, window, cx);
            }
        }
        self.save(window, cx);
        cx.notify()
    }

    /// Where the pane shortcuts stop in the active tab, in order: each terminal, then the panel beside it when that
    /// has a use for keys.
    fn stops(&self, cx: &App) -> Vec<(Entity<TermPane>, Keys)> {
        (self.tabs.get(self.active).into_iter())
            .flat_map(|t| t.root.panes())
            .flat_map(|p| {
                let panel = p.read(cx).panel_takes().then(|| (p.clone(), Keys::Panel));
                [(p, Keys::Terminal)].into_iter().chain(panel)
            })
            .collect()
    }

    /// The stop that has the keys.
    fn stop(&self, window: &Window, cx: &App) -> Option<(Entity<TermPane>, Keys)> {
        let at = self.focused(window, cx)?;
        let keys = at.read(cx).keys();
        Some((at, keys))
    }

    fn next_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (at, stops) = (self.stop(window, cx), self.stops(cx));
        let i = stops.iter().position(|s| Some(s) == at.as_ref());
        let next = stops.get(i.map_or(0, |i| i + 1) % stops.len().max(1));
        if let Some((pane, keys)) = next.cloned() {
            self.give(pane, keys, window, cx);
        }
    }

    fn with_pane(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut TermPane, &mut Context<TermPane>),
    ) {
        if let Some(p) = self.focused(window, cx) {
            p.update(cx, f);
        }
    }

    /// Opens settings on what `open` asks for (a section, the welcome), or shuts them when they already show it: the
    /// same press opens and shuts.
    fn settings(&mut self, open: Open, window: &mut Window, cx: &mut Context<Self>) {
        // One overlay at a time: opening settings ends whatever sheet was up (Rex questions answered
        // cancelled), so the two never stack with keys going to the hidden one.
        // `open` also drops the settings on show; they are kept here for the toggle below.
        let shown = self.settings.take();
        self.open(Over::None, window, cx);
        self.settings = shown;
        match &self.settings {
            Some((s, _)) if !s.read(cx).shows(open) => s.update(cx, |s, cx| s.open(open, cx)),
            Some(_) => {
                self.settings = None;
                let pane = self.tabs.get(self.active).map(|t| t.focused.clone());
                if let Some(p) = pane {
                    self.focus_pane(p, window, cx)
                }
            }
            None => {
                let look = self.look.clone();
                let s = cx.new(|cx| crate::settings::Settings::new(open, look, window, cx));
                let sub = cx.subscribe_in(
                    &s,
                    window,
                    |me, _, _: &crate::settings::SettingsEvent, window, cx| {
                        me.settings(Open::Any, window, cx)
                    },
                );
                self.settings = Some((s, sub));
            }
        }
        cx.notify()
    }

    /// The typing goes back to the open menu's field, if it has one.
    fn focus_asking(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Over::Sessions { field, .. } = &self.over {
            window.focus(&field.read(cx).focus.clone(), cx);
        }
    }

    /// Where tab `id` is now, if it still is.
    fn at(&self, id: u64) -> Option<usize> {
        self.tabs.iter().position(|t| t.id == id)
    }

    fn key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let press = pressed(&ev.keystroke);
        let hit =
            (grid_chords(&self.chords).iter()).find_map(|(n, c)| (*c == press).then(|| n.clone()));
        if let Some(name) = hit {
            if !(ev.is_held && ONCE.contains(&name.as_str())) {
                self.act(&name, window, cx);
            }
            cx.stop_propagation();
        }
    }
}
