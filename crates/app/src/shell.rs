//! The window: our frame, the tabs (along the top or down the side, `ui.json` `tabs.side`) and the sheets the active
//! tab's panes sit on. Every app key is an action named in `ui.json`; `ACTIONS` maps each name to what it does.

use crate::live::{self, Live};
use crate::look::{Look, caps, hsla};
use crate::menu::{Place, Row};
use crate::pane::{PaneEvent, TermPane};
use crate::programs::{SHELL, STATES, app_icon, first_word, program};
use parallax::gpui::{
    Anchor, AnyElement, App, AppContext, Bounds, Context, CornerShape, CustomMaterial, Entity,
    EntityId, FontWeight, Hsla, InteractiveElement, IntoElement, KeyDownEvent, MouseButton,
    ParentElement, Pixels, Render, Role, ShaderId, SharedString, StatefulInteractiveElement,
    Styled, Subscription, Task, Window, WindowBounds, WindowOptions, canvas, div, px, size,
};
use parallax::gpui::{Image, ObjectFit, img, transparent_black};
use parallax::icons::icon;
use parallax::motion::chain::AnimateExt as _;
use parallax::motion::curves::Cubic;
use parallax::motion::{Timing, Transition};
use parallax::prelude::*;
use parallax::widgets::{Root, Scaffold, WindowChrome};
use parallax_style::aliases::{LoopExt as _, PING};
use parallax_style::layout_id::LayoutIdExt as _;
use parallax_style::transition::{Props, TransitionExt as _};
use seesaw_config::{Chord, Platform, Rgb, Side, mix};
use seesaw_session::{
    Layout, Link, SessionRow, Tuning, default_socket, install_zsh, open_best, reach, windows,
};
use std::cell::Cell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

/// How a run of splits lays its panes: side by side, or one above the other.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Axis {
    Across,
    Down,
}

/// A tab's panes: one, or a run of splits along an axis, each of them a split again.
enum Split {
    Pane(Entity<TermPane>),
    Run(Axis, Vec<Split>),
}

impl Split {
    fn panes(&self) -> Vec<Entity<TermPane>> {
        match self {
            Split::Pane(p) => vec![p.clone()],
            Split::Run(_, kids) => kids.iter().flat_map(Split::panes).collect(),
        }
    }

    /// Puts `new` after the pane `at` along `axis`: into the run `at` is in when that run goes the same way, else
    /// into a new run of the two. Gives `new` back when `at` isn't here.
    fn split(
        &mut self,
        at: EntityId,
        axis: Axis,
        new: Entity<TermPane>,
    ) -> Option<Entity<TermPane>> {
        match self {
            Split::Pane(p) if p.entity_id() == at => {
                *self = Split::Run(axis, vec![Split::Pane(p.clone()), Split::Pane(new)]);
                None
            }
            Split::Pane(_) => Some(new),
            Split::Run(along, kids) => {
                let mut new = new;
                for i in 0..kids.len() {
                    if *along == axis && matches!(&kids[i], Split::Pane(p) if p.entity_id() == at) {
                        kids.insert(i + 1, Split::Pane(new));
                        return None;
                    }
                    new = kids[i].split(at, axis, new)?;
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
                kids.retain_mut(|k| !k.remove(at));
                match kids.len() {
                    0 => true,
                    1 => {
                        if let Some(only) = kids.pop() {
                            *self = only;
                        }
                        false
                    }
                    _ => false,
                }
            }
        }
    }
}

struct Tab {
    root: Split,
    /// The pane that has (or last had) the keys; the tab is named after it.
    focused: Entity<TermPane>,
    /// Only the focused pane shows, filling the tab.
    zoomed: bool,
}

pub struct Seesaw {
    look: Look,
    chords: Rc<Vec<(String, Chord)>>,
    tabs: Vec<Tab>,
    active: usize,
    /// Where the tabs are (starts as `ui.json` `tabs.side`; `tabsPlace` moves them).
    side: Side,
    tabs_open: bool,
    /// The side rail's width, and whether its edge is being dragged.
    rail_w: Pixels,
    /// Each program's own icon, looked up once by name (`app_icon`); `None` when it has none and wears our glyph.
    app_icons: HashMap<String, Option<Arc<Image>>>,
    resizing: bool,
    /// The bar menu that's open, if one is.
    menu: Option<Menu>,
    made: usize,
    /// The sessions on the Rex server, read again each time the sessions menu opens.
    rex: Vec<SessionRow>,
    /// A question from a Rex action (`rex.ui` pick) on show: its link, call id and prompt.
    prompt: Option<(Link, String, serde_json::Value)>,
    /// The frame's material, once registered; `None` draws the frame colour.
    frame_shader: Option<ShaderId>,
    /// Steps the frame's field (ui.json `backdrop.fps`) while the window is in front.
    _tick: Option<Task<()>>,
    /// Where the body, the sheets and the pill landed last frame (`measure`).
    seen: Rc<Cell<[[f32; 4]; 3]>>,
    /// Claims the shown panes' terminals back whenever this window comes to the front.
    _activation: Option<Subscription>,
    /// Wears the design again whenever a setting changes (`live`).
    _design: Subscription,
}

type Action = fn(&mut Seesaw, &mut Window, &mut Context<Seesaw>);

/// Every app action by its name in `ui.json`'s `keys`: (name, what the command menu calls it, its icon, what it does).
/// Add a row and a key binding to add one; it shows in the command menu by itself.
const ACTIONS: &[(&str, &str, &str, Action)] = &[
    ("newTab", "New tab", "plus", |s, w, cx| {
        s.new_tab(None, w, cx)
    }),
    ("closeTab", "Close tab", "x", |s, w, cx| {
        s.close_tab(s.active, w, cx)
    }),
    ("nextTab", "Next tab", "", |s, w, cx| {
        s.select(s.active + 1, w, cx)
    }),
    ("prevTab", "Previous tab", "", |s, w, cx| {
        s.select(s.active + s.tabs.len().saturating_sub(1), w, cx)
    }),
    ("splitRight", "Split right", "split-right", |s, w, cx| {
        s.split(Axis::Across, w, cx)
    }),
    ("splitDown", "Split down", "split-down", |s, w, cx| {
        s.split(Axis::Down, w, cx)
    }),
    ("nextPane", "Next pane", "", |s, w, cx| s.next_pane(w, cx)),
    ("closePane", "Close pane", "x", |s, w, cx| {
        s.close_pane(w, cx)
    }),
    ("zoomPane", "Zoom pane", "expand", |s, _, cx| {
        if let Some(t) = s.tabs.get_mut(s.active) {
            t.zoomed = !t.zoomed;
        }
        cx.notify()
    }),
    ("newWindow", "New window", "window", |_, _, cx| {
        window_for(cx)
    }),
    ("tabs", "Show or hide tabs", "sidebar", |s, _, cx| {
        s.tabs_open = !s.tabs_open;
        cx.notify()
    }),
    ("tabsPlace", "Move the tabs", "tabs-top", |s, _, cx| {
        s.side = SIDES
            .iter()
            .skip_while(|x| **x != s.side)
            .nth(1)
            .copied()
            .unwrap_or(SIDES[0]);
        s.tabs_open = true;
        cx.notify()
    }),
    ("theme", "Next theme", "contrast", |_, _, cx| next_theme(cx)),
    ("copy", "Copy", "copy", |s, w, cx| {
        s.with_pane(w, cx, |p, cx| p.copy(cx))
    }),
    ("paste", "Paste", "paste", |s, w, cx| {
        s.with_pane(w, cx, |p, cx| p.paste(cx))
    }),
    ("zoomIn", "Bigger text", "", |s, w, cx| {
        s.with_pane(w, cx, |p, cx| p.zoom(0.1, cx))
    }),
    ("zoomOut", "Smaller text", "", |s, w, cx| {
        s.with_pane(w, cx, |p, cx| p.zoom(-0.1, cx))
    }),
    ("zoomReset", "Actual text size", "", |s, w, cx| {
        s.with_pane(w, cx, |p, cx| p.zoom(0.0, cx))
    }),
];

/// The bar's menus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Menu {
    /// Where the tabs live, new tabs and windows, where the tabs sit.
    Sessions,
    /// Every tab by what its program is doing.
    Activity,
    /// Every action with its keys.
    Commands,
    /// A question from a Rex action, hung from the sessions button.
    Prompt,
}

/// What a bar button does when pressed: an action, or a menu hung from a corner.
#[derive(Clone, Copy)]
enum Press {
    Act(&'static str),
    Open(Menu, Anchor),
}

/// What a menu row does when picked.
#[derive(Clone, Copy)]
enum Pick {
    Act(&'static str),
    Place(Side),
    Tab(usize),
    /// A session on the Rex server, by its place in `Seesaw::rex`.
    Session(usize),
    /// A machine from `ui.json` `rex.hosts`.
    Host(usize),
    /// An item of Rex's question, by its place.
    Answer(usize),
}

/// Rex's item pictures we draw with our own icons; the rest go without.
const PROMPT_ICONS: [&str; 5] = ["terminal", "globe", "branch", "code", "package"];

/// How narrow and how wide the side rail may be dragged.
const RAIL_MIN: Pixels = g(40.);
const RAIL_MAX: Pixels = g(120.);

/// The order `tabsPlace` moves the tabs through, and what the sessions menu calls each place.
const PLACES: [(Side, &str); 3] = [
    (Side::Top, "Tabs on top"),
    (Side::Left, "Tabs on the left"),
    (Side::Right, "Tabs on the right"),
];

/// The order `tabsPlace` moves the tabs through.
const SIDES: [Side; 3] = [PLACES[0].0, PLACES[1].0, PLACES[2].0];

/// A pane header's buttons, right to left as read: (icon, action, label). Each acts on its own pane.
const UTILITIES: &[(&str, &str, &str)] = &[
    ("split-right", "splitRight", "Split right"),
    ("split-down", "splitDown", "Split down"),
    ("window", "newWindow", "New window"),
    ("expand", "zoomPane", "Zoom"),
    ("x", "closePane", "Close pane"),
];

/// The type Seesaw is drawn in, bundled so it looks the same everywhere: Geist Plus for the interface, Geist Mono for
/// the grid, Symbols Nerd Font for the prompt's icons (SIL OFL 1.1 and MIT, assets/fonts).
const FONTS: &[&[u8]] = &[
    include_bytes!("../../../assets/fonts/GeistPlus-Regular.ttf"),
    include_bytes!("../../../assets/fonts/GeistPlus-Medium.ttf"),
    include_bytes!("../../../assets/fonts/GeistPlus-SemiBold.ttf"),
    include_bytes!("../../../assets/fonts/GeistPlus-Bold.ttf"),
    include_bytes!("../../../assets/fonts/GeistPlusRounded-Regular.ttf"),
    include_bytes!("../../../assets/fonts/GeistPlusRounded-Medium.ttf"),
    include_bytes!("../../../assets/fonts/GeistPlusRounded-SemiBold.ttf"),
    include_bytes!("../../../assets/fonts/GeistMono-Regular.ttf"),
    include_bytes!("../../../assets/fonts/GeistMono-Medium.ttf"),
    include_bytes!("../../../assets/fonts/GeistMono-Bold.ttf"),
    include_bytes!("../../../assets/fonts/GeistMono-Italic.ttf"),
    include_bytes!("../../../assets/fonts/GeistMono-BoldItalic.ttf"),
    include_bytes!("../../../assets/fonts/SymbolsNerdFontMono-Regular.ttf"),
];

/// Adds the bundled type to the app's text system.
pub fn fonts(cx: &mut App) {
    if let Err(e) = cx.text_system().add_fonts(
        FONTS
            .iter()
            .map(|f| std::borrow::Cow::Borrowed(*f))
            .collect(),
    ) {
        log::warn!("bundled fonts: {e:#}");
    }
}

pub fn open(cx: &mut App) {
    fonts(cx);
    // The prompt marks a shell Seesaw doesn't start (Rex's) sources from the owner's .zshrc.
    install_zsh();
    match live::start(cx) {
        Ok(()) => window_for(cx),
        Err(e) => log::error!("the bundled design doesn't parse: {e}"),
    }
    cx.activate(true);
}

/// Opens one more Seesaw window.
fn window_for(cx: &mut App) {
    let bounds = Bounds::centered(None, size(px(1180.), px(760.)), cx);
    let options = WindowChrome::Client.options(WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        app_id: Some("dev.seesaw.Seesaw".into()),
        ..Default::default()
    });
    let opened = cx.open_window(options, move |window, cx| {
        let app = cx.new(|cx| Seesaw::new(window, cx));
        cx.new(|cx| Root::new(app, window, cx))
    });
    cx.spawn(async move |_| {
        if let Err(e) = opened.await {
            log::error!("cannot open the window: {e:#}");
        }
    })
    .detach();
}

/// The key bindings in `ui.json`, as chords.
fn chords(look: &Look) -> Rc<Vec<(String, Chord)>> {
    let (chords, bad) = look.ui.chords(Platform::current());
    for b in bad {
        log::warn!("key binding not understood: {b}");
    }
    Rc::new(chords)
}

/// The theme after this one, in every window, and kept.
fn next_theme(cx: &mut App) {
    let d = live::design(cx);
    let at = d.themes.iter().position(|t| t.name == d.ui.theme);
    let next = d.themes[at.map_or(0, |i| i + 1) % d.themes.len()]
        .name
        .clone();
    if let Err(e) = live::set(cx, "ui/theme", next.into()) {
        log::warn!("theme: {e}");
    }
}

impl Seesaw {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let look = Look::new(live::design(cx), window.scale_factor());
        look.apply(cx);
        let side = look.ui.tabs.side;
        let mut this = Self {
            chords: chords(&look),
            look,
            tabs: Vec::new(),
            active: 0,
            side,
            tabs_open: true,
            rail_w: g(58.),
            app_icons: HashMap::new(),
            resizing: false,
            menu: None,
            made: 0,
            rex: Vec::new(),
            prompt: None,
            frame_shader: cx
                .register_material_shader(include_str!("shaders/frame.wgsl"))
                .inspect_err(|e| log::warn!("frame shader: {e}"))
                .ok(),
            _tick: None,
            seen: Rc::new(Cell::new([[0.; 4]; 3])),
            _activation: None,
            _design: cx.observe_global::<Live>(Self::wear),
        };
        // A Rex terminal takes its size from the client that owns it, and another window (or device) on the same
        // session may have taken it: coming to the front takes it back.
        this._activation = Some(cx.observe_window_activation(window, |s, window, cx| {
            if window.is_window_active() {
                s.claim(cx);
            }
        }));
        let fps = this.look.ui.backdrop.fps;
        let reduce = cx.theme().motion.reduce_motion.resolve(cx.reduce_motion());
        if fps > 0. && !reduce {
            let step = std::time::Duration::from_secs_f32(1. / fps);
            this._tick = Some(cx.spawn_in(window, async move |this, cx| {
                loop {
                    cx.background_executor().timer(step).await;
                    let alive = this.update_in(cx, |_, window, cx| {
                        if window.is_window_active() {
                            cx.notify()
                        }
                    });
                    if alive.is_err() {
                        break;
                    }
                }
            }));
        }
        this.new_tab(None, window, cx);
        this.serve_rex(window, cx);
        this
    }

    /// A new pane: the Rex session `at` names (a server's socket, a session's label or id, and maybe one of its
    /// blocks), or a session of its own, the next of ours (`seesaw`, `seesaw-2`, ...) on this machine's Rex; a local
    /// shell when there is no Rex.
    ///
    /// How Seesaw maps onto Rex: tabs and splits made here are sessions of their own, found again by label when
    /// Seesaw comes back. A session made elsewhere, opened from the sessions menu, comes in whole: each Rex window a
    /// tab, its splits ours (in equal shares), each block a pane.
    fn open_pane(
        &mut self,
        at: Option<(PathBuf, String, Option<String>)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<TermPane>> {
        let (socket, label, block) = at.map_or_else(
            || {
                self.made += 1;
                let label = match self.made {
                    1 => "seesaw".to_owned(),
                    n => format!("seesaw-{n}"),
                };
                (default_socket(), label, None)
            },
            |(socket, name, block)| (Some(socket), name, block),
        );
        let r = &self.look.ui.rex;
        let tuning = Tuning {
            backoff_ms: r.backoff_ms.clone(),
            attempts: r.attempts,
            resize_batch_ms: r.resize_batch_ms,
            ping_ms: r.ping_ms,
            silence_ms: r.silence_ms,
            connect_ms: r.connect_ms,
        };
        let pane = open_best(socket, &label, block.as_deref(), &tuning, 80, 24)
            .inspect_err(|e| log::error!("no session: {e}"))
            .ok()?;
        let (look, chords) = (self.look.clone(), self.chords.clone());
        let pane = cx.new(|cx| TermPane::new(pane, look, chords, cx));
        cx.observe(&pane, |_, _, cx| cx.notify()).detach();
        cx.subscribe_in(&pane, window, |s, _, ev: &PaneEvent, window, cx| match ev {
            PaneEvent::Action(name) => s.act(name, window, cx),
        })
        .detach();
        Some(pane)
    }

    fn new_tab(
        &mut self,
        at: Option<(PathBuf, String, Option<String>)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(pane) = self.open_pane(at, window, cx) {
            self.tabs.push(Tab {
                root: Split::Pane(pane.clone()),
                focused: pane,
                zoomed: false,
            });
            self.select(self.tabs.len() - 1, window, cx);
        }
    }

    fn close_tab(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        if i >= self.tabs.len() {
            return;
        }
        self.tabs.remove(i);
        if self.tabs.is_empty() {
            window.remove_window();
            return;
        }
        self.select(self.active.min(self.tabs.len() - 1), window, cx);
    }

    fn select(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.tabs.is_empty() {
            return;
        }
        self.active = i % self.tabs.len();
        let pane = self.tabs[self.active].focused.clone();
        self.claim(cx);
        self.focus_pane(pane, window, cx);
    }

    /// Takes the shown panes' terminals back from any other client of their sessions.
    fn claim(&self, cx: &mut Context<Self>) {
        for p in self
            .tabs
            .get(self.active)
            .map(|t| t.root.panes())
            .unwrap_or_default()
        {
            p.read(cx).claim();
        }
    }

    fn focus_pane(&mut self, pane: Entity<TermPane>, window: &mut Window, cx: &mut Context<Self>) {
        let focus = pane.read(cx).focus.clone();
        if let Some(t) = self.tabs.get_mut(self.active) {
            t.focused = pane;
        }
        window.focus(&focus, cx);
        cx.notify();
    }

    /// The active tab's pane with the keys (the last one that had them, when none has).
    fn focused(&self, window: &Window, cx: &App) -> Option<Entity<TermPane>> {
        let t = self.tabs.get(self.active)?;
        let panes = t.root.panes();
        let has_keys = panes
            .into_iter()
            .find(|p| p.read(cx).focus.is_focused(window));
        Some(has_keys.unwrap_or_else(|| t.focused.clone()))
    }

    fn split(&mut self, axis: Axis, window: &mut Window, cx: &mut Context<Self>) {
        let Some(at) = self.focused(window, cx) else {
            return;
        };
        let Some(new) = self.open_pane(None, window, cx) else {
            return;
        };
        if let Some(t) = self.tabs.get_mut(self.active) {
            t.root.split(at.entity_id(), axis, new.clone());
            t.zoomed = false;
        }
        self.focus_pane(new, window, cx);
    }

    fn close_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(at) = self.focused(window, cx) else {
            return;
        };
        let Some(t) = self.tabs.get_mut(self.active) else {
            return;
        };
        if t.root.remove(at.entity_id()) {
            self.close_tab(self.active, window, cx);
            return;
        }
        t.zoomed = false;
        if let Some(next) = t.root.panes().into_iter().next() {
            self.focus_pane(next, window, cx);
        }
    }

    fn next_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(at) = self.focused(window, cx) else {
            return;
        };
        let panes = self
            .tabs
            .get(self.active)
            .map(|t| t.root.panes())
            .unwrap_or_default();
        let i = panes
            .iter()
            .position(|p| p.entity_id() == at.entity_id())
            .unwrap_or(0);
        if let Some(next) = panes.get((i + 1) % panes.len().max(1)).cloned() {
            self.focus_pane(next, window, cx);
        }
    }

    /// A setting changed: draw the design as it is now, here and in every pane.
    fn wear(&mut self, cx: &mut Context<Self>) {
        let side = self.look.ui.tabs.side;
        self.look = Look::new(live::design(cx), self.look.scale);
        self.look.apply(cx);
        self.chords = chords(&self.look);
        if self.look.ui.tabs.side != side {
            self.side = self.look.ui.tabs.side;
        }
        for p in self.tabs.iter().flat_map(|t| t.root.panes()) {
            let (look, chords) = (self.look.clone(), self.chords.clone());
            p.update(cx, |p, cx| p.set_look(look, chords, cx));
        }
        cx.notify();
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

    fn act(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        match ACTIONS.iter().find(|(n, ..)| *n == name) {
            Some((.., run)) => run(self, window, cx),
            None => log::info!("action {name} isn't built yet"),
        }
    }

    /// A menu's rows, from what's true now.
    fn menu_rows(&self, menu: Menu, cx: &App) -> Vec<Row<Pick>> {
        let item = |name: &'static str| {
            ACTIONS
                .iter()
                .find(|(n, ..)| *n == name)
                .map(|(name, label, glyph, _)| Row::Item {
                    icon: glyph,
                    label: (*label).into(),
                    keys: caps(&self.chords, name).join(" "),
                    on: false,
                    pick: Pick::Act(name),
                })
        };
        match menu {
            Menu::Sessions => {
                let on_rex = self
                    .tabs
                    .iter()
                    .flat_map(|t| t.root.panes())
                    .any(|p| p.read(cx).via() == "rex");
                let head = if on_rex { "On Rex" } else { "On this computer" };
                let open = self.open_sessions(cx);
                let sessions = self.rex.iter().enumerate().map(|(i, s)| Row::Item {
                    icon: "",
                    label: s.label.clone().into(),
                    keys: String::new(),
                    on: open.contains(&s.id),
                    pick: Pick::Session(i),
                });
                let hosts = (self.look.ui.rex.hosts.iter().enumerate()).map(|(i, h)| Row::Item {
                    icon: "",
                    label: h.label.clone().into(),
                    keys: String::new(),
                    on: false,
                    pick: Pick::Host(i),
                });
                let line = |any: bool| any.then_some(Row::Line);
                [
                    Some(Row::Head(head.into())),
                    item("newTab"),
                    item("newWindow"),
                    Some(Row::Line),
                ]
                .into_iter()
                .flatten()
                .chain(sessions)
                .chain(line(!self.rex.is_empty()))
                .chain(hosts)
                .chain(line(!self.look.ui.rex.hosts.is_empty()))
                .chain(PLACES.iter().map(|(side, label)| Row::Item {
                    icon: "",
                    label: (*label).into(),
                    keys: String::new(),
                    on: self.side == *side,
                    pick: Pick::Place(*side),
                }))
                .collect()
            }
            Menu::Activity => {
                let state_of = |t: &Tab| t.focused.read(cx).status.state.clone();
                let idle = ("", "Idle");
                STATES
                    .iter()
                    .map(|(s, label, ..)| (*s, *label))
                    .chain([idle])
                    .flat_map(|(state, label)| {
                        let known = |s: &str| STATES.iter().any(|(k, ..)| *k == s);
                        let tabs: Vec<Row<Pick>> = self
                            .tabs
                            .iter()
                            .enumerate()
                            .filter(|(_, t)| {
                                let s = state_of(t);
                                s == state || (state.is_empty() && !known(&s))
                            })
                            .map(|(i, t)| Row::Item {
                                icon: program(&t.focused.read(cx).names().0).1,
                                label: t.focused.read(cx).names().0.into(),
                                keys: String::new(),
                                on: i == self.active,
                                pick: Pick::Tab(i),
                            })
                            .collect();
                        let head = (!tabs.is_empty()).then(|| Row::Head(label.into()));
                        head.into_iter().chain(tabs)
                    })
                    .collect()
            }
            Menu::Commands => ACTIONS.iter().filter_map(|(name, ..)| item(name)).collect(),
            Menu::Prompt => {
                let Some((_, _, p)) = &self.prompt else {
                    return Vec::new();
                };
                let text = |v: &serde_json::Value| v.as_str().unwrap_or_default().to_owned();
                let items = p["items"].as_array().cloned().unwrap_or_default();
                let rows = items.into_iter().enumerate().map(|(i, it)| Row::Item {
                    icon: PROMPT_ICONS
                        .into_iter()
                        .find(|n| it["icon"] == *n)
                        .unwrap_or(""),
                    label: text(&it["title"]).into(),
                    keys: text(&it["detail"]),
                    on: false,
                    pick: Pick::Answer(i),
                });
                [Row::Head(text(&p["title"]).into())]
                    .into_iter()
                    .chain(rows)
                    .collect()
            }
        }
    }

    /// Answers Rex's question on show, if one is: `{"ids": [...]}`, or `{"cancelled": true}` when it is closed.
    fn answer(&mut self, result: serde_json::Value, cx: &mut Context<Self>) {
        if let Some((link, call, _)) = self.prompt.take() {
            cx.background_executor()
                .spawn(async move {
                    if let Err(e) = link.reply(&call, Ok(result)).await {
                        log::warn!("Rex prompt: {e}");
                    }
                })
                .detach();
        }
    }

    fn pick(&mut self, pick: Pick, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        match pick {
            Pick::Act(name) => self.act(name, window, cx),
            Pick::Place(side) => {
                (self.side, self.tabs_open) = (side, true);
                cx.notify()
            }
            Pick::Tab(i) => self.select(i, window, cx),
            Pick::Answer(i) => {
                let id = (self.prompt.as_ref()).map(|(_, _, p)| p["items"][i]["id"].clone());
                if let Some(id) = id {
                    self.answer(serde_json::json!({ "ids": [id] }), cx);
                }
            }
            Pick::Session(i) => {
                let Some(id) = self.rex.get(i).map(|s| s.id.clone()) else {
                    return;
                };
                let shown = self.tabs.iter().position(|t| {
                    t.root
                        .panes()
                        .iter()
                        .any(|p| p.read(cx).remote().is_some_and(|r| r.at.session == id))
                });
                match (shown, default_socket()) {
                    (Some(t), _) => self.select(t, window, cx),
                    (None, Some(socket)) => self.open_session(socket, id, window, cx),
                    (None, None) => {}
                }
            }
            Pick::Host(i) => {
                let Some(host) = self.look.ui.rex.hosts.get(i).cloned() else {
                    return;
                };
                let wait = self.look.ui.rex.connect_ms;
                cx.spawn_in(window, async move |this, cx| {
                    let found = cx
                        .background_executor()
                        .spawn(async move { reach(&host.endpoint, wait) })
                        .await;
                    match found {
                        Ok(socket) => {
                            let at = Some((socket, "seesaw".to_owned(), None));
                            let _ = this.update_in(cx, |s, window, cx| s.new_tab(at, window, cx));
                        }
                        Err(e) => log::warn!("{}: {e}", host.label),
                    }
                })
                .detach();
            }
        }
    }

    /// Lets Rex drive this window: our actions as `seesaw.<name>` for its CLI and keymap, and `client.url.open`
    /// (`rex open`, and `$BROWSER` in Rex terminals): a web page opens in the browser, a file on the terminal's
    /// machine comes over through its block first; and Rex's questions: a pick of one item shows as a menu, the
    /// rest get `not_supported`, so other apps keep showing them.
    fn serve_rex(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        const OPEN: &str = "client.url.open";
        let link = (self.tabs.iter().flat_map(|t| t.root.panes()))
            .find_map(|p| p.read(cx).remote().map(|r| r.link.clone()));
        let Some(link) = link else { return };
        cx.spawn_in(window, async move |this, cx| {
            let names: Vec<(String, &str)> = (ACTIONS.iter())
                .map(|(n, l, ..)| (format!("seesaw.{n}"), *l))
                .chain([(OPEN.to_owned(), "Open")])
                .collect();
            let declared: Vec<(&str, &str)> = names.iter().map(|(n, l)| (n.as_str(), *l)).collect();
            if let Err(e) = link.declare(&declared).await {
                log::warn!("Rex actions: {e}");
            }
            let notices = link.notices();
            while let Ok(n) = notices.recv().await {
                let p = &n.payload;
                let call = p["call_id"].as_str().unwrap_or_default().to_owned();
                let asked = p["action"].as_str().unwrap_or_default();
                let ours = (asked.strip_prefix("seesaw."))
                    .and_then(|a| ACTIONS.iter().find(|(name, ..)| *name == a));
                let answer = match (n.name.as_str(), ours) {
                    ("client_perform_requested", Some((name, ..))) => {
                        let done = this.update_in(cx, |s, window, cx| s.act(name, window, cx));
                        if done.is_err() {
                            break;
                        }
                        Ok(serde_json::Value::Null)
                    }
                    ("client_perform_requested", None) if asked == OPEN => {
                        let url = p["args"]["url"].as_str().unwrap_or_default().to_owned();
                        let block = p["block_id"].as_str().unwrap_or_default().to_owned();
                        let remote = this.update(cx, |s, cx| {
                            (s.tabs.iter().flat_map(|t| t.root.panes())).find_map(|p| {
                                p.read(cx).remote().filter(|r| r.at.block == block).cloned()
                            })
                        });
                        let local = match (url.strip_prefix("file://"), remote.ok().flatten()) {
                            (Some(path), Some(remote)) => {
                                let name = Path::new(path).file_name().map(|n| n.to_os_string());
                                let to = std::env::temp_dir().join("seesaw-open");
                                match (remote.download(path).await, name) {
                                    (Ok(bytes), Some(name)) => std::fs::create_dir_all(&to)
                                        .and_then(|_| std::fs::write(to.join(&name), bytes))
                                        .map(|_| format!("file://{}", to.join(name).display()))
                                        .map_err(|e| e.to_string()),
                                    (Err(e), _) => Err(e.to_string()),
                                    (_, None) => Err(format!("{path} is not a file")),
                                }
                            }
                            _ => Ok(url),
                        };
                        match local {
                            Ok(url) => {
                                let _ = this.update(cx, |_, cx| cx.open_url(&url));
                                Ok(serde_json::Value::Null)
                            }
                            Err(e) => {
                                log::warn!("rex open: {e}");
                                Err(("internal", "Seesaw couldn't fetch the file"))
                            }
                        }
                    }
                    ("client_perform_requested", None) => {
                        Err(("not_supported", "Seesaw has no such action"))
                    }
                    // A pick of one item shows as a menu, answered when picked or closed; the rest we can't show yet.
                    ("client_prompt_requested", _)
                        if p["prompt"]["kind"] == "pick" && p["prompt"]["multiple"] != true =>
                    {
                        let ask = (link.clone(), call, p["prompt"].clone());
                        let _ = this.update(cx, |s, cx| {
                            s.answer(serde_json::json!({ "cancelled": true }), cx);
                            (s.prompt, s.menu) = (Some(ask), Some(Menu::Prompt));
                            cx.notify()
                        });
                        continue;
                    }
                    ("client_prompt_ended", _) => {
                        let _ = this.update(cx, |s, cx| {
                            if s.prompt.as_ref().is_some_and(|(_, c, _)| *c == call) {
                                s.prompt = None;
                                s.menu = s.menu.filter(|m| *m != Menu::Prompt);
                                cx.notify()
                            }
                        });
                        continue;
                    }
                    ("client_prompt_requested", _) => {
                        Err(("not_supported", "Seesaw shows only pick prompts"))
                    }
                    _ => continue,
                };
                if let Err(e) = link.reply(&call, answer).await {
                    log::warn!("Rex reply: {e}");
                }
            }
        })
        .detach();
    }

    /// A Rex session made elsewhere, whole: a tab for each of its windows, with its splits and blocks.
    fn open_session(
        &mut self,
        socket: PathBuf,
        id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let link = (self.tabs.iter().flat_map(|t| t.root.panes()))
            .find_map(|p| p.read(cx).remote().map(|r| r.link.clone()));
        let Some(link) = link else {
            return self.new_tab(Some((socket, id, None)), window, cx);
        };
        cx.spawn_in(window, async move |this, cx| {
            let wins = link
                .attach(&id)
                .await
                .map(|v| windows(&v))
                .unwrap_or_default();
            let _ = this.update_in(cx, |s, window, cx| {
                let first = s.tabs.len();
                for w in wins {
                    let Some(root) = w.layout.and_then(|l| s.grow(&socket, &id, &l, window, cx))
                    else {
                        continue;
                    };
                    let panes = root.panes();
                    let focused = (panes.iter())
                        .find(|p| {
                            let at = p.read(cx).remote().map(|r| r.at.block.clone());
                            at.is_some() && at == w.focused
                        })
                        .or(panes.first())
                        .cloned();
                    if let Some(focused) = focused {
                        s.tabs.push(Tab {
                            root,
                            focused,
                            zoomed: false,
                        });
                    }
                }
                match s.tabs.len() > first {
                    true => s.select(first, window, cx),
                    false => s.new_tab(Some((socket, id, None)), window, cx),
                }
            });
        })
        .detach();
    }

    /// A Rex layout as our splits, a pane on each block; runs along one axis merge, as ours do.
    fn grow(
        &mut self,
        socket: &Path,
        session: &str,
        layout: &Layout,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Split> {
        match layout {
            Layout::Block(b) => {
                let at = (socket.to_owned(), session.to_owned(), Some(b.clone()));
                self.open_pane(Some(at), window, cx).map(Split::Pane)
            }
            Layout::Split {
                across,
                before,
                after,
            } => {
                let axis = if *across { Axis::Across } else { Axis::Down };
                let mut kids: Vec<Split> = [before, after]
                    .into_iter()
                    .filter_map(|k| self.grow(socket, session, k, window, cx))
                    .flat_map(|k| match k {
                        Split::Run(a, inner) if a == axis => inner,
                        k => vec![k],
                    })
                    .collect();
                match kids.len() {
                    0 => None,
                    1 => kids.pop(),
                    _ => Some(Split::Run(axis, kids)),
                }
            }
        }
    }

    /// The ids of the Rex sessions shown in this window's tabs.
    fn open_sessions(&self, cx: &App) -> Vec<String> {
        let panes = self.tabs.iter().flat_map(|t| t.root.panes());
        panes
            .filter_map(|p| p.read(cx).remote().map(|r| r.at.session.clone()))
            .collect()
    }

    fn key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = &ev.keystroke;
        let m = &k.modifiers;
        let hit = self.chords.iter().find(|(_, c)| {
            c.ctrl == m.control
                && c.shift == m.shift
                && c.alt == m.alt
                && c.super_ == m.platform
                && c.key == k.key
        });
        if let Some((name, _)) = hit.cloned() {
            self.act(&name, window, cx);
            cx.stop_propagation();
        }
    }

    /// A split as sheets: a pane on its own sheet (its header, then the terminal), a run as its splits in a row or a
    /// column with the frame showing between them.
    fn sheets(&self, split: &Split, focused: EntityId, cx: &mut Context<Self>) -> AnyElement {
        match split {
            Split::Run(axis, kids) => div()
                .flex()
                .when(*axis == Axis::Down, |d| d.flex_col())
                .flex_1()
                .min_w_0()
                .min_h_0()
                .gap(g(2.))
                .children(kids.iter().map(|k| self.sheets(k, focused, cx)))
                .into_any_element(),
            Split::Pane(pane) => {
                let r = &self.look.roles;
                let ui = &self.look.ui;
                let on = pane.entity_id() == focused;
                let id = pane.entity_id().as_u64();
                let motion = cx.theme().motion.clone();
                let hover = cx.theme().motion.hover.clone();
                let wash = |a: f32| tint(r.ink, if self.look.light { a * 1.6 } else { a });
                let utilities = UTILITIES.iter().map(|(glyph, action, label)| {
                    let me = pane.clone();
                    div()
                        .id((*action, id))
                        .size(g(7.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(g(2.))
                        .corner_shape(CornerShape::Continuous)
                        .cursor_pointer()
                        .hover(|d| d.bg(wash(0.08)))
                        .role(Role::Button)
                        .aria_label(*label)
                        .on_click(cx.listener(move |s, _, window, cx| {
                            cx.stop_propagation();
                            s.focus_pane(me.clone(), window, cx);
                            s.act(action, window, cx);
                        }))
                        .child(icon(*glyph).color(hsla(r.ink3)))
                        .transition(Props::COLORS, hover.clone())
                });
                let p = pane.read(cx);
                let (name, _) = p.names();
                let program = program(&name);
                // The header wears the program's top-row colour, so it blends into whatever the program paints.
                let ground = p.top_ground().unwrap_or(hsla(r.ground));
                let header = div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(g(2.))
                    .h(g(9.))
                    .pl(g(3.))
                    .pr(g(1.))
                    .bg(ground)
                    .child(icon(program.1).color(hsla(r.ink3)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(hsla(if on { r.ink } else { r.ink2 }))
                            .child(name),
                    )
                    .child(div().flex().items_center().gap(px(2.)).children(utilities));
                let me = pane.clone();
                let sheet = div()
                    .id(("sheet", id))
                    .relative()
                    .size_full()
                    .flex()
                    .flex_col()
                    .rounded(px(ui.pane.radius))
                    .corner_shape(CornerShape::Continuous)
                    .bg(hsla(r.ground))
                    .overflow_hidden()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |s, _, window, cx| s.focus_pane(me.clone(), window, cx)),
                    )
                    .when(ui.pane.header, |d| d.child(header))
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_h_0()
                            .flex()
                            .child(pane.clone()),
                    )
                    // A pane resting out of focus dims a little, as a tiler does (ui.json `pane.restDim`).
                    .opacity(if on || !ui.pane.rest_dim { 1. } else { 0.86 })
                    // Focus dims and brightens softly; a split glides the panes to their new places (the layout id
                    // below). Nothing scales or pops: a pane shown again (a tab switch) just appears.
                    .transition(Props::OPACITY, motion.hover.clone());
                div()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .flex()
                    .child(sheet)
                    .layout_id(SharedString::from(format!("sheet-{id}")))
                    .with_transition(motion.fast_spatial)
                    .into_any_element()
            }
        }
    }
}

fn tint(c: Rgb, a: f32) -> Hsla {
    Hsla { a, ..hsla(c) }
}

fn tone(c: Rgb, a: f32) -> [f32; 4] {
    let [r, g, b, _] = rgba(c);
    [r, g, b, a]
}

fn rgba(c: Rgb) -> [f32; 4] {
    [
        f32::from(c.0[0]) / 255.,
        f32::from(c.0[1]) / 255.,
        f32::from(c.0[2]) / 255.,
        1.,
    ]
}

/// Where things landed on screen, by slot (`SEEN_*`), as (x, y, w, h) in window px: the frame's shader casts the
/// shadows of what it can see, so it needs their real places. A change draws one more frame.
fn measure(seen: &Rc<Cell<[[f32; 4]; 3]>>, slot: usize) -> impl IntoElement {
    let seen = seen.clone();
    canvas(
        |_, _, _| (),
        move |b, _, window, _| {
            let at = [
                b.origin.x.into(),
                b.origin.y.into(),
                b.size.width.into(),
                b.size.height.into(),
            ];
            let mut all = seen.get();
            if all[slot] != at {
                all[slot] = at;
                seen.set(all);
                window.refresh();
            }
        },
    )
    .absolute()
    .inset_0()
}
const SEEN_BODY: usize = 0;
const SEEN_SHEET: usize = 1;
const SEEN_PILL: usize = 2;

/// The grid every gap and inset sits on, logical px: 4 is a whole 5 device px at 1.25x, 4 at 1x, 8 at 2x.
const GRID: f32 = 4.;
const fn g(n: f32) -> parallax::gpui::Pixels {
    px(n * GRID)
}

impl Render for Seesaw {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Icons are drawn for the window's pixel density: a new density (another screen) redraws them for it.
        if self.look.scale != window.scale_factor() {
            self.look.scale = window.scale_factor();
            self.look.apply(cx);
        }
        let theme = cx.theme().clone();
        let r = self.look.roles.clone();
        let light = self.look.light;
        let ui = self.look.ui.clone();
        let hover = theme.motion.hover.clone();
        let spatial = theme.motion.fast_spatial.clone();
        let squircle = CornerShape::Continuous;
        let top = self.side == Side::Top;
        let wash = |a: f32| tint(r.ink, if light { a * 1.6 } else { a });
        let round = SharedString::from(ui.kind.round.clone());
        let me = cx.entity().downgrade();
        let milk = |amount: f32| self.look.milk(amount);

        // The tabs. Along the top: a row in a frosted well, each a coloured tile and the title, short. Down the side:
        // a list straight on the field. Either way the active one wears the milky pill, which slides between them.
        for t in &self.tabs {
            let first = first_word(&t.focused.read(cx).names().0);
            self.app_icons
                .entry(first)
                .or_insert_with_key(|name| app_icon(name));
        }
        let mut tabs: Vec<AnyElement> = Vec::new();
        for (i, t) in self.tabs.iter().enumerate() {
            let p = t.focused.read(cx);
            let on = i == self.active;
            let (name, _) = p.names();
            let state = STATES.iter().find(|(s, ..)| *s == p.status.state);
            let (_, program_icon, program_tile) = program(&name);
            let shell = program_icon == SHELL.1;
            let tile_colour = state.map_or(program_tile(&r), |(_, _, f, ..)| f(&r));
            let mark = if shell && state.is_none() {
                r.ink2
            } else {
                r.ground
            };
            let glyph = match state {
                Some((.., name, _)) if !name.is_empty() => {
                    icon(*name).color(hsla(mark)).into_any_element()
                }
                Some((.., pings)) => div()
                    .relative()
                    .size(px(6.))
                    .when(*pings, |d| {
                        d.child(
                            div()
                                .absolute()
                                .inset_0()
                                .rounded_full()
                                .bg(hsla(mark))
                                .animate(("ping", i))
                                .animate_loop(&PING),
                        )
                    })
                    .child(div().relative().size_full().rounded_full().bg(hsla(mark)))
                    .into_any_element(),
                None => icon(program_icon).color(hsla(mark)).into_any_element(),
            };
            // A program with its own icon wears it, unless it has a state to show.
            let own = self
                .app_icons
                .get(&first_word(&name))
                .cloned()
                .flatten()
                .filter(|_| state.is_none());
            let tile = div()
                .relative()
                .flex_none()
                .size(g(5.))
                .rounded(g(1.5))
                .corner_shape(squircle)
                .bg(hsla(tile_colour))
                .flex()
                .items_center()
                .justify_center()
                .map(|d| match own {
                    Some(image) => d
                        .bg(transparent_black())
                        .child(img(image).size_full().object_fit(ObjectFit::Contain)),
                    None => d.child(glyph),
                });
            let close_tab = cx.listener(move |s, _, window, cx| {
                cx.stop_propagation();
                s.close_tab(i, window, cx)
            });
            tabs.push(
                div()
                    .id(("tab", i))
                    .group("tab")
                    .relative()
                    .flex()
                    .items_center()
                    .gap(g(2.))
                    .when(top, |d| {
                        d.flex_1()
                            .min_w_0()
                            .max_w(g(50.))
                            .h(g(7.))
                            .pl(g(1.))
                            .pr(g(1.))
                    })
                    .when(!top, |d| d.h(g(9.)).pl(g(2.)).pr(g(1.5)))
                    .rounded(g(2.5))
                    .corner_shape(squircle)
                    .cursor_pointer()
                    .font_family(round.clone())
                    // Every tab stands on frost of its own, so it reads over the busiest field: quiet ones lightly,
                    // lifting under the pointer; the active one wears the milky pill.
                    .when(!on, |d| {
                        d.backdrop(milk(0.3))
                            .hover(|d| d.bg(wash(0.12)))
                            .active(|d| d.bg(wash(0.16)))
                    })
                    .role(Role::Tab)
                    .aria_label(SharedString::from(name.clone()))
                    .aria_selected(on)
                    // In the bar a press on a tab picks it; it doesn't move the window.
                    .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                    .on_click(cx.listener(move |s, _, window, cx| {
                        cx.stop_propagation();
                        s.select(i, window, cx)
                    }))
                    .when(on, |d| {
                        d.child(
                            div()
                                .absolute()
                                .inset_0()
                                .rounded(g(2.5))
                                .corner_shape(squircle)
                                .backdrop(milk(0.72).fallback(hsla(r.raised_hover)))
                                .child(measure(&self.seen, SEEN_PILL))
                                .layout_id("tab-pill")
                                .with_transition(spatial.clone()),
                        )
                    })
                    .child(tile)
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(hsla(r.ink).opacity(if on { 1. } else { 0.78 }))
                            .font_weight(if on {
                                FontWeight::MEDIUM
                            } else {
                                FontWeight::NORMAL
                            })
                            .child(name),
                    )
                    .child(
                        div()
                            .id(("close", i))
                            .relative()
                            .flex_none()
                            .size(g(5.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(g(1.5))
                            .corner_shape(squircle)
                            .opacity(0.)
                            .group_hover("tab", |d| d.opacity(1.))
                            .hover(|d| d.bg(wash(0.1)))
                            .role(Role::Button)
                            .aria_label("Close tab")
                            .on_click(close_tab)
                            .child(icon("x").color(hsla(r.ink3)))
                            .transition(Props::OPACITY | Props::COLORS, hover.clone()),
                    )
                    .transition(Props::COLORS, hover.clone())
                    .starting_style(|s| s.opacity(0.))
                    .into_any_element(),
            );
        }

        // The bar's buttons, our own: each on a little frost of its own, so it reads over the busy field. A press on
        // one is its own: it neither moves the window nor, pressed twice, zooms it (the bar zooms on any double click
        // that reaches it). A menu's button stays lit while its menu is open, and the menu hangs from it.
        let button = |id: &'static str,
                      glyph: &'static str,
                      label: &'static str,
                      press: Press,
                      cx: &mut Context<Self>| {
            // Rex's questions hang from the sessions button.
            let shown = match (press, self.menu) {
                (Press::Open(Menu::Sessions, _), Some(Menu::Prompt)) => Some(Menu::Prompt),
                (Press::Open(m, _), Some(o)) if m == o => Some(o),
                _ => None,
            };
            let open = shown.is_some();
            let menu = match (press, shown) {
                (Press::Open(_, corner), Some(m)) => Some(crate::menu::panel(
                    "menu",
                    &self.look,
                    self.menu_rows(m, cx),
                    Place::Hang(corner),
                    {
                        let me = me.clone();
                        move |p, window, cx| {
                            let _ = me.update(cx, |s, cx| s.pick(p, window, cx));
                        }
                    },
                    {
                        let me = me.clone();
                        move |_, cx| {
                            let _ = me.update(cx, |s, cx| {
                                s.menu = None;
                                s.answer(serde_json::json!({ "cancelled": true }), cx);
                                cx.notify()
                            });
                        }
                    },
                )),
                _ => None,
            };
            let right = matches!(press, Press::Open(_, Anchor::TopRight));
            div()
                .id(id)
                .relative()
                .flex_none()
                .size(g(8.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(g(2.5))
                .corner_shape(squircle)
                .backdrop(milk(0.4))
                .cursor_pointer()
                .when(open, |d| d.bg(wash(0.12)))
                .hover(|d| d.bg(wash(0.08)))
                .active(|d| d.bg(wash(0.14)))
                .role(Role::Button)
                .aria_label(label)
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                .on_click(cx.listener(move |s, _, window, cx| {
                    cx.stop_propagation();
                    match press {
                        Press::Act(name) => s.act(name, window, cx),
                        Press::Open(m, _) => {
                            s.menu = if s.menu == Some(m) { None } else { Some(m) };
                            let link = (s.tabs.iter().flat_map(|t| t.root.panes()))
                                .find_map(|p| p.read(cx).remote().map(|r| r.link.clone()));
                            if let (Some(Menu::Sessions), Some(link)) = (s.menu, link) {
                                cx.spawn(async move |this, cx| {
                                    if let Ok(rows) = link.sessions().await {
                                        let _ = this.update(cx, |s, cx| {
                                            s.rex = rows;
                                            cx.notify()
                                        });
                                    }
                                })
                                .detach();
                            }
                            cx.notify()
                        }
                    }
                }))
                .child(icon(glyph).color(hsla(r.ink)))
                .children(menu.map(|m| {
                    div()
                        .absolute()
                        .top(g(9.))
                        .map(|d| if right { d.right_0() } else { d.left_0() })
                        .child(m)
                }))
                .transition(Props::COLORS, hover.clone())
                .into_any_element()
        };
        let toggle = button(
            "tabs-toggle",
            "sidebar",
            "Show or hide tabs",
            Press::Act("tabs"),
            cx,
        );
        let sessions = button(
            "sessions",
            "sessions",
            "Sessions",
            Press::Open(Menu::Sessions, Anchor::TopLeft),
            cx,
        );
        let activity = button(
            "activity",
            "eye",
            "What your tabs are doing",
            Press::Open(Menu::Activity, Anchor::TopRight),
            cx,
        );
        let commands = button(
            "commands",
            "command",
            "Commands",
            Press::Open(Menu::Commands, Anchor::TopRight),
            cx,
        );
        let new_tab = button("new-tab", "plus", "New tab", Press::Act("newTab"), cx);

        let strip = div()
            .id("tab-strip")
            .flex_1()
            .min_w_0()
            .h(g(8.))
            .flex()
            .items_center()
            .gap(g(1.))
            .role(Role::TabList)
            .aria_label("Tabs");
        let bar = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .items_center()
            .gap(g(1.5))
            .when(!top, |d| d.child(toggle))
            .child(sessions)
            .map(|d| {
                if top {
                    d.child(strip.children(tabs.drain(..)))
                } else {
                    d.child(div().flex_1())
                }
            })
            .child(activity)
            .child(commands)
            .child(new_tab);

        // Down the side: the tabs on the field, the rail sliding open and shut; what it holds keeps its width, so
        // nothing reflows while it moves.
        let rail_w = self.rail_w;
        let rail = (!top).then(|| {
            div()
                .id("rail")
                .flex_none()
                .h_full()
                .overflow_hidden()
                .w(if self.tabs_open { rail_w } else { px(0.) })
                .opacity(if self.tabs_open { 1. } else { 0. })
                .role(Role::TabList)
                .aria_label("Tabs")
                .child(
                    div()
                        .w(rail_w)
                        .h_full()
                        .flex()
                        .flex_col()
                        .gap(g(1.))
                        .children(tabs),
                )
                // Following the pointer while it's dragged; easing only when it opens or shuts.
                .transition(
                    Props::OPACITY | Props::SIZE,
                    if self.resizing {
                        Transition::from(Timing::new(Duration::ZERO, Cubic::new(0., 0., 1., 1.)))
                    } else {
                        spatial.clone()
                    },
                )
        });
        // The rail's edge: the gap beside it, dragged to make it wider or narrower.
        let edge = (!top && self.tabs_open).then(|| {
            div()
                .id("rail-edge")
                .flex_none()
                .w(g(2.))
                .h_full()
                .cursor_col_resize()
                .role(Role::Splitter)
                .aria_label("Tab list width")
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|s, _, window, cx| {
                        window.prevent_default();
                        s.resizing = true;
                        cx.notify()
                    }),
                )
        });

        // The active tab's sheets, or only its focused pane while zoomed.
        let pages = self.tabs.get(self.active).map(|t| {
            let focused = t.focused.entity_id();
            let zoomed = Split::Pane(t.focused.clone());
            let shown = if t.zoomed { &zoomed } else { &t.root };
            self.sheets(shown, focused, cx)
        });
        let pages = div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .child(measure(&self.seen, SEEN_SHEET))
            .children(pages);

        let body = div()
            .id("seesaw")
            .relative()
            .size_full()
            .flex()
            .when(self.side == Side::Right, |d| d.flex_row_reverse())
            .px(g(2.))
            .pb(g(2.))
            .font_family(SharedString::from(ui.kind.text.clone()))
            .text_color(hsla(r.ink))
            .on_key_down(cx.listener(|s, ev: &KeyDownEvent, window, cx| s.key(ev, window, cx)))
            .on_mouse_move(
                cx.listener(|s, ev: &parallax::gpui::MouseMoveEvent, _, cx| {
                    if !s.resizing {
                        return;
                    }
                    // From the body's inner edge on the rail's side to the pointer, less half the edge.
                    let [x, _, w, _] = s.seen.get()[SEEN_BODY];
                    let at = f32::from(ev.position.x);
                    let from_left = at - x - f32::from(g(3.));
                    let width = if s.side == Side::Right {
                        w - f32::from(g(4.)) - from_left
                    } else {
                        from_left
                    };
                    s.rail_w = px(width).clamp(RAIL_MIN, RAIL_MAX);
                    cx.notify()
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|s, _, _, cx| {
                    s.resizing = false;
                    cx.notify()
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|s, _, _, cx| {
                    s.resizing = false;
                    cx.notify()
                }),
            )
            .capture_key_down(cx.listener(|s, ev: &KeyDownEvent, _, cx| {
                if s.menu.is_some() && ev.keystroke.key == "escape" {
                    s.menu = None;
                    s.answer(serde_json::json!({ "cancelled": true }), cx);
                    cx.stop_propagation();
                    cx.notify()
                }
            }))
            .child(measure(&self.seen, SEEN_BODY))
            .children(rail)
            .children(edge)
            .child(pages);

        // The field (shaders/frame.wgsl) under everything, casting the traced shadows of the sheets and the pill.
        let b = &ui.backdrop;
        let unit = window.scale_factor().round().max(1.);
        let seen = self.seen.get();
        let bar_h = f32::from(theme.layout.scaffold.title_bar_height);
        let (ox, oy) = (seen[SEEN_BODY][0], seen[SEEN_BODY][1] - bar_h);
        let local = |s: usize| {
            let [x, y, w, h] = seen[s];
            if w > 0. {
                [x - ox, y - oy, w, h]
            } else {
                [-1e4, -1e4, 0., 0.]
            }
        };
        let light_vignette = if light { [0.0, 0.05] } else { [0.03, 0.24] };
        let frame = self.frame_shader.map(|id| {
            let top_colour = r.frame;
            let bottom = mix(r.frame, r.ground, 0.65);
            let [t0, t1, t2, _] = rgba(top_colour);
            let [b0, b1, b2, _] = rgba(bottom);
            CustomMaterial::new(id, hsla(top_colour))
                .param(0, [t0, t1, t2, unit])
                .param(1, [b0, b1, b2, 1. / b.size.max(1.)])
                .param(2, [light_vignette[0], light_vignette[1], b.fps, b.drift])
                // One ink, one grid (the owner's portfolio): dots in the theme's accent, glyphs in its ink.
                .param(3, tone(mix(top_colour, r.accent, 0.7), b.dot_strength))
                .param(4, tone(r.ink, b.glyph_strength))
                .param(5, [b.dots, b.glyphs, ui.pane.radius, b.shadow])
                .param(6, local(SEEN_SHEET))
                .param(7, local(SEEN_PILL))
        });
        // The Scaffold's own ground would cover the field (a backdrop draws under its element's background).
        Scaffold::new("seesaw-frame")
            .window_chrome(WindowChrome::Client)
            .fixed()
            .bg(parallax::gpui::transparent_black())
            .when_some(frame, |s, m| s.backdrop(m))
            .title_bar_child(bar)
            .child(body)
    }
}
