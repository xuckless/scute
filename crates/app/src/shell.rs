//! The window: our frame, the tabs (along the top or down the side, `ui.json` `tabs.side`) and the sheets the active
//! tab's panes sit on. Every app key is an action named in `ui.json`; `ACTIONS` maps each name to what it does.

use crate::live::{self, Live};
use crate::look::{Look, caps, hsla};
use crate::menu::{Place, Row};
use crate::pane::{PaneEvent, TermPane};
use crate::programs::{app_icon, first_word};
use parallax::gpui::{
    Anchor, AnyElement, App, AppContext, Bounds, Context, CornerShape, CustomMaterial, Entity,
    EntityId, FontWeight, Hsla, InteractiveElement, IntoElement, KeyDownEvent, MouseButton,
    ParentElement, Pixels, Render, Role, ShaderId, SharedString, StatefulInteractiveElement,
    Styled, Subscription, Task, Window, WindowBackgroundAppearance, WindowBounds, WindowOptions,
    canvas, div, px, size,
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
use seesaw_session::{default_socket, install_zsh, open_best};
use seesaw_vt::Scroll;
use std::cell::Cell;
use std::collections::HashMap;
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
    /// The frame's material, once registered, and the source it was registered from (`Look::frame_shader`);
    /// `None` draws the frame colour.
    frame_shader: Option<ShaderId>,
    frame_source: String,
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
    ("find", "Find", "search", |s, w, cx| {
        s.with_pane(w, cx, |p, cx| p.open_find(cx))
    }),
    ("findNext", "Find older", "chevron-up", |s, w, cx| {
        s.with_pane(w, cx, |p, cx| p.find_step(true, cx))
    }),
    ("findPrev", "Find newer", "chevron-down", |s, w, cx| {
        s.with_pane(w, cx, |p, cx| p.find_step(false, cx))
    }),
    ("findClose", "Close find", "x", |s, w, cx| {
        s.with_pane(w, cx, |p, cx| p.close_find(cx))
    }),
    ("promptPrev", "Previous prompt", "chevron-up", |s, w, cx| {
        s.with_pane(w, cx, |p, cx| p.view(Scroll::Prompts(-1), cx))
    }),
    ("promptNext", "Next prompt", "chevron-down", |s, w, cx| {
        s.with_pane(w, cx, |p, cx| p.view(Scroll::Prompts(1), cx))
    }),
    ("scrollTop", "Scroll to top", "", |s, w, cx| {
        s.with_pane(w, cx, |p, cx| p.view(Scroll::Top, cx))
    }),
    ("scrollBottom", "Scroll to bottom", "", |s, w, cx| {
        s.with_pane(w, cx, |p, cx| p.view(Scroll::Bottom, cx))
    }),
    ("pageUp", "Page up", "", |s, w, cx| {
        s.with_pane(w, cx, |p, cx| {
            p.view(Scroll::Rows(-isize::from(p.grid.1 as i16)), cx)
        })
    }),
    ("pageDown", "Page down", "", |s, w, cx| {
        s.with_pane(w, cx, |p, cx| {
            p.view(Scroll::Rows(isize::from(p.grid.1 as i16)), cx)
        })
    }),
    ("selectAll", "Select all", "", |s, w, cx| {
        s.with_pane(w, cx, |p, cx| p.select_all(cx))
    }),
    ("copyOutput", "Copy last output", "copy", |s, w, cx| {
        s.with_pane(w, cx, |p, cx| p.copy_output(cx))
    }),
    ("clear", "Clear", "", |s, w, cx| {
        s.with_pane(w, cx, |p, cx| p.clear(cx))
    }),
    ("reset", "Reset terminal", "", |s, w, cx| {
        s.with_pane(w, cx, |p, cx| p.reset(cx))
    }),
    ("openLink", "Open link", "globe", |s, w, cx| {
        s.with_pane(w, cx, |p, cx| p.open_link(cx))
    }),
    ("copyLink", "Copy link", "copy", |s, w, cx| {
        s.with_pane(w, cx, |p, cx| p.copy_link(false, cx))
    }),
    ("copyPath", "Copy path", "copy", |s, w, cx| {
        s.with_pane(w, cx, |p, cx| p.copy_link(true, cx))
    }),
    ("showHere", "Show here", "eye", |s, w, cx| {
        s.with_pane(w, cx, |p, cx| p.show_here(cx))
    }),
    ("newTab", "New tab", "plus", |s, w, cx| s.new_tab(w, cx)),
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
        let places = &s.look.ui.menu.places;
        s.side = places
            .iter()
            .skip_while(|x| x.side != s.side)
            .nth(1)
            .or(places.first())
            .map_or(s.side, |p| p.side);
        s.tabs_open = true;
        cx.notify()
    }),
    ("theme", "Next theme", "contrast", |_, _, cx| next_theme(cx)),
    ("shuffle", "New background", "shuffle", |_, _, cx| {
        // A seed from the clock through std's random hasher, kept small enough to read and type.
        use std::hash::BuildHasher as _;
        let seed = std::collections::hash_map::RandomState::new()
            .hash_one(std::time::SystemTime::now())
            % 999_999
            + 1;
        if let Err(e) = live::set(cx, "ui/backdrop/seed", seed.into()) {
            log::warn!("background: {e}");
        }
    }),
    ("copy", "Copy", "copy", |s, w, cx| {
        s.with_pane(w, cx, |p, cx| p.copy(cx))
    }),
    ("paste", "Paste", "paste", |s, w, cx| {
        s.with_pane(w, cx, |p, cx| p.paste(cx))
    }),
    ("zoomIn", "Bigger text", "", |s, w, cx| {
        let step = s.look.ui.pane.zoom;
        s.with_pane(w, cx, |p, cx| p.zoom(step, cx))
    }),
    ("zoomOut", "Smaller text", "", |s, w, cx| {
        let step = s.look.ui.pane.zoom;
        s.with_pane(w, cx, |p, cx| p.zoom(-step, cx))
    }),
    ("zoomReset", "Actual text size", "", |s, w, cx| {
        s.with_pane(w, cx, |p, cx| p.zoom(0.0, cx))
    }),
    ("shellSetup", "Set up the shell", "terminal", |_, _, cx| {
        crate::card::set_up(cx)
    }),
    ("shellRemove", "Remove the shell setup", "x", |_, _, cx| {
        crate::card::remove(cx)
    }),
    ("agentsSetup", "Set up agents", "sparkle", |s, _, cx| {
        if let Some(t) = s.tabs.get(s.active) {
            crate::card::ask(t.focused.entity_id(), crate::card::Job::Agents, cx)
        }
    }),
    ("agentsRemove", "Remove the agent setup", "x", |s, _, cx| {
        if let Some(t) = s.tabs.get(s.active) {
            crate::card::ask(t.focused.entity_id(), crate::card::Job::RemoveAgents, cx)
        }
    }),
];

/// The bar's menus, by their names in `ui.json` `bar.buttons`.
const MENUS: &[(&str, Menu)] = &[
    ("sessions", Menu::Sessions),
    ("activity", Menu::Activity),
    ("commands", Menu::Commands),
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
}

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
        Ok(()) => {
            crate::card::follow(cx);
            window_for(cx)
        }
        Err(e) => log::error!("the bundled design doesn't parse: {e}"),
    }
    cx.activate(true);
}

/// Opens one more Seesaw window.
fn window_for(cx: &mut App) {
    let w = &live::design(cx).ui.window;
    let background = see_through(w);
    let bounds = Bounds::centered(None, size(px(w.width), px(w.height)), cx);
    let options = WindowChrome::Client.options(WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        window_background: background,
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

/// A see-through frame lets the desktop show, blurred where the compositor can (`window.blur`).
fn see_through(w: &seesaw_config::WindowUi) -> WindowBackgroundAppearance {
    match (w.opacity < 1., w.blur) {
        (false, _) => WindowBackgroundAppearance::Opaque,
        (true, false) => WindowBackgroundAppearance::Transparent,
        (true, true) => WindowBackgroundAppearance::Blurred,
    }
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
        let (frame_source, rail_w) = (look.frame_shader(), look.g(look.ui.tabs.rail));
        let mut this = Self {
            chords: chords(&look),
            look,
            tabs: Vec::new(),
            active: 0,
            side,
            tabs_open: true,
            rail_w,
            app_icons: HashMap::new(),
            resizing: false,
            menu: None,
            made: 0,
            frame_shader: cx
                .register_material_shader(&frame_source)
                .inspect_err(|e| log::warn!("frame shader: {e}"))
                .ok(),
            frame_source,
            _tick: None,
            seen: Rc::new(Cell::new([[0.; 4]; 3])),
            _activation: None,
            _design: cx.observe_global_in::<Live>(window, Self::wear),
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
        this.new_tab(window, cx);
        this
    }

    /// A new pane on its own session (Rex when it's there, else a local shell).
    fn open_pane(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<TermPane>> {
        let label = if self.made == 0 {
            "seesaw".to_owned()
        } else {
            format!("seesaw-{}", self.made + 1)
        };
        self.made += 1;
        let pane = open_best(default_socket(), &label, 80, 24)
            .inspect_err(|e| log::error!("no session: {e}"))
            .ok()?;
        let (look, chords) = (self.look.clone(), self.chords.clone());
        let pane = cx.new(|cx| TermPane::new(pane, look, chords, cx));
        cx.observe(&pane, |_, _, cx| cx.notify()).detach();
        cx.subscribe_in(&pane, window, |s, _, ev: &PaneEvent, window, cx| match ev {
            PaneEvent::Action(name) => s.act(name, window, cx),
            PaneEvent::Bell | PaneEvent::Notify { .. } | PaneEvent::Progress(_) => cx.notify(),
        })
        .detach();
        Some(pane)
    }

    fn new_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(pane) = self.open_pane(window, cx) {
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
        let Some(new) = self.open_pane(window, cx) else {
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
    fn wear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let side = self.look.ui.tabs.side;
        self.look = Look::new(live::design(cx), self.look.scale);
        self.look.apply(cx);
        self.chords = chords(&self.look);
        window.set_background_appearance(see_through(&self.look.ui.window));
        let source = self.look.frame_shader();
        if source != self.frame_source {
            self.frame_shader = cx
                .register_material_shader(&source)
                .inspect_err(|e| log::warn!("frame shader: {e}"))
                .ok();
            self.frame_source = source;
        }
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
        let item = |name: &str| {
            ACTIONS
                .iter()
                .find(|(n, ..)| *n == name)
                .map(|(name, label, glyph, _)| {
                    let own = self.look.ui.actions.get(*name);
                    (
                        name,
                        own.map_or(*label, |a| &a.label),
                        own.map_or(*glyph, |a| &a.icon),
                    )
                })
                .map(|(name, label, glyph)| Row::Item {
                    icon: glyph.to_owned().into(),
                    label: label.to_owned().into(),
                    keys: caps(&self.chords, name).join(" "),
                    on: false,
                    pick: Pick::Act(name),
                })
        };
        let m = &self.look.ui.menu;
        let programs = &self.look.ui.programs;
        match menu {
            Menu::Sessions => {
                let on_rex = self
                    .tabs
                    .iter()
                    .flat_map(|t| t.root.panes())
                    .any(|p| p.read(cx).via() == "rex");
                let head = if on_rex { &m.on_rex } else { &m.on_computer };
                std::iter::once(Row::Head(head.clone().into()))
                    .chain(m.sessions.iter().filter_map(|n| item(n)))
                    .chain([Row::Line])
                    .chain(m.places.iter().map(|place| Row::Item {
                        icon: SharedString::default(),
                        label: place.label.clone().into(),
                        keys: String::new(),
                        on: self.side == place.side,
                        pick: Pick::Place(place.side),
                    }))
                    .collect()
            }
            Menu::Activity => {
                let state_of = |t: &Tab| t.focused.read(cx).status.state.clone();
                programs
                    .states
                    .iter()
                    .map(|s| (s.state.as_str(), s.label.as_str()))
                    .chain([("", m.idle.as_str())])
                    .flat_map(|(state, label)| {
                        let tabs: Vec<Row<Pick>> = self
                            .tabs
                            .iter()
                            .enumerate()
                            .filter(|(_, t)| {
                                let s = state_of(t);
                                s == state || (state.is_empty() && programs.state(&s).is_none())
                            })
                            .map(|(i, t)| {
                                let name = t.focused.read(cx).names().0;
                                Row::Item {
                                    icon: programs.of(&first_word(&name)).icon.clone().into(),
                                    label: name.into(),
                                    keys: String::new(),
                                    on: i == self.active,
                                    pick: Pick::Tab(i),
                                }
                            })
                            .collect();
                        let head = (!tabs.is_empty()).then(|| Row::Head(label.to_owned().into()));
                        head.into_iter().chain(tabs)
                    })
                    .collect()
            }
            Menu::Commands if m.commands.is_empty() => {
                ACTIONS.iter().filter_map(|(name, ..)| item(name)).collect()
            }
            Menu::Commands => m.commands.iter().filter_map(|n| item(n)).collect(),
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
        }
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
                .gap(px(self.look.ui.pane.gap))
                .children(kids.iter().map(|k| self.sheets(k, focused, cx)))
                .into_any_element(),
            Split::Pane(pane) => {
                let r = &self.look.roles;
                let ui = &self.look.ui;
                let pn = &ui.pane;
                let g = |n: f32| self.look.g(n);
                let on = pane.entity_id() == focused;
                let id = pane.entity_id().as_u64();
                let motion = cx.theme().motion.clone();
                let hover = cx.theme().motion.hover.clone();
                let utilities = pn.buttons.iter().enumerate().map(|(i, b)| {
                    let me = pane.clone();
                    let action = b.act.clone();
                    div()
                        .id(SharedString::from(format!("pane-button-{id}-{i}")))
                        .size(g(pn.button))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(g(pn.button_radius))
                        .corner_shape(CornerShape::Continuous)
                        .cursor_pointer()
                        .hover(|d| d.bg(self.look.wash(pn.button_hover)))
                        .role(Role::Button)
                        .aria_label(SharedString::from(b.label.clone()))
                        .on_click(cx.listener(move |s, _, window, cx| {
                            cx.stop_propagation();
                            s.focus_pane(me.clone(), window, cx);
                            s.act(&action, window, cx);
                        }))
                        .child(icon(SharedString::from(b.icon.clone())).color(hsla(r.ink3)))
                        .transition(Props::COLORS, hover.clone())
                });
                let p = pane.read(cx);
                let (name, _) = p.names();
                let program = ui.programs.of(&first_word(&name)).icon.clone();
                // The header wears the program's top-row colour, so it blends into whatever the program paints; as
                // see-through as the terminal's ground (`pane.opacity`).
                let ground = p.top_ground().unwrap_or(hsla(r.ground));
                let see_through = pn.opacity < 1.;
                let header = div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(g(pn.header_gap))
                    .h(g(pn.header_height))
                    .pl(g(pn.header_pad[0]))
                    .pr(g(pn.header_pad[1]))
                    .bg(if see_through {
                        ground.opacity(pn.opacity)
                    } else {
                        ground
                    })
                    .child(icon(SharedString::from(program)).color(hsla(r.ink3)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(hsla(if on { r.ink } else { r.ink2 }))
                            .child(name),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(pn.button_gap))
                            .children(utilities),
                    );
                let me = pane.clone();
                let sheet = div()
                    .id(("sheet", id))
                    .relative()
                    .size_full()
                    .flex()
                    .flex_col()
                    .rounded(px(pn.radius))
                    .corner_shape(CornerShape::Continuous)
                    // Solid, or (`pane.opacity` under 1) milky frost over the field, the terminal painting its own
                    // ground see-through on top (grid.rs), so nothing is painted twice.
                    .map(|d| {
                        if see_through {
                            d.backdrop(self.look.milk(pn.frost))
                        } else {
                            d.bg(hsla(r.ground))
                        }
                    })
                    .overflow_hidden()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |s, _, window, cx| s.focus_pane(me.clone(), window, cx)),
                    )
                    .when(pn.header, |d| d.child(header))
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_h_0()
                            .flex()
                            .child(pane.clone()),
                    )
                    // A pane resting out of focus dims a little, as a tiler does (ui.json `pane.restDim`).
                    .opacity(if on || !pn.rest_dim { 1. } else { pn.dim })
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
        // The grid every gap and inset sits on (`ui.json` `grid`, logical px): 4 is a whole 5 device px at 1.25x.
        let g = |n: f32| px(n * ui.grid);
        let wash = |a: f32| tint(r.ink, if light { a * ui.wash.light } else { a });
        let (tb, bar_ui, programs) = (&ui.tabs, &ui.bar, &ui.programs);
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
            let state = programs.state(&p.status.state);
            let program = programs.of(&first_word(&name));
            let shell = program.icon == programs.shell.icon;
            let tile_colour = r.named(state.map_or(&program.colour, |s| &s.colour));
            let mark = if shell && state.is_none() {
                r.ink2
            } else {
                r.ground
            };
            let glyph = match state {
                Some(s) if !s.icon.is_empty() => icon(SharedString::from(s.icon.clone()))
                    .color(hsla(mark))
                    .into_any_element(),
                Some(s) => div()
                    .relative()
                    .size(px(tb.dot))
                    .when(s.pings, |d| {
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
                None => icon(SharedString::from(program.icon.clone()))
                    .color(hsla(mark))
                    .into_any_element(),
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
                .size(g(tb.tile))
                .rounded(g(tb.tile_radius))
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
                    .gap(g(tb.gap))
                    .when(top, |d| {
                        d.flex_1()
                            .min_w_0()
                            .max_w(g(tb.max_width))
                            .h(g(tb.height))
                            .pl(g(tb.pad[0]))
                            .pr(g(tb.pad[1]))
                    })
                    .when(!top, |d| {
                        d.h(g(tb.side_height))
                            .pl(g(tb.side_pad[0]))
                            .pr(g(tb.side_pad[1]))
                    })
                    .rounded(g(tb.radius))
                    .corner_shape(squircle)
                    .cursor_pointer()
                    .font_family(round.clone())
                    // Every tab stands on frost of its own, so it reads over the busiest field: quiet ones lightly,
                    // lifting under the pointer; the active one wears the milky pill.
                    .when(!on, |d| {
                        d.backdrop(milk(tb.milk))
                            .hover(|d| d.bg(wash(tb.hover)))
                            .active(|d| d.bg(wash(tb.press)))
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
                                .rounded(g(tb.radius))
                                .corner_shape(squircle)
                                .backdrop(milk(tb.pill).fallback(hsla(r.raised_hover)))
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
                            .text_color(hsla(r.ink).opacity(if on { 1. } else { tb.quiet }))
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
                            .size(g(tb.close))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(g(tb.tile_radius))
                            .corner_shape(squircle)
                            .opacity(0.)
                            .group_hover("tab", |d| d.opacity(1.))
                            .hover(|d| d.bg(wash(tb.close_hover)))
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
        let button = |i: usize, glyph: &str, label: &str, press: Press, cx: &mut Context<Self>| {
            let open = matches!(press, Press::Open(m, _) if self.menu == Some(m));
            let menu = match press {
                Press::Open(m, corner) if open => Some(crate::menu::panel(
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
                                cx.notify()
                            });
                        }
                    },
                )),
                _ => None,
            };
            let right = matches!(press, Press::Open(_, Anchor::TopRight));
            div()
                .id(("bar-button", i))
                .relative()
                .flex_none()
                .size(g(bar_ui.button))
                .flex()
                .items_center()
                .justify_center()
                .rounded(g(bar_ui.radius))
                .corner_shape(squircle)
                .backdrop(milk(bar_ui.milk))
                .cursor_pointer()
                .when(open, |d| d.bg(wash(bar_ui.lit)))
                .hover(|d| d.bg(wash(bar_ui.hover)))
                .active(|d| d.bg(wash(bar_ui.press)))
                .role(Role::Button)
                .aria_label(SharedString::from(label.to_owned()))
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                .on_click(cx.listener(move |s, _, window, cx| {
                    cx.stop_propagation();
                    match press {
                        Press::Act(name) => s.act(name, window, cx),
                        Press::Open(m, _) => {
                            s.menu = if s.menu == Some(m) { None } else { Some(m) };
                            cx.notify()
                        }
                    }
                }))
                .child(icon(SharedString::from(glyph.to_owned())).color(hsla(r.ink)))
                .children(menu.map(|m| {
                    div()
                        .absolute()
                        .top(g(bar_ui.drop))
                        .map(|d| if right { d.right_0() } else { d.left_0() })
                        .child(m)
                }))
                .transition(Props::COLORS, hover.clone())
                .into_any_element()
        };
        // The bar's buttons as `ui.json` `bar.buttons` lists them; the tabs (or, down the side, the space) go in at
        // `bar.stripAt`. A menu hangs from a button's outer corner: right of the tabs, from its right.
        let mut buttons: Vec<AnyElement> = Vec::new();
        for (i, b) in bar_ui.buttons.iter().enumerate() {
            let menu = b.menu.as_ref().map(|m| MENUS.iter().find(|(n, _)| n == m));
            let act = ACTIONS.iter().find(|(n, ..)| *n == b.act).map(|(n, ..)| *n);
            let corner = if i < bar_ui.strip_at {
                Anchor::TopLeft
            } else {
                Anchor::TopRight
            };
            let press = match (menu, act) {
                (Some(Some((_, m))), _) => Press::Open(*m, corner),
                (None, Some(name)) => Press::Act(name),
                _ => {
                    log::warn!("bar button {}: no such action or menu", b.label);
                    continue;
                }
            };
            // Showing or hiding the tabs is for the side rail; along the top they're always there.
            if top && b.act == "tabs" {
                continue;
            }
            buttons.push(button(i, &b.icon, &b.label, press, cx));
        }
        let strip_at = buttons.len().min(
            bar_ui
                .buttons
                .iter()
                .take(bar_ui.strip_at)
                .filter(|b| !(top && b.act == "tabs"))
                .count(),
        );
        let after = buttons.split_off(strip_at);

        let strip = div()
            .id("tab-strip")
            .flex_1()
            .min_w_0()
            .h(g(tb.strip))
            .flex()
            .items_center()
            .gap(g(tb.strip_gap))
            .role(Role::TabList)
            .aria_label("Tabs");
        let bar = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .items_center()
            .gap(g(bar_ui.gap))
            .children(buttons)
            .map(|d| {
                if top {
                    d.child(strip.children(tabs.drain(..)))
                } else {
                    d.child(div().flex_1())
                }
            })
            .children(after);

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
                        .gap(g(tb.rail_gap))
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
                .w(g(tb.rail_edge))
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
            .px(g(ui.window.inset))
            .pb(g(ui.window.inset))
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
                    let (inset, t) = (s.look.ui.window.inset, &s.look.ui.tabs);
                    let at = f32::from(ev.position.x);
                    let from_left = at - x - f32::from(s.look.g(inset + t.rail_edge / 2.));
                    let width = if s.side == Side::Right {
                        w - f32::from(s.look.g(2. * inset)) - from_left
                    } else {
                        from_left
                    };
                    s.rail_w = px(width).clamp(s.look.g(t.rail_min), s.look.g(t.rail_max));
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
        let side = |[l, d]: [f32; 2]| if light { l } else { d };
        let light_vignette = [side(b.glow), side(b.vignette)];
        let frame = self.frame_shader.map(|id| {
            let top_colour = r.frame;
            let bottom = mix(r.frame, r.ground, b.bottom);
            let [t0, t1, t2, _] = rgba(top_colour);
            let [b0, b1, b2, _] = rgba(bottom);
            CustomMaterial::new(id, hsla(top_colour))
                .param(0, [t0, t1, t2, unit])
                .param(1, [b0, b1, b2, 1. / b.size.max(1.)])
                .param(2, [light_vignette[0], light_vignette[1], b.fps, b.drift])
                // One ink, one grid (the owner's portfolio): dots in the theme's accent, glyphs in its ink.
                .param(
                    3,
                    tone(mix(top_colour, r.accent, b.dot_tone), b.dot_strength),
                )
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
