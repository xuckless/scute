//! The window: our frame, the tabs (along the top or down the side, `ui.json` `tabs.side`) and the sheets the active
//! tab's panes sit on. Every app key is an action named in `ui.json`; `ACTIONS` maps each name to what it does.

mod tabs;

use tabs::state_of;

use crate::field::{Field, FieldEvent};
use crate::live::{self, Live};
use crate::look::{Look, Room, Screen, caps, hsla, room, sized};
use crate::menu::{Place, Row, Tail};
use crate::palette::Step;
use crate::pane::{PaneEvent, TermPane};
use crate::programs::{app_icon, glyph, sign, tile};
use crate::restore::{SavedTab, State};
use crate::settings::Open;
use crate::wallpaper;
use parallax::gpui::{
    Anchor, AnyElement, App, AppContext, Bounds, Context, CornerShape, CustomMaterial, Entity,
    EntityId, ExternalPaths, FontWeight, Hsla, InteractiveElement, IntoElement, KeyDownEvent,
    MouseButton, ParentElement, Pixels, Point, Render, Role, ShaderId, SharedString,
    StatefulInteractiveElement, Styled, Subscription, Task, Window, WindowBackgroundAppearance,
    WindowBounds, WindowOptions, canvas, div, point, px, size,
};
use parallax::gpui::{Image, ImageSource, RenderImage, img};
use parallax::icons::icon;
use parallax::motion::curves::Cubic;
use parallax::motion::{Timing, Transition};
use parallax::prelude::*;
use parallax::widgets::{Root, Scaffold};
use parallax_style::layout_id::LayoutIdExt as _;
use parallax_style::transition::{Props, TransitionExt as _};
use scute_config::{Chord, Platform, Rgb, Side, mix};
use scute_session::{
    Layout, Link, On, SessionRow, Tuning, Window as RexWindow, default_socket, host_of,
    install_zsh, open_best, reach, rex_installed, start_rex, windows,
};
use scute_vt::Scroll;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

/// How a run of splits lays its panes: side by side, or one above the other.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Axis {
    Across,
    Down,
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

    /// Puts `new` after the pane `at` along `axis`: into the run `at` is in when that run goes the same way (taking
    /// half of `at`'s share), else into a new run of the two. Gives `new` back when `at` isn't here.
    fn split(
        &mut self,
        at: EntityId,
        axis: Axis,
        new: Entity<TermPane>,
    ) -> Option<Entity<TermPane>> {
        match self {
            Split::Pane(p) if p.entity_id() == at => {
                *self = Split::Run(
                    axis,
                    vec![(1., Split::Pane(p.clone())), (1., Split::Pane(new))],
                );
                None
            }
            Split::Pane(_) => Some(new),
            Split::Run(along, kids) => {
                let mut new = new;
                for i in 0..kids.len() {
                    if *along == axis && matches!(&kids[i].1, Split::Pane(p) if p.entity_id() == at)
                    {
                        kids[i].0 /= 2.;
                        let half = kids[i].0;
                        kids.insert(i + 1, (half, Split::Pane(new)));
                        return None;
                    }
                    new = kids[i].1.split(at, axis, new)?;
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

/// What the pointer is dragging: the rail's edge, or the gap after child `.1` of the run at path `.0`.
#[derive(Clone, Debug, PartialEq)]
enum Drag {
    Rail,
    Gap(Vec<usize>, usize),
}

/// What's measured on screen each frame, for the pointer and the direction keys.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Spot {
    Pane(EntityId),
    /// A run of splits by its path from the tab's root.
    Run(Vec<usize>),
}

/// What a close is of; a tab by its `Tab::id`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shut {
    Tab(u64),
    /// Every tab but this one.
    Others(u64),
    Window,
}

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
        text: String,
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
    /// Asking before closing a tab's program (`Shut::Tab`, `Shut::Others`), hung under the tab.
    Confirm(Shut),
    /// Asking before the window closes what runs a program, where the pointer was (the press that closes the window
    /// is the OS's, far from any tab).
    Quit(Point<Pixels>),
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
            Over::Rename { text, .. } => Some(text),
            Over::None
            | Over::Sessions { .. }
            | Over::Commands
            | Over::Tab(_)
            | Over::Confirm(_)
            | Over::Quit(_)
            | Over::Prompt { .. } => None,
        }
    }
}

pub struct Scute {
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
    /// What the pointer is dragging, if anything.
    drag: Option<Drag>,
    over: Over,
    /// The next tab's `Tab::id`.
    next_tab: u64,
    /// Closed tabs, newest last, for `reopenTab`.
    closed: Vec<SavedTab>,
    /// Folders worked in lately (the state file's), for the palette.
    folders: Vec<String>,
    /// Where panes and runs landed last frame, window px (x, y, w, h).
    spots: Rc<RefCell<HashMap<Spot, [f32; 4]>>>,
    /// Each pane's last state, so a change to `blocked` is told once.
    states: HashMap<EntityId, (String, std::time::Instant)>,
    /// The window title last set.
    title: String,
    /// Actions run from the palette, newest first.
    recent: Vec<&'static str>,
    /// The sessions on the Rex server, read again each time the sessions menu opens.
    rex: Vec<SessionRow>,
    /// Each listed machine's sessions, by its place in `ui.json` `rex.hosts`; `None` while it is being reached.
    host_sessions: HashMap<usize, Option<Vec<SessionRow>>>,
    /// A folder or program to start with (the command line's, or a file for skink), until the next tab takes it.
    launch: Option<crate::args::Launch>,
    /// The windows of each Rex session opened whole, as last shown, to follow changes made elsewhere.
    followed: HashMap<String, Vec<RexWindow>>,
    /// The frame's material, once registered, and the source it was registered from (`Look::frame_shader`);
    /// `None` draws the frame colour.
    frame_shader: Option<ShaderId>,
    frame_source: String,
    /// The wallpaper under the frame, as last read from the settings.
    wallpaper: wallpaper::Shown,
    /// The film under the frame while one plays, and its frame on show.
    film: Option<(wallpaper::Player, Option<std::sync::Arc<RenderImage>>)>,
    /// Steps the frame's field (ui.json `backdrop.fps`) while the window is in front.
    _tick: Option<Task<()>>,
    /// Where the body, the sheets and the pill landed last frame (`measure`).
    seen: Rc<Cell<[[f32; 4]; 3]>>,
    /// Claims the shown panes' terminals back whenever this window comes to the front.
    _activation: Option<Subscription>,
    /// The window is being resized (until it rests this long): panes follow it at once instead of gliding.
    resizing: Option<Task<()>>,
    _bounds: Option<Subscription>,
    /// Wears the design again whenever a setting changes (`live`).
    _design: Subscription,
    /// The settings pane, shown in place of the sheets while open.
    settings: Option<(Entity<crate::settings::Settings>, Subscription)>,
    /// The Rex servers this window already serves (`serve_rex`): one serving loop per socket.
    served_rex: HashSet<PathBuf>,
    /// The short word in the corner (`toast.rs`).
    toast: crate::toast::Toast<Task<()>>,
}

pub(crate) type Action = fn(&mut Scute, &mut Window, &mut Context<Scute>);

/// Every app action by its name in `ui.json`'s `keys`: (name, what the command menu calls it, its icon, what it does).
/// Add a row and a key binding to add one; it shows in the command menu by itself.
pub(crate) const ACTIONS: &[(&str, &str, &str, Action)] = &[
    ("palette", "Find a command", "search", |s, w, cx| {
        s.palette(Step::Commands, String::new(), w, cx)
    }),
    ("goToFolder", "Go to folder", "terminal", |s, w, cx| {
        s.palette(Step::Folder, String::new(), w, cx)
    }),
    ("moveTabLeft", "Move tab left", "", |s, _, cx| {
        s.reorder(s.active, s.active.saturating_sub(1), cx)
    }),
    ("moveTabRight", "Move tab right", "", |s, _, cx| {
        s.reorder(s.active, s.active + 1, cx)
    }),
    ("muteTab", "Mute tab", "", |s, _, cx| {
        if let Some(t) = s.tabs.get_mut(s.active) {
            t.muted = !t.muted;
        }
        cx.notify()
    }),
    ("markUnread", "Mark as unread", "", |s, _, cx| {
        if let Some(t) = s.tabs.get(s.active) {
            t.focused.update(cx, |p, cx| {
                p.unread = true;
                cx.notify()
            });
        }
    }),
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
        s.with_pane(w, cx, |p, cx| p.link_act("openLink", None, cx))
    }),
    ("copyLink", "Copy link", "copy", |s, w, cx| {
        s.with_pane(w, cx, |p, cx| p.link_act("copyLink", None, cx))
    }),
    ("copyPath", "Copy path", "copy", |s, w, cx| {
        s.with_pane(w, cx, |p, cx| p.link_act("copyPath", None, cx))
    }),
    ("showHere", "Show here", "eye", |s, w, cx| {
        s.with_pane(w, cx, |p, cx| p.link_act("showHere", None, cx))
    }),
    ("newTab", "New tab", "plus", |s, w, cx| {
        s.new_tab(None, w, cx)
    }),
    ("newSession", "New session", "sessions", |s, w, cx| {
        let at = s.server(cx).map(|socket| (socket, String::new(), None));
        s.new_tab(at, w, cx)
    }),
    ("changeSession", "Change session", "sessions", |s, w, cx| {
        s.ask(Ask::Filter, "", w, cx)
    }),
    ("renameSession", "Rename session", "pen", |s, w, cx| {
        let r = s.focused(w, cx).and_then(|p| p.read(cx).remote().cloned());
        if let Some(r) = r {
            let label = (s.rex.iter())
                .find(|x| x.id == r.at.session)
                .map(|x| x.label.clone());
            s.ask(
                Ask::RenameSession(r.at.session),
                &label.unwrap_or_default(),
                w,
                cx,
            )
        }
    }),
    ("addHost", "Add remote host", "globe", |s, w, cx| {
        s.ask(Ask::AddHost, "", w, cx)
    }),
    ("session1", "Session 1", "", |s, w, cx| {
        s.go_session(0, w, cx)
    }),
    ("session2", "Session 2", "", |s, w, cx| {
        s.go_session(1, w, cx)
    }),
    ("session3", "Session 3", "", |s, w, cx| {
        s.go_session(2, w, cx)
    }),
    ("session4", "Session 4", "", |s, w, cx| {
        s.go_session(3, w, cx)
    }),
    ("session5", "Session 5", "", |s, w, cx| {
        s.go_session(4, w, cx)
    }),
    ("session6", "Session 6", "", |s, w, cx| {
        s.go_session(5, w, cx)
    }),
    ("session7", "Session 7", "", |s, w, cx| {
        s.go_session(6, w, cx)
    }),
    ("session8", "Session 8", "", |s, w, cx| {
        s.go_session(7, w, cx)
    }),
    ("session9", "Session 9", "", |s, w, cx| {
        s.go_session(8, w, cx)
    }),
    ("closeTab", "Close tab", "x", |s, w, cx| {
        if let Some(t) = s.tabs.get(s.active) {
            s.shut(Shut::Tab(t.id), true, w, cx)
        }
    }),
    ("reopenTab", "Reopen closed tab", "plus", |s, w, cx| {
        s.reopen(w, cx)
    }),
    ("renameTab", "Rename tab", "pen", |s, w, cx| {
        if let Some(id) = s.tabs.get(s.active).map(|t| t.id) {
            s.rename(id, w, cx)
        }
    }),
    ("duplicateTab", "Duplicate tab", "copy", |s, w, cx| {
        if let Some(id) = s.tabs.get(s.active).map(|t| t.id) {
            s.duplicate(id, w, cx)
        }
    }),
    ("endSession", "Delete this session", "x", |s, w, cx| {
        let on = (s.tabs.get(s.active))
            .and_then(|t| t.focused.read(cx).remote().map(|r| r.at.session.clone()));
        match on {
            Some(id) => s.end_session(id, w, cx),
            None => s.close_tab(s.active, w, cx),
        }
    }),
    ("closeOthers", "Close other tabs", "x", |s, w, cx| {
        if let Some(t) = s.tabs.get(s.active) {
            s.shut(Shut::Others(t.id), true, w, cx)
        }
    }),
    ("answer", "Next agent waiting", "sparkle", |s, w, cx| {
        s.answer_next(w, cx)
    }),
    ("tab1", "Tab 1", "", |s, w, cx| s.jump(0, w, cx)),
    ("tab2", "Tab 2", "", |s, w, cx| s.jump(1, w, cx)),
    ("tab3", "Tab 3", "", |s, w, cx| s.jump(2, w, cx)),
    ("tab4", "Tab 4", "", |s, w, cx| s.jump(3, w, cx)),
    ("tab5", "Tab 5", "", |s, w, cx| s.jump(4, w, cx)),
    ("tab6", "Tab 6", "", |s, w, cx| s.jump(5, w, cx)),
    ("tab7", "Tab 7", "", |s, w, cx| s.jump(6, w, cx)),
    ("tab8", "Tab 8", "", |s, w, cx| s.jump(7, w, cx)),
    ("tab9", "Last tab", "", |s, w, cx| {
        s.select(s.tabs.len().saturating_sub(1), w, cx)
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
    ("focusLeft", "Pane on the left", "", |s, w, cx| {
        s.focus_toward(-1., 0., w, cx)
    }),
    ("focusRight", "Pane on the right", "", |s, w, cx| {
        s.focus_toward(1., 0., w, cx)
    }),
    ("focusUp", "Pane above", "", |s, w, cx| {
        s.focus_toward(0., -1., w, cx)
    }),
    ("focusDown", "Pane below", "", |s, w, cx| {
        s.focus_toward(0., 1., w, cx)
    }),
    ("growLeft", "Widen pane to the left", "", |s, w, cx| {
        s.grow_pane(Axis::Across, -1, w, cx)
    }),
    ("growRight", "Widen pane to the right", "", |s, w, cx| {
        s.grow_pane(Axis::Across, 1, w, cx)
    }),
    ("growUp", "Grow pane upward", "", |s, w, cx| {
        s.grow_pane(Axis::Down, -1, w, cx)
    }),
    ("growDown", "Grow pane downward", "", |s, w, cx| {
        s.grow_pane(Axis::Down, 1, w, cx)
    }),
    ("equalize", "Even out panes", "", |s, _, cx| s.equalize(cx)),
    ("swapPane", "Swap panes", "", |s, w, cx| s.swap(w, cx)),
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
        window_for(State::default(), None, cx)
    }),
    (
        "moveToWindow",
        "Move tab to new window",
        "window",
        |s, w, cx| s.move_to_window(s.active, w, cx),
    ),
    ("fullscreen", "Full screen", "expand", |_, w, _| {
        w.toggle_fullscreen()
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
    ("wallpaper", "Choose a wallpaper", "picture", |_, w, cx| {
        wallpaper::choose(w, cx)
    }),
    ("nextWallpaper", "Next wallpaper", "shuffle", |_, _, cx| {
        wallpaper::next(cx)
    }),
    ("removeWallpaper", "Remove wallpaper", "x", |_, _, cx| {
        wallpaper::show(None, cx)
    }),
    ("interface", "Settings", "sliders", |s, w, cx| {
        s.settings(Open::Any, w, cx)
    }),
    ("shortcuts", "Keyboard shortcuts", "keyboard", |s, w, cx| {
        s.settings(Open::Section(crate::settings::SHORTCUTS), w, cx)
    }),
    ("welcome", "Show the welcome", "book", |s, w, cx| {
        s.settings(Open::Welcome, w, cx)
    }),
    (
        "recommendations",
        "Recommendations",
        "package",
        |s, w, cx| s.settings(Open::Section(crate::card::RECOMMEND), w, cx),
    ),
    ("inspect", "Inspect layout", "search", |_, w, cx| {
        parallax::widgets::inspector::toggle(w, cx)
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
        crate::card::run(crate::card::Job::Kit, cx)
    }),
    ("shellRemove", "Remove the shell setup", "x", |_, _, cx| {
        crate::card::remove(cx)
    }),
    ("agentsSetup", "Set up agents", "sparkle", |_, _, cx| {
        crate::card::run(crate::card::Job::Agents, cx)
    }),
    ("agentsRemove", "Remove the agent setup", "x", |_, _, cx| {
        crate::card::run(crate::card::Job::RemoveAgents, cx)
    }),
];

/// The bar's menus, by their names in `ui.json` `bar.buttons`.
const MENUS: &[(&str, Menu)] = &[
    ("sessions", Menu::Sessions),
    ("activity", Menu::Activity),
    ("commands", Menu::Commands),
];

/// The keys that only mean something while typing in the palette or a tab's name (their bindings are in `ui.json`
/// `keys` too); while typing, no other key does anything.
const TYPING: &[(&str, Action)] = &[
    ("paletteNext", |s, _, cx| s.move_lit(1, cx)),
    ("palettePrev", |s, _, cx| s.move_lit(-1, cx)),
    ("paletteShortcut", |s, w, cx| s.change_shortcut(w, cx)),
    ("paletteRun", |s, w, cx| s.run_typed(w, cx)),
    ("menuClose", |s, w, cx| s.open(Over::None, w, cx)),
    ("fieldErase", |s, _, _| {
        if let Some(text) = s.over.text() {
            text.pop();
        }
    }),
];

/// The least and most a Rex split's first side may weigh, and what a number that is no share (NaN) becomes.
const SPLIT_SHARE: (f32, f32, f32) = (0.05, 0.95, 0.5);

/// A split ratio from server JSON as a share a layout can hold.
fn split_share(ratio: f32) -> f32 {
    let (least, most, none) = SPLIT_SHARE;
    match ratio.is_finite() {
        true => ratio.clamp(least, most),
        false => none,
    }
}

/// Counts the files Rex has asked to open, for a folder of each.
static OPENED: AtomicU64 = AtomicU64::new(0);

/// Waits before declaring our actions to a Rex server again after its notices ended, ms; then the socket is let go.
const REDECLARE_MS: [u64; 4] = [500, 2000, 8000, 30000];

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
    /// Asking before closing what runs a program, hung under the tab.
    Confirm(Shut),
    /// A question from a Rex action, hung from the sessions button.
    Prompt,
}

/// What a bar button does when pressed: an action, or a menu hung from a corner.
#[derive(Clone, Copy)]
enum Press {
    Act(&'static str),
    Open(Menu),
}

/// A tab being dragged, by its focused pane (its index changes as it moves).
#[derive(Clone, Copy)]
struct DragTab(EntityId);

/// What follows the pointer while a tab is dragged: nothing; the tab itself moves through the row.
struct Dragless;
impl Render for Dragless {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

/// What a menu row does when picked. Rows over a list that refreshes while the menu is open (tabs, Rex sessions) carry
/// ids, resolved when picked (gone: nothing happens). `Theme`, `Type`, `Folder`, `Cd`, `Host`'s machine and `Reply` index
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
    Folder(usize),
    Rename(u64),
    Duplicate(u64),
    /// Closes what's named, without asking (`true` asks first).
    Shut(Shut, bool),
    /// Types choice `.1` of the agent in the tab with id `.0`.
    Answer(u64, usize),
    /// Goes to a known folder (`cd`) in the active pane.
    Cd(usize),
    /// A session on the Rex server, by its id.
    Session(String),
    /// A new session on a machine from `ui.json` `rex.hosts`, or (`Some`) one of its sessions, by id.
    Host(usize, Option<String>),
    /// Starts this machine's Rex server.
    StartRex,
    /// A right click on a session or machine, or a choice about it.
    Hold(Held),
    /// Closes the tab with this id from the activity menu, which stays open for the next.
    CloseHere(u64),
    RenameHeld,
    RemoveHost(usize),
    /// Ends the Rex session with this id.
    EndSession(String),
    /// An item of Rex's question, by its place.
    Reply(usize),
}

/// What the sessions menu's field does with Enter.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Ask {
    /// Filters the sessions; opens the first match, or makes a session by that name.
    Filter,
    /// Adds a machine (`user@host`), once it answers.
    AddHost,
    RenameSession(String),
    /// Renames a machine, by its place in `ui.json` `rex.hosts`.
    RenameHost(usize),
}

/// What a right click in the sessions menu is about.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Held {
    /// A session of this server's, by its id.
    Session(String),
    /// A machine, by its place in `ui.json` `rex.hosts`.
    Host(usize),
}

/// Rex's item pictures we draw with our own icons; the rest go without.
const PROMPT_ICONS: [&str; 5] = ["terminal", "globe", "branch", "code", "package"];

/// The type Scute is drawn in, bundled so it looks the same everywhere: Geist Plus for the interface, Geist Mono for
/// the grid, Symbols Nerd Font for the prompt's icons (SIL OFL 1.1 and MIT, assets/fonts).
/// The type built into the app, by file: the UI's Geist Plus, the terminal's Geist Mono and the Nerd Font symbols.
const FONTS: &[(&str, &[u8])] = &[
    (
        "GeistPlus-Regular.ttf",
        include_bytes!("../../../assets/fonts/GeistPlus-Regular.ttf"),
    ),
    (
        "GeistPlus-Medium.ttf",
        include_bytes!("../../../assets/fonts/GeistPlus-Medium.ttf"),
    ),
    (
        "GeistPlus-SemiBold.ttf",
        include_bytes!("../../../assets/fonts/GeistPlus-SemiBold.ttf"),
    ),
    (
        "GeistPlus-Bold.ttf",
        include_bytes!("../../../assets/fonts/GeistPlus-Bold.ttf"),
    ),
    (
        "GeistPlusRounded-Regular.ttf",
        include_bytes!("../../../assets/fonts/GeistPlusRounded-Regular.ttf"),
    ),
    (
        "GeistPlusRounded-Medium.ttf",
        include_bytes!("../../../assets/fonts/GeistPlusRounded-Medium.ttf"),
    ),
    (
        "GeistPlusRounded-SemiBold.ttf",
        include_bytes!("../../../assets/fonts/GeistPlusRounded-SemiBold.ttf"),
    ),
    (
        "GeistMono-Regular.ttf",
        include_bytes!("../../../assets/fonts/GeistMono-Regular.ttf"),
    ),
    (
        "GeistMono-Medium.ttf",
        include_bytes!("../../../assets/fonts/GeistMono-Medium.ttf"),
    ),
    (
        "GeistMono-Bold.ttf",
        include_bytes!("../../../assets/fonts/GeistMono-Bold.ttf"),
    ),
    (
        "GeistMono-Italic.ttf",
        include_bytes!("../../../assets/fonts/GeistMono-Italic.ttf"),
    ),
    (
        "GeistMono-BoldItalic.ttf",
        include_bytes!("../../../assets/fonts/GeistMono-BoldItalic.ttf"),
    ),
    (
        "SymbolsNerdFontMono-Regular.ttf",
        include_bytes!("../../../assets/fonts/SymbolsNerdFontMono-Regular.ttf"),
    ),
    // Noto Color Emoji's CBDT build, renamed so an installed COLRv1 one (which GPUI can't draw) never wins. macOS
    // can't read CBDT and uses its own emoji.
    (
        "ScuteEmoji.ttf",
        include_bytes!("../../../assets/fonts/ScuteEmoji.ttf"),
    ),
];

/// Adds the bundled type to the app's text system.
pub fn fonts(cx: &mut App) {
    // One at a time: a font this system can't read (the CBDT emoji on macOS) must not take the others with it.
    for (name, font) in FONTS {
        if let Err(e) = cx
            .text_system()
            .add_fonts(vec![std::borrow::Cow::Borrowed(*font)])
        {
            log::warn!("bundled font {name}: {e:#}");
        }
    }
}

pub fn open(cx: &mut App) {
    fonts(cx);
    parallax_system::init(cx);
    // The prompt marks a shell Scute doesn't start (Rex's) sources from the owner's .zshrc.
    install_zsh();
    if let Err(e) = parallax_notifications::listen(cx) {
        log::info!("notifications: {e}");
    }
    // A notification clicked or answered: every window looks for the tab it came from.
    parallax::on_app_opened(cx, |opened, cx| {
        cx.set_global(Opened(opened.page, opened.payload));
    });
    match live::start(cx) {
        Ok(()) => {
            crate::card::follow(cx);
            crate::update::follow(cx);
            crate::chrome::menus(cx);
            let restore = live::design(cx).ui.restore.clone();
            let mut state = State::load();
            if !restore.tabs {
                state.tabs.clear();
            }
            if !restore.window {
                (state.window, state.maximized) = (None, false);
            }
            window_for(state, None, cx)
        }
        Err(e) => log::error!("the bundled design doesn't parse: {e}"),
    }
    cx.activate(true);
}

/// The page and reply of the notification last opened, for the window that has its tab.
#[derive(Default)]
struct Opened(Option<String>, Option<String>);
impl parallax::gpui::Global for Opened {}

/// Opens one more Scute window, as `state` had it (empty: one tab at the default size).
/// A new window on `state`, or holding `tab` alone (moved from another window, its sessions running on).
fn window_for(state: State, tab: Option<Tab>, cx: &mut App) {
    // The chrome as the display it opens on sizes it. Its density is known only once the window is open: one device
    // pixel per px until then (`Scute::render` sizes it again for the real one).
    let screen = Screen {
        scale: 1.,
        width: cx
            .primary_display()
            .map(|d| f32::from(d.bounds().size.width)),
    };
    let ui = sized(&live::design(cx).ui, screen).ui;
    let w = &ui.window;
    let background = see_through(w);
    let [width, height] = state.window.unwrap_or([w.width, w.height]);
    // `centered` keeps a restored or default size inside the display's visible bounds: never larger than the screen.
    let bounds = Bounds::centered(None, size(px(width), px(height)), cx);
    let [least_w, least_h] = w.least.map(|n| px(n * ui.grid));
    let options = WindowOptions {
        window_bounds: Some(match state.maximized {
            true => WindowBounds::Maximized(bounds),
            false => WindowBounds::Windowed(bounds),
        }),
        window_min_size: Some(size(least_w, least_h)),
        window_background: background,
        app_id: Some("cc.skink.Scute".into()),
        ..Default::default()
    };
    // This system's frame, the traffic lights where the bar leaves them room.
    let options = crate::chrome::options(options, &ui.window.lights, &ui.bar);
    let opened = cx.open_window(options, move |window, cx| {
        let app = cx.new(|cx| Scute::with(state, tab, window, cx));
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
fn see_through(w: &scute_config::WindowUi) -> WindowBackgroundAppearance {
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

/// The chords a terminal leaves to the window. The typing table's keys (Enter, Escape, Backspace, the arrows) work
/// only while a menu or a field is open, so they are always the program's.
fn grid_chords(chords: &[(String, Chord)]) -> Rc<Vec<(String, Chord)>> {
    let typing = |name: &str| TYPING.iter().any(|(t, _)| *t == name);
    Rc::new(chords.iter().filter(|(n, _)| !typing(n)).cloned().collect())
}

/// The theme after this one, in every window, and kept.
fn next_theme(cx: &mut App) {
    let d = live::design(cx);
    let at = d.themes.iter().position(|t| t.name == d.ui.theme);
    let Some(next) = (d.themes)
        .get(at.map_or(0, |i| i + 1) % d.themes.len().max(1))
        .map(|t| t.name.clone())
    else {
        return;
    };
    if let Err(e) = live::set(cx, "ui/theme", next.into()) {
        log::warn!("theme: {e}");
    }
}

impl Scute {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::with(State::default(), None, window, cx)
    }

    /// A window with `state`'s tabs, rail and folders (one new tab when it has none).
    fn with(state: State, tab: Option<Tab>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let look = Look::new(live::design(cx), Screen::of(window, cx));
        look.apply(cx);
        let side = look.ui.tabs.side;
        let shown = wallpaper::shown(&look.ui.wallpaper);
        let picture = !matches!(shown, wallpaper::Shown::Field | wallpaper::Shown::Broken(_));
        let (frame_source, rail_w) = (look.frame_shader(picture), look.g(look.ui.tabs.rail));
        // Only a registered source counts as current, or a failed registration is never retried.
        let frame_shader = cx
            .register_material_shader(&frame_source)
            .inspect_err(|e| log::warn!("frame shader: {e}"))
            .ok();
        let frame_source = if frame_shader.is_some() {
            frame_source
        } else {
            String::new()
        };
        // A tight window starts with the side rail shut, so the terminal keeps its room.
        let viewport = window.viewport_size().map(f32::from);
        let tabs_open = match room(viewport, look.ui.grid, &look.ui.fit).0 {
            Room::Tight => false,
            Room::Regular | Room::Wide => true,
        };
        let mut this = Self {
            chords: chords(&look),
            look,
            tabs: Vec::new(),
            active: 0,
            side,
            tabs_open,
            rail_w: state.rail.map_or(rail_w, px),
            app_icons: HashMap::new(),
            drag: None,
            over: Over::None,
            next_tab: 0,
            closed: Vec::new(),
            folders: state.folders.clone(),
            spots: Rc::new(RefCell::new(HashMap::new())),
            states: HashMap::new(),
            title: String::new(),
            recent: Vec::new(),
            rex: Vec::new(),
            launch: None,
            host_sessions: HashMap::new(),
            followed: HashMap::new(),
            frame_shader,
            frame_source,
            wallpaper: shown,
            film: None,
            _tick: None,
            seen: Rc::new(Cell::new([[0.; 4]; 3])),
            _activation: None,
            resizing: None,
            _bounds: None,
            _design: cx.observe_global_in::<Live>(window, Self::wear),
            settings: None,
            served_rex: HashSet::new(),
            toast: crate::toast::Toast::Quiet,
        };
        // A word said anywhere in the app shows in the window in front, and goes by itself.
        cx.observe_global_in::<crate::toast::Said>(window, |s, window, cx| {
            if window.is_window_active() {
                s.show_said(cx);
            }
        })
        .detach();
        // A Rex terminal takes its size from the client that owns it, and another window (or device) on the same
        // session may have taken it: coming to the front takes it back.
        this._activation = Some(cx.observe_window_activation(window, |s, window, cx| {
            if window.is_window_active() {
                s.claim(cx);
                // A word said while another app was in front shows now, not never.
                s.show_said(cx);
            }
        }));
        this._bounds = Some(cx.observe_window_bounds(window, |s, window, cx| {
            let rest = std::time::Duration::from_secs_f32(s.look.ui.motion.moving / 1000.);
            s.resizing = Some(cx.spawn_in(window, async move |this, cx| {
                cx.background_executor().timer(rest).await;
                let _ = this.update_in(cx, |s, window, cx| {
                    s.resizing = None;
                    s.save(window, cx);
                    cx.notify()
                });
            }));
        }));
        this.play(window, cx);
        // The film's newest frame goes on show at its pace while the window is in front; behind others nobody takes
        // frames and ffmpeg waits.
        cx.spawn_in(window, async move |this, cx| {
            loop {
                let fps = this.update_in(cx, |s, window, cx| {
                    if let Some((player, on_show)) = &mut s.film
                        && window.is_window_active()
                        && let Some(next) = player.next()
                    {
                        if let Some(old) = on_show.replace(next) {
                            let _ = window.drop_image(old);
                        }
                        cx.notify()
                    }
                    s.look.ui.wallpaper.fps.max(1.)
                });
                let Ok(fps) = fps else { break };
                cx.background_executor()
                    .timer(std::time::Duration::from_secs_f32(1. / fps))
                    .await;
            }
        })
        .detach();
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
        // Closing the window asks first when a program runs; either way the tabs are kept for the next start.
        let me = cx.entity().downgrade();
        window.on_window_should_close(cx, move |window, cx| {
            me.update(cx, |s, cx| {
                if s.asks(Shut::Window, cx) {
                    s.open(Over::Quit(window.mouse_position()), window, cx);
                    return false;
                }
                s.save(window, cx);
                true
            })
            .unwrap_or(true)
        });
        cx.observe_global_in::<Opened>(window, |s, window, cx| {
            let Opened(page, reply) = cx.global::<Opened>();
            let (page, reply) = (page.clone().unwrap_or_default(), reply.clone());
            s.opened(&page, reply.as_deref(), window, cx);
        })
        .detach();
        let moved = tab.is_some();
        if let Some(tab) = tab {
            for p in tab.root.panes() {
                this.wire(&p, window, cx);
            }
            // Its number comes with it; the next tab's is past it.
            this.next_tab = tab.id;
            this.tabs.push(tab);
        }
        for saved in state.tabs.iter().filter(|_| !moved) {
            this.open_saved(saved, window, cx);
        }
        let launch = crate::args::launch();
        if moved {
            this.select(0, window, cx);
        } else if launch.folder.is_some() || !launch.command.is_empty() {
            this.launch = Some(launch);
            this.new_tab(None, window, cx);
        } else if this.tabs.is_empty() {
            this.new_tab(None, window, cx);
        } else {
            this.select(state.active, window, cx);
        }
        // No shell could be opened at all (the log says why): a window with nothing to show goes.
        if this.tabs.is_empty() {
            window.remove_window();
        }
        this.serve_rex(window, cx, None);
        cx.spawn_in(window, async move |this, cx| {
            loop {
                let Ok(every) = this.update(cx, |s, _| s.look.ui.restore.every) else {
                    return;
                };
                let every = std::time::Duration::from_millis(every.max(500));
                cx.background_executor().timer(every).await;
                let _ = this.update_in(cx, |s, window, cx| {
                    if window.is_window_active() {
                        s.save(window, cx);
                    }
                });
            }
        })
        .detach();
        if state.greet {
            this.settings(Open::Welcome, window, cx);
        }
        this
    }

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
    ) -> Option<Entity<TermPane>> {
        let (socket, label, on) = match at {
            None => (
                default_socket(),
                "scute".to_owned(),
                On::Fresh {
                    cwd: folder.clone(),
                },
            ),
            Some((socket, name, block)) => {
                (Some(socket), name, block.map_or(On::Focused, On::Block))
            }
        };
        let tuning = self.tuning();
        // What the command line asked for runs on this machine, never in a session already doing something.
        let pane = match self.launch.take() {
            Some(l) => scute_session::open(
                &scute_session::Backend::Local {
                    command: l.command,
                    cwd: l.folder.or(folder),
                },
                80,
                24,
            ),
            None => open_best(socket, folder, &label, on, &tuning, 80, 24),
        };
        let pane = pane.inspect_err(|e| log::error!("no session: {e}")).ok()?;
        Some(self.show(pane, window, cx))
    }

    /// The shell still running in Rex that a saved pane was on, if it is.
    pub(super) fn running(&self, session: &str, block: &str) -> Option<scute_session::Pane> {
        let backend = scute_session::Backend::Rex {
            socket: default_socket().filter(|s| s.exists())?,
            label: session.to_owned(),
            on: On::Block(block.to_owned()),
            tuning: self.tuning(),
        };
        scute_session::open(&backend, 80, 24)
            .inspect_err(|e| log::info!("not restored: {e}"))
            .ok()
    }

    pub(super) fn show(
        &mut self,
        pane: scute_session::Pane,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<TermPane> {
        let (look, chords) = (self.look.clone(), grid_chords(&self.chords));
        let pane = cx.new(|cx| TermPane::new(pane, look, chords, cx));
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
                s.heard(&pane, window, cx);
                cx.notify()
            }
        })
        .detach();
        cx.subscribe_in(pane, window, move |s, from, ev: &PaneEvent, window, cx| {
            if !held(s, from.entity_id()) {
                return;
            }
            match ev {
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
            return Self::tell_rex(async move { r.new_window(here.as_deref()).await }, cx);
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
        self.remember(i, cx);
        let gone = self.tabs.remove(i);
        // What was open about this tab goes with it.
        let about = match &self.over {
            Over::Tab(id)
            | Over::Rename { tab: id, .. }
            | Over::Confirm(Shut::Tab(id) | Shut::Others(id)) => Some(*id),
            Over::None
            | Over::Palette { .. }
            | Over::Activity { .. }
            | Over::Sessions { .. }
            | Over::Commands
            | Over::Confirm(Shut::Window)
            | Over::Quit(_)
            | Over::Prompt { .. } => None,
        };
        if about == Some(gone.id) {
            self.over = Over::None;
        }
        let dying = gone.root.panes();
        let ends = self.look.ui.tabs.end_programs;
        let dying: Vec<_> = (dying.iter().filter(|_| ends))
            .map(|p| p.read(cx).kill())
            .collect();
        if self.tabs.is_empty() {
            // The app may quit with its last window: its shells go first.
            for gone in dying {
                let _ = gone.recv_timeout(std::time::Duration::from_secs(1));
            }
            self.save(window, cx);
            window.remove_window();
            return;
        }
        Self::tell_ended(dying, cx);
        // The tab being looked at stays the one looked at, and an open menu keeps the typing.
        if i == self.active {
            self.select(i.min(self.tabs.len() - 1), window, cx);
        } else {
            // A tab that wasn't on show closed: the one on show stays, with the keys and the settings where they
            // were.
            self.active -= usize::from(i < self.active);
            cx.notify();
        }
        self.focus_asking(window, cx);
    }

    fn select(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.tabs.is_empty() {
            return;
        }
        self.active = i % self.tabs.len();
        // Going to a tab shows it: the settings were over it. A split's gap being dragged was the old tab's.
        self.settings = None;
        self.drag = None;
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
            p.update(cx, |p, cx| p.claim(cx));
        }
    }

    fn focus_pane(&mut self, pane: Entity<TermPane>, window: &mut Window, cx: &mut Context<Self>) {
        let focus = pane.read(cx).focus.clone();
        if let Some(t) = self.tabs.get_mut(self.active) {
            t.focused = pane;
        }
        window.focus(&focus, cx);
        // Kept as it goes, so a crash or a killed app loses no tab or split.
        self.save(window, cx);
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
        let here = self.here(window, cx);
        if let Some(r) = self.followed_remote(window, cx) {
            let across = axis == Axis::Across;
            return Self::tell_rex(async move { r.split(across, here.as_deref()).await }, cx);
        }
        let Some(at) = self.focused(window, cx) else {
            return;
        };
        // A split of a Rex shell is in its session, not a session of its own.
        let beside = at.read(cx).remote().cloned().map(|r| {
            let place = at.read(cx).place().to_owned();
            r.split_pane(
                axis == Axis::Across,
                here.as_deref(),
                &place,
                &self.tuning(),
            )
        });
        let new = match beside {
            Some(Ok(pane)) => Some(self.show(pane, window, cx)),
            Some(Err(e)) => {
                log::error!("no split: {e}");
                None
            }
            None => self.open_pane(None, here, window, cx),
        };
        let Some(new) = new else {
            return;
        };
        if let Some(t) = self.tabs.get_mut(self.active) {
            t.root.split(at.entity_id(), axis, new.clone());
            t.zoomed = false;
        }
        self.focus_pane(new, window, cx);
    }

    /// The focused pane's Rex block when its session is followed whole: tabs, splits and closes there go to Rex,
    /// and come back as its view changes, so the session is the same wherever it is opened next.
    fn followed_remote(&self, window: &Window, cx: &App) -> Option<scute_session::Remote> {
        let r = self.focused(window, cx)?.read(cx).remote()?.clone();
        self.followed.contains_key(&r.at.session).then_some(r)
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
                        Ok(scute_session::Killed::Closed | scute_session::Killed::AlreadyGone)
                        | Err(_) => None,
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
        if let Some(r) = self.followed_remote(window, cx) {
            let (told, ends) = std::sync::mpsc::channel();
            cx.background_executor()
                .spawn(async move {
                    let _ = told.send(r.kill().await);
                })
                .detach();
            return Self::tell_ended(vec![ends], cx);
        }
        if let Some(at) = self.focused(window, cx) {
            self.drop_pane(&at, window, cx);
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
        if self.look.ui.tabs.end_programs {
            let ends = pane.read(cx).kill();
            Self::tell_ended(vec![ends], cx);
        }
        t.zoomed = false;
        if t.focused == *pane
            && let Some(next) = t.root.panes().into_iter().next()
        {
            t.focused = next.clone();
            if i == self.active {
                self.focus_pane(next, window, cx);
            }
        }
        cx.notify()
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
    /// Starts, keeps or ends the film under the frame to match the wallpaper; reduce motion shows its still.
    fn play(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let reduce = cx.theme().motion.reduce_motion.resolve(cx.reduce_motion());
        let want = match &self.wallpaper {
            wallpaper::Shown::Film(file, _, still) if !reduce => Some((file.clone(), *still)),
            _ => None,
        };
        if want.as_ref().map(|(f, _)| f) == self.film.as_ref().map(|(p, _)| &p.file) {
            return;
        }
        if let Some((_, Some(old))) = self.film.take() {
            let _ = window.drop_image(old);
        }
        let w = &self.look.ui.wallpaper;
        self.film = want
            .and_then(|(file, still)| {
                let player = wallpaper::Player::start(&file, still, w);
                player.inspect_err(|e| log::warn!("wallpaper: {e}")).ok()
            })
            .map(|p| (p, None));
    }

    /// Shows the last word said anywhere, unless this window already shows that very saying.
    fn show_said(&mut self, cx: &mut Context<Self>) {
        // Nothing said yet means no `Said` at all: the window may come to the front before the first word.
        let Some(crate::toast::Said(said, word)) = cx.try_global::<crate::toast::Said>() else {
            return;
        };
        let (said, word) = (*said, word.clone());
        if said == 0
            || matches!(&self.toast, crate::toast::Toast::Saying { said: shown, .. } if *shown == said)
        {
            return;
        }
        let wait = std::time::Duration::from_millis(self.look.ui.toast.ms);
        let timer = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            let _ = this.update(cx, |s, cx| s.toasted(crate::toast::Event::Over(said), cx));
        });
        self.toast = std::mem::replace(&mut self.toast, crate::toast::Toast::Quiet)
            .next(crate::toast::Event::Say { said, word, timer });
        cx.notify();
    }

    /// The one place the toast changes.
    fn toasted(&mut self, ev: crate::toast::Event<Task<()>>, cx: &mut Context<Self>) {
        let toast = std::mem::replace(&mut self.toast, crate::toast::Toast::Quiet);
        self.toast = toast.next(ev);
        cx.notify();
    }

    fn wear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let side = self.look.ui.tabs.side;
        self.look = Look::new(live::design(cx), Screen::of(window, cx));
        self.look.apply(cx);
        self.chords = chords(&self.look);
        window.set_background_appearance(see_through(&self.look.ui.window));
        self.wallpaper = wallpaper::shown(&self.look.ui.wallpaper);
        let picture = !matches!(
            self.wallpaper,
            wallpaper::Shown::Field | wallpaper::Shown::Broken(_)
        );
        self.play(window, cx);
        let source = self.look.frame_shader(picture);
        if source != self.frame_source {
            match cx.register_material_shader(&source) {
                Ok(id) => {
                    self.frame_shader = Some(id);
                    self.frame_source = source;
                }
                Err(e) => log::warn!("frame shader: {e}"),
            }
        }
        if self.look.ui.tabs.side != side {
            self.side = self.look.ui.tabs.side;
            // A rail moved to a new side starts as a fresh window's would: open, room permitting.
            let viewport = window.viewport_size().map(f32::from);
            self.tabs_open = matches!(
                room(viewport, self.look.ui.grid, &self.look.ui.fit).0,
                Room::Regular | Room::Wide
            );
        }
        for p in self.tabs.iter().flat_map(|t| t.root.panes()) {
            let (look, chords) = (self.look.clone(), grid_chords(&self.chords));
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

    /// Ends the session `id` and everything in it; its tabs close as Rex says it is gone (`PaneEvent::Ended`).
    fn end_session(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let link = (self.tabs.iter().flat_map(|t| t.root.panes()))
            .find_map(|p| p.read(cx).remote().map(|r| r.link.clone()));
        let Some(link) = link else {
            return;
        };
        self.rex.retain(|x| x.id != id);
        // Ending what the last tab shows leaves a new session behind it, not a closed window.
        let on_it = |t: &Tab| {
            (t.root.panes().iter())
                .any(|p| (p.read(cx).remote()).is_some_and(|r| r.at.session == id))
        };
        if self.tabs.iter().all(on_it) {
            let at = self.server(cx).map(|k| (k, String::new(), None));
            self.tab_in(at, None, window, cx);
        }
        Self::tell_rex(
            async move {
                link.attach(&id).await?;
                link.end(&id).await
            },
            cx,
        );
        self.focus_asking(window, cx);
        cx.notify()
    }

    /// After a rename the sessions menu filters again, keeping the new name: Rex is still hearing of it.
    fn renamed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rows = self.rex.clone();
        self.ask(Ask::Filter, "", window, cx);
        self.rex = rows;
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

    /// The menu on show, as its rows and its hanging need it; a tab's menu whose tab is gone shows nothing.
    fn menu(&self) -> Option<Menu> {
        match &self.over {
            Over::None | Over::Palette { .. } | Over::Rename { .. } => None,
            Over::Activity { .. } => Some(Menu::Activity),
            Over::Sessions { .. } => Some(Menu::Sessions),
            Over::Commands => Some(Menu::Commands),
            Over::Tab(id) => self.at(*id).map(|_| Menu::Tab(*id)),
            Over::Confirm(shut) => Some(Menu::Confirm(*shut)),
            Over::Quit(_) => Some(Menu::Confirm(Shut::Window)),
            Over::Prompt { .. } => Some(Menu::Prompt),
        }
    }

    /// The one way what is open over the window changes. What was open leaves properly: a Rex question not answered
    /// is answered "cancelled", a field goes with its state. The keys go to the new state's field when it has one,
    /// else back to the terminal (the palette, a name and the filter are typed through the window, `typed`).
    fn open(&mut self, over: Over, window: &mut Window, cx: &mut Context<Self>) {
        self.answer(serde_json::json!({ "cancelled": true }), cx);
        self.settings = None;
        self.over = over;
        match &self.over {
            Over::Sessions { field, .. }
            | Over::Prompt {
                field: Some((field, _)),
                ..
            } => window.focus(&field.read(cx).focus.clone(), cx),
            Over::None
            | Over::Palette { .. }
            | Over::Rename { .. }
            | Over::Activity { .. }
            | Over::Commands
            | Over::Tab(_)
            | Over::Confirm(_)
            | Over::Quit(_)
            | Over::Prompt { field: None, .. } => self.refocus(window, cx),
        }
        cx.notify()
    }

    /// Why the sessions menu's last try failed, shown in it while it is open.
    fn fail(&mut self, why: Option<String>) {
        if let Over::Sessions { error, .. } = &mut self.over {
            *error = why;
        }
    }

    /// Names tab `i` in its place.
    fn rename(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(t) = self.tabs.iter().find(|t| t.id == id) {
            let (tab, text) = (t.id, self.tab_name(t, cx));
            self.open(Over::Rename { tab, text }, window, cx)
        }
    }

    fn act(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        match ACTIONS.iter().find(|(n, ..)| *n == name) {
            Some((.., run)) => run(self, window, cx),
            None => log::warn!("no action is called {name}"),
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
                    lit: false,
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
                let w = &self.look.ui.rex.words;
                let open = &self.open_sessions(cx);
                let Over::Sessions {
                    ask: asking,
                    field: typed,
                    error,
                    held: holding,
                    ..
                } = &self.over
                else {
                    return Vec::new();
                };
                let filter = match asking {
                    Ask::Filter => typed.read(cx).text().to_lowercase(),
                    Ask::AddHost | Ask::RenameSession(_) | Ask::RenameHost(_) => String::new(),
                };
                let shown = |label: &str| label.to_lowercase().contains(&filter);
                let field = matches!(asking, Ask::Filter | Ask::AddHost)
                    .then(|| Row::Field(typed.clone().into()));
                let error = error.clone().map(|e| Row::Head(e.into()));
                let row = |label: &str, on: bool, keys: String, pick: Pick| Row::Item {
                    icon: SharedString::default(),
                    label: label.to_owned().into(),
                    keys,
                    on,
                    lit: false,
                    pick,
                };
                // The small menu of the row a chevron or a right click opened it from.
                let small = |of: Held, last: Row<Pick>| {
                    (holding.clone().filter(|(h, _)| *h == of)).map(|(_, at)| {
                        let rename = row(&w.rename_row, false, String::new(), Pick::RenameHeld);
                        (vec![rename, Row::Red(Box::new(last))], at)
                    })
                };
                // A name is edited where it stands.
                let renaming =
                    |ask: &Ask| (asking == ask).then(|| Row::Field(typed.clone().into()));
                let sessions = (self.rex.iter().enumerate())
                    .filter(|(_, x)| shown(&x.label))
                    .map(|(i, x)| {
                        if let Some(field) = renaming(&Ask::RenameSession(x.id.clone())) {
                            return field;
                        }
                        let keys = caps(&self.chords, &format!("session{}", i + 1)).join(" ");
                        let of = Held::Session(x.id.clone());
                        let end = row(&w.end, false, String::new(), Pick::EndSession(x.id.clone()));
                        Row::With(
                            Box::new(row(
                                &x.label,
                                open.contains(&x.id),
                                keys,
                                Pick::Session(x.id.clone()),
                            )),
                            Tail {
                                more: Some(Pick::Hold(of.clone())),
                                open: small(of, end),
                                kill: Some((
                                    format!("{} {}", w.end, x.label).into(),
                                    Pick::EndSession(x.id.clone()),
                                )),
                            },
                        )
                    });
                let hosts = self
                    .look
                    .ui
                    .rex
                    .hosts
                    .iter()
                    .enumerate()
                    .flat_map(|(h, host)| {
                        let list = self.host_sessions.get(&h);
                        let reaching = matches!(list, Some(None))
                            .then(|| Row::Head(w.reaching.clone().into()));
                        let theirs = list.cloned().flatten().unwrap_or_default();
                        let of = Held::Host(h);
                        let remove = row(&w.remove, false, String::new(), Pick::RemoveHost(h));
                        let named = renaming(&Ask::RenameHost(h)).unwrap_or_else(|| {
                            Row::With(
                                Box::new(row(
                                    &host.label,
                                    false,
                                    String::new(),
                                    Pick::Hold(of.clone()),
                                )),
                                Tail {
                                    more: Some(Pick::Hold(of.clone())),
                                    open: small(of, remove),
                                    kill: None,
                                },
                            )
                        });
                        std::iter::once(named)
                            .chain(reaching)
                            .chain(
                                (theirs.into_iter().enumerate())
                                    .filter(|(_, x)| shown(&x.label))
                                    .map(move |(_, x)| {
                                        row(
                                            &x.label,
                                            open.contains(&x.id),
                                            String::new(),
                                            Pick::Host(h, Some(x.id.clone())),
                                        )
                                    }),
                            )
                            .chain([row(&w.new_here, false, String::new(), Pick::Host(h, None))])
                            .collect::<Vec<_>>()
                    });
                // Without Rex here: start it when it is installed, else say sessions run here.
                let missing =
                    (!on_rex && self.server(cx).is_none()).then(|| match rex_installed() {
                        true => row(&w.start, false, String::new(), Pick::StartRex),
                        false => Row::Head(w.missing.clone().into()),
                    });
                field
                    .into_iter()
                    .chain(error)
                    .chain([Row::Head(head.clone().into())])
                    .chain(sessions)
                    .chain(hosts)
                    .chain([Row::Line])
                    .chain(["newSession", "addHost"].into_iter().filter_map(&item))
                    .chain(missing)
                    .chain([Row::Line])
                    .chain(m.sessions.iter().map(String::as_str).filter_map(&item))
                    .chain([Row::Line])
                    .chain(m.places.iter().map(|place| Row::Item {
                        icon: SharedString::default(),
                        label: place.label.clone().into(),
                        keys: String::new(),
                        on: self.side == place.side,
                        lit: false,
                        pick: Pick::Place(place.side),
                    }))
                    .collect()
            }
            Menu::Activity => {
                let state_of = |t: &Tab| state_of(t.focused.read(cx)).to_owned();
                let Over::Activity { query } = &self.over else {
                    return Vec::new();
                };
                let query = query.clone();
                let a = &self.look.ui.activity;
                let filter = Row::Typed {
                    icon: "filter".into(),
                    text: query.clone().into(),
                    placeholder: a.filter.clone().into(),
                    caret: px(self.look.ui.palette.caret),
                };
                let rows = programs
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
                            .filter(|(_, t)| {
                                crate::palette::score(&query, &self.tab_name(t, cx)).is_some()
                            })
                            .flat_map(|(i, t)| {
                                let (name, tid) = (self.tab_name(t, cx), t.id);
                                // A waiting agent's choices, under its tab: picking one answers it.
                                let answers = self.choices(i, cx).into_iter().enumerate().map(
                                    move |(c, (keys, label))| Row::Item {
                                        icon: "chevron-right".into(),
                                        label: label.into(),
                                        keys,
                                        on: false,
                                        lit: false,
                                        pick: Pick::Answer(tid, c),
                                    },
                                );
                                let blocked = state == "blocked" && self.look.ui.tabs.answer_here;
                                let close = format!("{} {name}", self.look.ui.rex.words.end);
                                std::iter::once(Row::With(
                                    Box::new(Row::Item {
                                        icon: glyph(programs, &t.focused.read(cx).program()),
                                        label: name.into(),
                                        keys: self.ago(i),
                                        on: i == self.active,
                                        lit: false,
                                        pick: Pick::Tab(t.id),
                                    }),
                                    Tail {
                                        more: None,
                                        open: None,
                                        kill: Some((close.into(), Pick::CloseHere(tid))),
                                    },
                                ))
                                .chain(answers.filter(move |_| blocked))
                            })
                            .collect();
                        let head = (!tabs.is_empty()).then(|| Row::Head(label.to_owned().into()));
                        head.into_iter().chain(tabs)
                    })
                    .collect::<Vec<_>>();
                // The line parts the tabs from the filter; with no tab left it would stand alone.
                let line = (!rows.is_empty()).then_some(Row::Line);
                rows.into_iter().chain(line).chain([filter]).collect()
            }
            Menu::Commands => m
                .commands
                .iter()
                .map(String::as_str)
                .filter_map(&item)
                .collect(),
            Menu::Tab(id) => {
                // The tab's own rows wear their actions' words and icons, and act on this tab.
                let on_tab = |name: &'static str, pick: Pick| {
                    item(name).map(|row| match row {
                        Row::Item {
                            icon, label, keys, ..
                        } => Row::Item {
                            icon,
                            label,
                            keys,
                            on: false,
                            lit: false,
                            pick,
                        },
                        other => other,
                    })
                };
                [
                    on_tab("renameTab", Pick::Rename(id)),
                    on_tab("duplicateTab", Pick::Duplicate(id)),
                    Some(Row::Line),
                    on_tab("closeTab", Pick::Shut(Shut::Tab(id), true)),
                    on_tab("closeOthers", Pick::Shut(Shut::Others(id), true)),
                ]
                .into_iter()
                .flatten()
                .collect()
            }
            Menu::Confirm(shut) => {
                let t = &self.look.ui.tabs;
                let running = match shut {
                    Shut::Tab(id) => {
                        (self.at(id).and_then(|i| self.tabs.get(i))).map(|t| self.tab_name(t, cx))
                    }
                    Shut::Others(_) | Shut::Window => self
                        .tabs
                        .iter()
                        .find(|t| programs.of(&t.focused.read(cx).program()) != &programs.shell)
                        .map(|t| self.tab_name(t, cx)),
                };
                vec![
                    Row::Head(t.ask.replace("{}", &running.unwrap_or_default()).into()),
                    Row::Item {
                        icon: "x".into(),
                        label: t.close_anyway.clone().into(),
                        keys: String::new(),
                        on: false,
                        lit: false,
                        pick: Pick::Shut(shut, false),
                    },
                    Row::Item {
                        icon: SharedString::default(),
                        label: t.keep.clone().into(),
                        keys: String::new(),
                        on: false,
                        lit: false,
                        pick: Pick::Keep,
                    },
                ]
            }
            Menu::Prompt => {
                let Over::Prompt {
                    asks: p,
                    field: typed,
                    ..
                } = &self.over
                else {
                    return Vec::new();
                };
                let text = |v: &serde_json::Value| v.as_str().unwrap_or_default().to_owned();
                let items = p["items"].as_array().cloned().unwrap_or_default();
                let rows = items.into_iter().enumerate().map(|(i, it)| Row::Item {
                    icon: PROMPT_ICONS
                        .into_iter()
                        .find(|n| it["icon"] == *n)
                        .unwrap_or("")
                        .into(),
                    label: text(&it["title"]).into(),
                    keys: text(&it["detail"]),
                    on: false,
                    lit: false,
                    pick: Pick::Reply(i),
                });
                let field = typed.as_ref().map(|(f, _)| Row::Field(f.clone().into()));
                [Row::Head(text(&p["title"]).into())]
                    .into_iter()
                    .chain(field)
                    .chain(rows)
                    .collect()
            }
        }
    }

    /// Answers Rex's question on show, if one is: `{"ids": [...]}`, or `{"cancelled": true}` when it is closed.
    fn answer(&mut self, result: serde_json::Value, cx: &mut Context<Self>) {
        match std::mem::replace(&mut self.over, Over::None) {
            Over::Prompt { link, call, .. } => cx
                .background_executor()
                .spawn(async move {
                    if let Err(e) = link.reply(&call, Ok(result)).await {
                        log::warn!("Rex prompt: {e}");
                    }
                })
                .detach(),
            other @ (Over::None
            | Over::Palette { .. }
            | Over::Rename { .. }
            | Over::Activity { .. }
            | Over::Sessions { .. }
            | Over::Commands
            | Over::Tab(_)
            | Over::Confirm(_)
            | Over::Quit(_)) => self.over = other,
        }
    }

    fn pick(&mut self, pick: Pick, window: &mut Window, cx: &mut Context<Self>) {
        // An action run from the palette comes up first next time, after `palette.first`.
        if let (Over::Palette { .. }, Pick::Act(name)) = (&self.over, &pick) {
            self.recent.retain(|n| n != name);
            self.recent.insert(0, name);
        }
        // The small menu shuts with any pick; what it was about is kept for the pick that needs it.
        let held = match &mut self.over {
            Over::Sessions { held, .. } => held.take().map(|(h, _)| h),
            Over::None
            | Over::Palette { .. }
            | Over::Rename { .. }
            | Over::Activity { .. }
            | Over::Commands
            | Over::Tab(_)
            | Over::Confirm(_)
            | Over::Quit(_)
            | Over::Prompt { .. } => None,
        };
        // What a menu does to its own rows leaves it open, for the next one.
        match pick {
            // The same press in the same place shuts the small menu again.
            Pick::Hold(h) => {
                let g = self.look.ui.grid * self.look.ui.menu.end;
                let beside = point(px(g * 0.75), px(-g * 0.5));
                if let Over::Sessions { held: holding, .. } = &mut self.over {
                    *holding =
                        (held.as_ref() != Some(&h)).then(|| (h, window.mouse_position() + beside));
                }
                return cx.notify();
            }
            Pick::EndSession(id) => {
                if self.rex.iter().any(|x| x.id == id) {
                    self.end_session(id, window, cx);
                }
                return;
            }
            Pick::CloseHere(id) => {
                if let Some(i) = self.at(id) {
                    self.close_tab(i, window, cx);
                }
                return cx.notify();
            }
            Pick::RemoveHost(h) => {
                let mut hosts = self.look.ui.rex.hosts.clone();
                if h < hosts.len() {
                    hosts.remove(h);
                    let v = serde_json::to_value(hosts).unwrap_or_default();
                    let failed = live::set(cx, "ui/rex/hosts", v).err();
                    self.host_sessions.clear();
                    self.ask(Ask::Filter, "", window, cx);
                    self.fail(failed);
                }
                return;
            }
            // An answer to Rex's question goes before the menu shuts, which would answer "cancelled".
            Pick::Reply(i) => {
                let id = match &self.over {
                    Over::Prompt { asks, .. } => asks["items"][i]["id"].clone(),
                    Over::None
                    | Over::Palette { .. }
                    | Over::Rename { .. }
                    | Over::Activity { .. }
                    | Over::Sessions { .. }
                    | Over::Commands
                    | Over::Tab(_)
                    | Over::Confirm(_)
                    | Over::Quit(_) => return,
                };
                self.answer(serde_json::json!({ "ids": [id] }), cx);
            }
            Pick::Act(_)
            | Pick::Place(_)
            | Pick::Tab(_)
            | Pick::Keep
            | Pick::Theme(_)
            | Pick::Type(_)
            | Pick::Folder(_)
            | Pick::Rename(_)
            | Pick::Duplicate(_)
            | Pick::Shut(..)
            | Pick::Answer(..)
            | Pick::Cd(_)
            | Pick::Session(_)
            | Pick::Host(..)
            | Pick::StartRex
            | Pick::RenameHeld => {}
        }
        self.open(Over::None, window, cx);
        match pick {
            Pick::Hold(_)
            | Pick::EndSession(_)
            | Pick::CloseHere(_)
            | Pick::RemoveHost(_)
            | Pick::Reply(_) => {}
            Pick::RenameHeld => match held {
                Some(Held::Session(id)) => {
                    if let Some(x) = self.rex.iter().find(|x| x.id == id).cloned() {
                        self.ask(Ask::RenameSession(x.id), &x.label, window, cx)
                    }
                }
                Some(Held::Host(h)) => {
                    let label = self.look.ui.rex.hosts.get(h).map(|x| x.label.clone());
                    self.ask(Ask::RenameHost(h), &label.unwrap_or_default(), window, cx)
                }
                None => {}
            },
            Pick::Act(name) => self.act(name, window, cx),
            Pick::Place(side) => {
                (self.side, self.tabs_open) = (side, true);
                cx.notify()
            }
            Pick::Tab(id) => {
                if let Some(i) = self.tabs.iter().position(|t| t.id == id) {
                    self.select(i, window, cx)
                }
            }
            Pick::Keep => {}
            Pick::Theme(i) => self.use_theme(i, cx),
            Pick::Type(i) => self.type_command(i, window, cx),
            Pick::Folder(i) => {
                let folder = self.folders.get(i).map(|f| crate::restore::real(f));
                self.tab_in(None, folder, window, cx)
            }
            Pick::Rename(id) => self.rename(id, window, cx),
            Pick::Duplicate(id) => self.duplicate(id, window, cx),
            Pick::Cd(i) => {
                let folder = self.known_folders(cx).into_iter().nth(i);
                if let Some(folder) = folder {
                    self.cd(&folder, window, cx)
                }
            }
            Pick::Shut(shut, ask) => self.shut(shut, ask, window, cx),
            Pick::Answer(id, c) => {
                let Some(i) = self.at(id) else {
                    return;
                };
                if let Some((keys, _)) = self.choices(i, cx).into_iter().nth(c)
                    && let Some(t) = self.tabs.get(i)
                {
                    t.focused.update(cx, |p, cx| p.put(&keys, cx));
                }
                self.select(i, window, cx)
            }
            Pick::Session(id) => {
                if !self.rex.iter().any(|s| s.id == id) {
                    return;
                }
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
            Pick::StartRex => {
                cx.spawn_in(window, async move |this, cx| {
                    let started = cx.background_executor().spawn(async { start_rex() }).await;
                    let _ = this.update_in(cx, |s, window, cx| match started {
                        Ok(()) => {
                            s.new_tab(s.server(cx).map(|k| (k, String::new(), None)), window, cx)
                        }
                        Err(e) => {
                            s.ask(Ask::Filter, "", window, cx);
                            s.fail(Some(e.to_string()))
                        }
                    });
                })
                .detach();
            }
            Pick::Host(h, which) => {
                let Some(host) = self.look.ui.rex.hosts.get(h).cloned() else {
                    return;
                };
                let name = which.unwrap_or_default();
                let wait = self.look.ui.rex.connect_ms;
                cx.spawn_in(window, async move |this, cx| {
                    let found = cx
                        .background_executor()
                        .spawn(async move { reach(&host.endpoint, wait) })
                        .await;
                    match found {
                        Ok(socket) => {
                            let at = Some((socket, name, None));
                            let _ = this.update_in(cx, |s, window, cx| s.new_tab(at, window, cx));
                        }
                        Err(e) => log::warn!("{}: {e}", host.label),
                    }
                })
                .detach();
            }
        }
    }

    /// Lets Rex drive this window: our actions as `scute.<name>` for its CLI and keymap, and `client.url.open`
    /// (`rex open`, and `$BROWSER` in Rex terminals): a web page opens in the browser, a file on the terminal's
    /// machine comes over through its block first; and Rex's questions: a pick of one item shows as a menu, the
    /// rest get `not_supported`, so other apps keep showing them.
    fn serve_rex(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        extra: Option<&Entity<TermPane>>,
    ) {
        const OPEN: &str = "client.url.open";
        // Every server this window shows a pane from, once each by socket: the pane being wired
        // counts too (it is not in a tab yet when `wire` calls this).
        let mut links: Vec<scute_session::Link> = Vec::new();
        let mut add = |link: &scute_session::Link| {
            if !links.iter().any(|l| l.socket() == link.socket()) {
                links.push(link.clone());
            }
        };
        if let Some(p) = extra
            && let Some(r) = p.read(cx).remote()
        {
            add(&r.link);
        }
        for pane in self.tabs.iter().flat_map(|t| t.root.panes()) {
            if let Some(r) = pane.read(cx).remote() {
                add(&r.link);
            }
        }
        for link in links
            .into_iter()
            .filter(|l| self.served_rex.insert(l.socket().to_owned()))
        {
            let socket = link.socket().to_owned();
            cx.spawn_in(window, async move |this, cx| {
                let names: Vec<(String, &str)> = (ACTIONS.iter())
                    .map(|(n, l, ..)| (format!("scute.{n}"), *l))
                    .chain([(OPEN.to_owned(), "Open")])
                    .collect();
                let declared: Vec<(&str, &str)> =
                    names.iter().map(|(n, l)| (n.as_str(), *l)).collect();
                // The server going away ends its notices; declaring again waits out `REDECLARE_MS` (a
                // declaration that works starts the table over). Past the table the socket is let go, so
                // the next pane wired to it serves it afresh.
                let mut waits = REDECLARE_MS.iter();
                'serve: loop {
                    match link.declare(&declared).await {
                        Ok(_) => waits = REDECLARE_MS.iter(),
                        Err(e) => log::warn!("Rex actions: {e}"),
                    }
                    let notices = link.notices();
                    while let Ok(n) = notices.recv().await {
                        let p = &n.payload;
                        let call = p["call_id"].as_str().unwrap_or_default().to_owned();
                        let asked = p["action"].as_str().unwrap_or_default();
                        let ours = (asked.strip_prefix("scute."))
                            .and_then(|a| ACTIONS.iter().find(|(name, ..)| *name == a));
                        let answer = match (n.name.as_str(), ours) {
                            ("client_perform_requested", Some((name, ..))) => {
                                let done =
                                    this.update_in(cx, |s, window, cx| s.act(name, window, cx));
                                if done.is_err() {
                                    break 'serve;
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
                                let local =
                                    match (url.strip_prefix("file://"), remote.ok().flatten()) {
                                        (Some(path), Some(remote)) => {
                                            let name = Path::new(path)
                                                .file_name()
                                                .map(|n| n.to_os_string());
                                            let to = std::env::temp_dir().join("scute-open");
                                            // As much as the cache may hold, as for a file shown in place.
                                            let most = this
                                                .update(cx, |s, _| s.look.ui.inlay.cache_bytes)
                                                .unwrap_or(0);
                                            match (remote.download(path, most).await, name) {
                                                (Ok(bytes), Some(name)) => {
                                                    // A folder of its own per call, so same-named files never
                                                    // meet; the file appears whole, by rename.
                                                    let n = OPENED.fetch_add(1, Ordering::Relaxed);
                                                    let dir = to.join(format!(
                                                        "{}-{n}",
                                                        std::process::id()
                                                    ));
                                                    let (part, file) =
                                                        (dir.join(".part"), dir.join(&name));
                                                    std::fs::create_dir_all(&dir)
                                                        .and_then(|_| std::fs::write(&part, bytes))
                                                        .and_then(|_| std::fs::rename(&part, &file))
                                                        .map(|_| {
                                                            crate::inlay::web::file_url(
                                                                &file.to_string_lossy(),
                                                            )
                                                        })
                                                        .map_err(|e| e.to_string())
                                                }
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
                                        Err(("internal", "Scute couldn't fetch the file"))
                                    }
                                }
                            }
                            ("client_perform_requested", None) => {
                                Err(("not_supported", "Scute has no such action"))
                            }
                            // A pick of one item shows as a menu, answered when picked or closed; a line of text in a field
                            // on the same menu, answered with Enter; the rest we can't show yet.
                            ("client_prompt_requested", _)
                                if (p["prompt"]["kind"] == "pick"
                                    && p["prompt"]["multiple"] != true)
                                    || p["prompt"]["kind"] == "input" =>
                            {
                                let (link, asks) = (link.clone(), p["prompt"].clone());
                                let _ = this.update_in(cx, |s, window, cx| {
                                    let field = (asks["kind"] == "input").then(|| {
                                        let text = |k: &str| {
                                            asks[k].as_str().unwrap_or_default().to_owned()
                                        };
                                        let look = s.look.clone();
                                        let field = cx.new(|cx| {
                                            Field::new(
                                                &text("value"),
                                                &text("placeholder"),
                                                look,
                                                cx,
                                            )
                                        });
                                        let events =
                                    cx.subscribe_in(&field, window, |s, field, ev, window, cx| {
                                        let answer = match ev {
                                            FieldEvent::Submit => {
                                                serde_json::json!({ "text": field.read(cx).text() })
                                            }
                                            FieldEvent::Cancel => {
                                                serde_json::json!({ "cancelled": true })
                                            }
                                            FieldEvent::Change => return,
                                        };
                                        s.answer(answer, cx);
                                        s.open(Over::None, window, cx)
                                    });
                                        (field, events)
                                    });
                                    let over = Over::Prompt {
                                        link,
                                        call,
                                        asks,
                                        field,
                                    };
                                    s.open(over, window, cx)
                                });
                                continue;
                            }
                            ("session_view", _) => {
                                let session = n.session.clone().unwrap_or_default();
                                let _ = this.update_in(cx, |s, window, cx| {
                                    s.follow(&session, p, window, cx)
                                });
                                continue;
                            }
                            ("client_prompt_ended", _) => {
                                let _ = this.update_in(cx, |s, window, cx| {
                                    if matches!(&s.over, Over::Prompt { call: c, .. } if *c == call)
                                    {
                                        s.open(Over::None, window, cx)
                                    }
                                });
                                continue;
                            }
                            ("client_prompt_requested", _) => {
                                Err(("not_supported", "Scute shows only pick prompts"))
                            }
                            _ => continue,
                        };
                        if let Err(e) = link.reply(&call, answer).await {
                            log::warn!("Rex reply: {e}");
                        }
                    }
                    match waits.next() {
                        Some(ms) => {
                            let wait = Duration::from_millis(*ms);
                            cx.background_executor().timer(wait).await
                        }
                        None => break,
                    }
                }
                let _ = this.update(cx, |s, _| s.served_rex.remove(&socket));
            })
            .detach();
        }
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
                s.followed.insert(id.clone(), wins.clone());
                let tabs = s.tabs_of(&socket, &id, wins, &mut HashMap::new(), window, cx);
                s.tabs.extend(tabs);
                match s.tabs.len() > first {
                    true => s.select(first, window, cx),
                    false => s.new_tab(Some((socket, id, None)), window, cx),
                }
            });
        })
        .detach();
    }

    /// A tab for each Rex window, with its splits; a block already shown in `keep` keeps its pane.
    fn tabs_of(
        &mut self,
        socket: &Path,
        id: &str,
        wins: Vec<RexWindow>,
        keep: &mut HashMap<String, Entity<TermPane>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Tab> {
        let mut tabs = Vec::new();
        for w in wins {
            let Some(root) =
                (w.layout.as_ref()).and_then(|l| self.grow(socket, id, l, keep, window, cx))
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
                self.next_tab += 1;
                tabs.push(Tab {
                    id: self.next_tab,
                    root,
                    focused,
                    zoomed: false,
                    name: None,
                    muted: false,
                });
            }
        }
        tabs
    }

    /// Follows a Rex session opened whole when its windows or splits change elsewhere: its tabs are laid out again
    /// where they were, keeping the panes of blocks still there.
    fn follow(
        &mut self,
        session: &str,
        view: &serde_json::Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let wins = windows(view);
        if self.followed.get(session).is_none_or(|w| *w == wins) {
            return;
        }
        self.followed.insert(session.to_owned(), wins.clone());
        let of_session = |t: &Tab, cx: &App| {
            (t.root.panes().iter())
                .all(|p| p.read(cx).remote().is_some_and(|r| r.at.session == session))
        };
        let Some(first) = self.tabs.iter().position(|t| of_session(t, cx)) else {
            return;
        };
        let socket = (self.tabs.get(first)).and_then(|t| {
            t.focused
                .read(cx)
                .remote()
                .map(|r| r.link.socket().to_owned())
        });
        let Some(socket) = socket else { return };
        let shown = self.tabs.get(self.active).map(|t| t.focused.clone());
        let (mut old, rest): (Vec<Tab>, Vec<Tab>) = std::mem::take(&mut self.tabs)
            .into_iter()
            .partition(|t| of_session(t, cx));
        self.tabs = rest;
        let mut keep: HashMap<String, Entity<TermPane>> = (old.iter())
            .flat_map(|t| t.root.panes())
            .filter_map(|p| Some((p.read(cx).remote()?.at.block.clone(), p.clone())))
            .collect();
        let mut tabs = self.tabs_of(&socket, session, wins, &mut keep, window, cx);
        // A window that was here is the same tab laid out again: it keeps its number, its name and its silence.
        for t in &mut tabs {
            let panes = t.root.panes();
            let was = (old.iter()).position(|o| o.root.panes().iter().any(|p| panes.contains(p)));
            if let Some(was) = was {
                let was = old.swap_remove(was);
                (t.id, t.name, t.muted) = (was.id, was.name, was.muted);
            }
        }
        let at = first.min(self.tabs.len());
        self.tabs.splice(at..at, tabs);
        // The tab on show stays on show wherever it now stands; only when it is gone does another take its place.
        let on = shown.and_then(|p| (self.tabs.iter()).position(|t| t.root.panes().contains(&p)));
        match on {
            Some(i) => self.active = i,
            None if self.tabs.is_empty() => {}
            None => self.select(self.active.min(self.tabs.len() - 1), window, cx),
        }
        cx.notify();
    }

    /// A Rex layout as our splits, a pane on each block (the one in `keep` if shown already); runs along one axis
    /// merge, as ours do.
    fn grow(
        &mut self,
        socket: &Path,
        session: &str,
        layout: &Layout,
        keep: &mut HashMap<String, Entity<TermPane>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Split> {
        match layout {
            Layout::Block(b) => {
                if let Some(p) = keep.remove(b) {
                    return Some(Split::Pane(p));
                }
                let at = (socket.to_owned(), session.to_owned(), Some(b.clone()));
                self.open_pane(Some(at), None, window, cx).map(Split::Pane)
            }
            Layout::Split {
                across,
                ratio,
                before,
                after,
            } => {
                let axis = if *across { Axis::Across } else { Axis::Down };
                // The ratio is server JSON: keep it a share a layout can hold.
                let ratio = split_share(*ratio);
                // `before` weighs `ratio` and `after` the rest; a run along the same axis spreads its share over its
                // own weights.
                let mut kids: Vec<(f32, Split)> = [(ratio, before), (1. - ratio, after)]
                    .into_iter()
                    .filter_map(|(w, k)| {
                        Some((w, self.grow(socket, session, k, keep, window, cx)?))
                    })
                    .flat_map(|(w, k)| match k {
                        Split::Run(a, inner) if a == axis => {
                            let sum: f32 = inner.iter().map(|(x, _)| x).sum();
                            let n = inner.len().max(1) as f32;
                            inner
                                .into_iter()
                                .map(|(x, k)| {
                                    let share = if sum > 0. && sum.is_finite() {
                                        w * x / sum
                                    } else {
                                        w / n
                                    };
                                    (share, k)
                                })
                                .collect()
                        }
                        k => vec![(w, k)],
                    })
                    .collect();
                match kids.len() {
                    0 => None,
                    1 => kids.pop().map(|(_, k)| k),
                    _ => Some(Split::Run(axis, kids)),
                }
            }
        }
    }

    /// The Rex server this window's panes use, else this machine's when it runs; `None` without Rex.
    fn server(&self, cx: &App) -> Option<PathBuf> {
        (self.tabs.iter().flat_map(|t| t.root.panes()))
            .find_map(|p| p.read(cx).remote().map(|r| r.link.socket().to_owned()))
            .or_else(|| default_socket().filter(|s| s.exists()))
    }

    /// Opens the sessions menu with its field doing `ask`, starting from `text`, and reads the sessions again: this
    /// server's and each listed machine's.
    fn ask(&mut self, ask: Ask, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let w = &self.look.ui.rex.words;
        let hint = match ask {
            Ask::Filter => &w.filter,
            Ask::AddHost => &w.add_host,
            Ask::RenameSession(_) | Ask::RenameHost(_) => &w.rename,
        };
        let look = self.look.clone();
        let field = cx.new(|cx| Field::new(text, hint, look, cx));
        let events = cx.subscribe_in(&field, window, |s, field, ev, window, cx| match ev {
            FieldEvent::Change => cx.notify(),
            FieldEvent::Submit => {
                let text = field.read(cx).text().trim().to_owned();
                s.submit(text, window, cx)
            }
            // One layer at a time: the small menu, the name being edited, then the menu.
            FieldEvent::Cancel => {
                let (small, filtering) = match &mut s.over {
                    Over::Sessions { held, ask, .. } => {
                        (held.take().is_some(), *ask == Ask::Filter)
                    }
                    Over::None
                    | Over::Palette { .. }
                    | Over::Rename { .. }
                    | Over::Activity { .. }
                    | Over::Commands
                    | Over::Tab(_)
                    | Over::Confirm(_)
                    | Over::Quit(_)
                    | Over::Prompt { .. } => (false, true),
                };
                match (small, filtering) {
                    (true, _) => cx.notify(),
                    (false, true) => s.open(Over::None, window, cx),
                    (false, false) => s.ask(Ask::Filter, "", window, cx),
                }
            }
        });
        let over = Over::Sessions {
            ask,
            field,
            _events: events,
            error: None,
            held: None,
        };
        self.open(over, window, cx);
        let link = (self.tabs.iter().flat_map(|t| t.root.panes()))
            .find_map(|p| p.read(cx).remote().map(|r| r.link.clone()));
        if let Some(link) = link {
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
        let (hosts, tuning) = (self.look.ui.rex.hosts.clone(), self.tuning());
        for (h, host) in hosts.into_iter().enumerate() {
            self.host_sessions.entry(h).or_insert(None);
            let tuning = tuning.clone();
            cx.spawn(async move |this, cx| {
                let rows = cx
                    .background_executor()
                    .spawn(async move {
                        let socket = reach(&host.endpoint, tuning.connect_ms).ok()?;
                        let link = Link::get(&socket, &tuning).ok()?;
                        link.sessions().await.ok()
                    })
                    .await;
                let _ = this.update(cx, |s, cx| {
                    s.host_sessions.insert(h, Some(rows.unwrap_or_default()));
                    cx.notify()
                });
            })
            .detach();
        }
        cx.notify()
    }

    /// Enter in the sessions menu's field, by what it is asking.
    fn submit(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        let Over::Sessions { ask, error, .. } = &mut self.over else {
            return;
        };
        *error = None;
        let ask = ask.clone();
        let hosts = self.look.ui.rex.hosts.clone();
        let set_hosts = |hosts: Vec<scute_config::Host>, cx: &mut App| {
            let v = serde_json::to_value(hosts).unwrap_or_default();
            live::set(cx, "ui/rex/hosts", v)
        };
        match ask {
            Ask::Filter => {
                let hit = (self.rex.iter())
                    .find(|x| x.label.to_lowercase().contains(&text.to_lowercase()))
                    .map(|x| x.id.clone());
                self.open(Over::None, window, cx);
                match (hit, text.is_empty()) {
                    (Some(id), _) => self.pick(Pick::Session(id), window, cx),
                    (None, false) => {
                        let at = self.server(cx).map(|k| (k, text, None));
                        self.new_tab(at, window, cx)
                    }
                    (None, true) => {}
                }
            }
            Ask::AddHost => {
                let Some((endpoint, label)) = host_of(&text) else {
                    return;
                };
                let wait = self.look.ui.rex.connect_ms;
                let reaching = self.look.ui.rex.words.reaching.clone();
                self.fail(Some(format!("{reaching} {label}")));
                cx.spawn_in(window, async move |this, cx| {
                    let e = endpoint.clone();
                    let found = cx
                        .background_executor()
                        .spawn(async move { reach(&e, wait) })
                        .await;
                    let _ = this.update_in(cx, |s, window, cx| match found {
                        Ok(_) => {
                            let mut hosts = s.look.ui.rex.hosts.clone();
                            hosts.push(scute_config::Host { label, endpoint });
                            let failed = set_hosts(hosts, cx).err();
                            s.ask(Ask::Filter, "", window, cx);
                            s.fail(failed)
                        }
                        Err(e) => {
                            s.fail(Some(e.to_string()));
                            cx.notify()
                        }
                    });
                })
                .detach();
            }
            Ask::RenameSession(id) => {
                let link = (self.tabs.iter().flat_map(|t| t.root.panes()))
                    .find_map(|p| p.read(cx).remote().map(|r| r.link.clone()));
                if let Some(link) = link {
                    if let Some(x) = self.rex.iter_mut().find(|x| x.id == id) {
                        x.label = text.clone();
                    }
                    Self::tell_rex(async move { link.rename(&id, &text).await }, cx);
                }
                self.renamed(window, cx);
            }
            Ask::RenameHost(h) => {
                let mut hosts = hosts;
                if let Some(host) = hosts.get_mut(h) {
                    host.label = text;
                }
                let failed = set_hosts(hosts, cx).err();
                self.ask(Ask::Filter, "", window, cx);
                self.fail(failed)
            }
        }
        cx.notify()
    }

    /// Opens session `i` of this server's (`session1`..`session9`).
    fn go_session(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.rex.get(i).map(|x| x.id.clone()) {
            self.pick(Pick::Session(id), window, cx)
        }
    }

    /// The Rex client's pacing, from `ui.json` `rex`.
    fn tuning(&self) -> Tuning {
        let r = &self.look.ui.rex;
        Tuning {
            backoff_ms: r.backoff_ms.clone(),
            attempts: r.attempts,
            resize_batch_ms: r.resize_batch_ms,
            ping_ms: r.ping_ms,
            silence_ms: r.silence_ms,
            connect_ms: r.connect_ms,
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
        let hit = self.chords.iter().find(|(name, c)| {
            !TYPING.iter().any(|(t, _)| t == name)
                && c.ctrl == m.control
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
    fn sheets(
        &self,
        split: &Split,
        path: Vec<usize>,
        focused: EntityId,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match split {
            Split::Run(axis, kids) => {
                let down = *axis == Axis::Down;
                let last = kids.len().saturating_sub(1);
                let total: f32 = kids.iter().map(|(w, _)| *w).sum::<f32>().max(f32::EPSILON);
                let mut row: Vec<AnyElement> = Vec::new();
                for (i, (weight, kid)) in kids.iter().enumerate() {
                    let mut at = path.clone();
                    at.push(i);
                    row.push(
                        div()
                            .flex()
                            .flex_shrink(1.)
                            .flex_basis(parallax::gpui::relative(*weight / total))
                            .min_w_0()
                            .min_h_0()
                            .child(self.sheets(kid, at, focused, cx))
                            .into_any_element(),
                    );
                    // The gap after it, where the frame shows: dragged to share the run out again.
                    if i < last {
                        let gap = Drag::Gap(path.clone(), i);
                        row.push(
                            div()
                                .id(SharedString::from(format!("gap-{path:?}-{i}")))
                                .flex_none()
                                .map(|d| {
                                    if down {
                                        d.h(px(self.look.ui.pane.gap)).w_full().cursor_row_resize()
                                    } else {
                                        d.w(px(self.look.ui.pane.gap)).h_full().cursor_col_resize()
                                    }
                                })
                                .role(Role::Splitter)
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |s, _, window, cx| {
                                        s.start_drag(gap.clone(), window, cx)
                                    }),
                                )
                                .into_any_element(),
                        );
                    }
                }
                div()
                    .relative()
                    .flex()
                    .when(down, |d| d.flex_col())
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .child(spot(&self.spots, Spot::Run(path)))
                    .children(row)
                    .into_any_element()
            }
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
                let program = glyph(&ui.programs, &p.program());
                // The header wears the program's top-row colour, so it blends into whatever the program paints; as
                // see-through as the terminal's ground (`pane.opacity`).
                let ground = p.header_ground().unwrap_or(hsla(r.ground));
                let see_through = pn.opacity < 1.;
                let header = div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(g(pn.header_gap))
                    .h(g(pn.header_height))
                    .pl(g(pn.header_pad[0]))
                    .pr(g(pn.header_pad[1]))
                    // The sheet's top corners are the header's: a clip is square, so it rounds its own ground.
                    .rounded_t(px(pn.radius))
                    .corner_shape(CornerShape::Continuous)
                    .bg(if see_through {
                        ground.opacity(pn.opacity)
                    } else {
                        ground
                    })
                    .child(sign(&self.look, &program, hsla(r.ink3)))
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
                    .relative()
                    .flex_1()
                    // Said, not left to stretch: a morph pins an `auto` height to its last target, and at fractional
                    // sizes may never let go (Parallax, bugs-found-by-scute.md), so the pane stayed short.
                    .h_full()
                    .min_w_0()
                    .min_h_0()
                    .flex()
                    .child(spot(&self.spots, Spot::Pane(pane.entity_id())))
                    .child(sheet)
                    .map(|d| {
                        let glide = SharedString::from(format!("sheet-{id}"));
                        // The same id either way, so what the pane holds keeps its state.
                        match self.resizing {
                            Some(_) => d.id(glide).into_any_element(),
                            None => d
                                .layout_id(glide)
                                .with_transition(motion.fast_spatial)
                                .into_any_element(),
                        }
                    })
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
/// Where a pane or a run landed, kept in `spots` by its `Spot`.
fn spot(spots: &Rc<RefCell<HashMap<Spot, [f32; 4]>>>, key: Spot) -> impl IntoElement {
    let spots = spots.clone();
    canvas(
        |_, _, _| (),
        move |b, _, _, _| {
            let at = [
                b.origin.x.into(),
                b.origin.y.into(),
                b.size.width.into(),
                b.size.height.into(),
            ];
            spots.borrow_mut().insert(key.clone(), at);
        },
    )
    .absolute()
    .inset_0()
}
const SEEN_BODY: usize = 0;
const SEEN_SHEET: usize = 1;
const SEEN_PILL: usize = 2;

impl Render for Scute {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The chrome is sized for the screen the window is on: another density or width (another monitor, an OS
        // zoom) sizes it again, icons and all.
        if self.look.screen != Screen::of(window, cx) {
            self.wear(window, cx);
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
        let (room, _) = room(window.viewport_size().map(f32::from), ui.grid, &ui.fit);
        // In a tight window a tab along the top may narrow to its icon.
        let tab_least = match room {
            Room::Tight => ui.tabs.min_width_tight,
            Room::Regular | Room::Wide => ui.tabs.min_width,
        };
        let wash = |a: f32| tint(r.ink, if light { a * ui.wash.light } else { a });
        let (tb, bar_ui, programs) = (&ui.tabs, &ui.bar, &ui.programs);
        let round = SharedString::from(ui.kind.round.clone());
        let milk = |amount: f32| self.look.milk(amount);

        // The tabs. Along the top: a row in a frosted well, each a coloured tile and the title, short. Down the side:
        // a list straight on the field. Either way the active one wears the milky pill, which slides between them.
        for t in &self.tabs {
            let command = t.focused.read(cx).program();
            self.app_icons
                .entry(command)
                .or_insert_with_key(|name| app_icon(name));
        }
        let mut tabs: Vec<AnyElement> = Vec::new();
        for (i, t) in self.tabs.iter().enumerate() {
            let p = t.focused.read(cx);
            let on = i == self.active;
            let command = p.program();
            let own = self.app_icons.get(&command).cloned().flatten();
            let tile = tile(
                &self.look,
                &command,
                programs.state(state_of(p)),
                own,
                ("ping", i),
            );
            let tid = t.id;
            let close_tab = cx.listener(move |s, _, window, cx| {
                cx.stop_propagation();
                s.shut(Shut::Tab(tid), true, window, cx)
            });
            // The tab's own menus hang under it: its right-click menu, and the question before closing.
            let hung = match self.menu() {
                Some(m @ Menu::Tab(id)) if id == tid => Some(m),
                Some(m @ Menu::Confirm(Shut::Tab(id) | Shut::Others(id))) if id == tid => Some(m),
                Some(
                    Menu::Tab(_)
                    | Menu::Confirm(_)
                    | Menu::Sessions
                    | Menu::Activity
                    | Menu::Commands
                    | Menu::Prompt,
                )
                | None => None,
            }
            .map(|m| {
                div().absolute().top(g(9.)).left_0().child(self.menu_panel(
                    self.menu_rows(m, cx),
                    Place::Hang(Anchor::TopLeft),
                    cx,
                ))
            });
            let renaming = if let Over::Rename { tab, text } = &self.over
                && *tab == tid
            {
                Some(text.clone())
            } else {
                None
            };
            let label = renaming.clone().unwrap_or_else(|| self.tab_name(t, cx));
            let caret = renaming.map(|_| {
                div()
                    .flex_none()
                    .w(px(ui.palette.caret))
                    .h(g(self.look.ui.menu.icon))
                    .bg(hsla(r.accent))
            });
            let tab_id = t.focused.entity_id();
            let tab = div()
                .id(("tab", i))
                .group("tab")
                .relative()
                .flex()
                .items_center()
                .gap(g(tb.gap))
                .when(top, |d| {
                    // As wide as a tab gets, narrowing together when the row is full: the strip is then as wide
                    // as its tabs and cuts none of them.
                    d.flex_none()
                        .flex_shrink(1.)
                        .w(g(tb.max_width))
                        .min_w(g(tab_least))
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
                .aria_label(SharedString::from(label.clone()))
                .aria_selected(on)
                // In the bar a press on a tab picks it; it doesn't move the window. Twice names it in place; the
                // middle button closes it; the right one opens its menu; dragged, it takes another tab's place.
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                .on_click(
                    cx.listener(move |s, ev: &parallax::gpui::ClickEvent, window, cx| {
                        cx.stop_propagation();
                        s.select(i, window, cx);
                        if ev.click_count() == 2 {
                            s.rename(tid, window, cx)
                        }
                    }),
                )
                .on_aux_click(
                    cx.listener(move |s, ev: &parallax::gpui::ClickEvent, window, cx| {
                        if ev.is_middle_click() {
                            cx.stop_propagation();
                            s.shut(Shut::Tab(tid), true, window, cx)
                        }
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |s, _, window, cx| {
                        cx.stop_propagation();
                        window.prevent_default();
                        s.open(Over::Tab(tid), window, cx)
                    }),
                )
                .on_drag(DragTab(tab_id), |_, _, _, cx| cx.new(|_| Dragless))
                .on_drag_move(cx.listener(
                    move |s, ev: &parallax::gpui::DragMoveEvent<DragTab>, _, cx| {
                        if ev.bounds.contains(&ev.event.position) {
                            let DragTab(id) = *ev.drag(cx);
                            if let Some(from) =
                                s.tabs.iter().position(|t| t.focused.entity_id() == id)
                            {
                                s.reorder(from, i, cx)
                            }
                        }
                    },
                ))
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
                        // Named in place, the caret follows the words.
                        .map(|d| {
                            if caret.is_some() {
                                d.flex_none()
                            } else {
                                d.flex_1()
                            }
                        })
                        .min_w_0()
                        .truncate()
                        .text_color(hsla(r.ink).opacity(if on { 1. } else { tb.quiet }))
                        .font_weight(if on {
                            FontWeight::MEDIUM
                        } else {
                            FontWeight::NORMAL
                        })
                        .child(label),
                )
                .children(caret)
                .children(hung)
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
                .starting_style(|s| s.opacity(0.));
            // Reordered, a tab just takes its new place: a layout id here would nest the pill's own and throw it off
            // (TODO "Parallax asks").
            tabs.push(tab.into_any_element());
        }

        // The bar's buttons, our own: each on a little frost of its own, so it reads over the busy field. A press on
        // one is its own: it neither moves the window nor, pressed twice, zooms it (the bar zooms on any double click
        // that reaches it). A menu's button stays lit while its menu is open, and the menu hangs from it.
        let button = |i: usize, glyph: &str, label: &str, press: Press, cx: &mut Context<Self>| {
            // Rex's questions hang from the sessions button.
            let shown = match (press, self.menu()) {
                (Press::Open(Menu::Sessions), Some(Menu::Prompt)) => Some(Menu::Prompt),
                (Press::Open(m), Some(o)) if m == o => Some(o),
                _ => None,
            };
            let open = shown.is_some();
            let menu = match (press, shown) {
                (Press::Open(_), Some(m)) => {
                    Some(self.menu_panel(self.menu_rows(m, cx), Place::Hang(Anchor::TopLeft), cx))
                }
                _ => None,
            };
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
                        // The same press in the same place shuts what it opened.
                        Press::Open(m) if s.menu() == Some(m) => s.open(Over::None, window, cx),
                        Press::Open(Menu::Sessions) => s.ask(Ask::Filter, "", window, cx),
                        Press::Open(Menu::Activity) => {
                            let query = String::new();
                            s.open(Over::Activity { query }, window, cx)
                        }
                        Press::Open(Menu::Commands) => s.open(Over::Commands, window, cx),
                        // Hung from a tab or raised by Rex, never from a button of the bar.
                        Press::Open(Menu::Tab(_) | Menu::Confirm(_) | Menu::Prompt) => {}
                    }
                }))
                .child(icon(SharedString::from(glyph.to_owned())).color(hsla(r.ink)))
                .children(menu.map(|m| div().absolute().top(g(bar_ui.drop)).left_0().child(m)))
                .transition(Props::COLORS, hover.clone())
                .into_any_element()
        };
        // The bar's buttons as `ui.json` `bar.buttons` lists them; the tabs (or, down the side, the space) go in at
        // `bar.stripAt`, the rest at the right end. A menu hangs from under its button.
        let mut buttons: Vec<AnyElement> = Vec::new();
        for (i, b) in bar_ui.buttons.iter().enumerate() {
            let menu = b.menu.as_ref().map(|m| MENUS.iter().find(|(n, _)| n == m));
            let act = ACTIONS.iter().find(|(n, ..)| *n == b.act).map(|(n, ..)| *n);
            let press = match (menu, act) {
                (Some(Some((_, m))), _) => Press::Open(*m),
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
            .flex_initial()
            .min_w_0()
            // More tabs than fit scroll along the row (and down the rail).
            .overflow_x_scroll()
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
            // The same room at the bar's end as at its start (`chrome::bar_end`).
            .pr(crate::chrome::bar_end(&ui.bar))
            .children(buttons)
            .map(|d| {
                if top {
                    d.child(strip.children(tabs.drain(..)))
                } else {
                    d
                }
            })
            // The rest keep one place, at the right end, however many tabs there are.
            .child(div().flex_1())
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
                        .id("rail-tabs")
                        .w(rail_w)
                        .h_full()
                        .overflow_y_scroll()
                        .flex()
                        .flex_col()
                        .gap(g(tb.rail_gap))
                        .children(tabs),
                )
                // Following the pointer while it's dragged; easing only when it opens or shuts.
                .transition(
                    Props::OPACITY | Props::SIZE,
                    if self.drag == Some(Drag::Rail) {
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
                    cx.listener(|s, _, window, cx| s.start_drag(Drag::Rail, window, cx)),
                )
        });

        // The palette: a menu with a field on top, hung across the middle near the top of the window.
        let palette = match &self.over {
            Over::Palette { step, query, lit } => {
                let rows = self.palette_menu(*step, query, *lit, cx);
                let top = window.viewport_size().height * ui.palette.top;
                // The wheel moves the lit row through every match.
                let wheel = cx.listener(|s, ev: &parallax::gpui::ScrollEvent, window, cx| {
                    let dy = f32::from(ev.delta.pixel_delta(window.line_height()).y);
                    if dy != 0. {
                        cx.stop_propagation();
                        s.move_lit(if dy < 0. { 1 } else { -1 }, cx);
                        cx.notify()
                    }
                });
                Some(
                    div()
                        .absolute()
                        .top(top)
                        .left_1_2()
                        .on_scroll(wheel)
                        .child(self.menu_panel(rows, Place::Hang(Anchor::TopCenter), cx)),
                )
            }
            Over::Quit(at) => Some(div().absolute().top_0().left_0().child(self.menu_panel(
                self.menu_rows(Menu::Confirm(Shut::Window), cx),
                Place::At(*at),
                cx,
            ))),
            Over::None
            | Over::Rename { .. }
            | Over::Activity { .. }
            | Over::Sessions { .. }
            | Over::Commands
            | Over::Tab(_)
            | Over::Confirm(_)
            | Over::Prompt { .. } => None,
        };
        // The window is called what its active tab is.
        let title = self
            .tabs
            .get(self.active)
            .map(|t| self.tab_name(t, cx))
            .unwrap_or_default();
        if title != self.title {
            window.set_window_title(&title);
            self.title = title;
        }

        // The active tab's sheets, or only its focused pane while zoomed.
        let pages = self.tabs.get(self.active).map(|t| {
            let focused = t.focused.entity_id();
            let zoomed = Split::Pane(t.focused.clone());
            let shown = if t.zoomed { &zoomed } else { &t.root };
            self.sheets(shown, Vec::new(), focused, cx)
        });
        let pages = div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .child(measure(&self.seen, SEEN_SHEET))
            .map(|d| match &self.settings {
                Some((s, _)) => d.child(s.clone()),
                None => d.children(pages),
            });

        let body = div()
            .id("scute")
            .relative()
            .size_full()
            .flex()
            .when(self.side == Side::Right, |d| d.flex_row_reverse())
            .px(g(ui.window.inset))
            .pb(g(ui.window.inset))
            .font_family(SharedString::from(ui.kind.text.clone()))
            .text_color(hsla(r.ink))
            .on_key_down(cx.listener(|s, ev: &KeyDownEvent, window, cx| s.key(ev, window, cx)))
            // A pick from the system's menu bar is the same action a key or our own menu runs.
            .on_action(
                cx.listener(|s, run: &crate::chrome::Run, window, cx| s.act(run.0, window, cx)),
            )
            .on_mouse_move(
                cx.listener(|s, ev: &parallax::gpui::MouseMoveEvent, _, cx| {
                    // A release outside the window never arrives: a move with no button down ends the drag.
                    if ev.pressed_button != Some(MouseButton::Left) {
                        s.drag = None;
                    }
                    match s.drag.clone() {
                        Some(Drag::Rail) => {}
                        Some(Drag::Gap(path, i)) => return s.drag_gap(&path, i, ev, cx),
                        None => return,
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
                    let (lo, hi) = (s.look.g(t.rail_min), s.look.g(t.rail_max));
                    s.rail_w = px(width).clamp(lo.min(hi), lo.max(hi));
                    cx.notify()
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|s, _, window, cx| {
                    if s.drag.take().is_some() {
                        s.save(window, cx);
                    }
                    cx.notify()
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|s, _, window, cx| {
                    if s.drag.take().is_some() {
                        s.save(window, cx);
                    }
                    cx.notify()
                }),
            )
            // While typing (the palette, a tab's name) or with a menu open, the typing keys come here first.
            .capture_key_down(cx.listener(|s, ev: &KeyDownEvent, window, cx| {
                if !matches!(s.over, Over::None) {
                    s.typed(ev, window, cx)
                }
            }))
            .child(measure(&self.seen, SEEN_BODY))
            .children(palette)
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
        let scaffold = Scaffold::new("scute-frame")
            .window_chrome(crate::chrome::CHROME)
            .fixed()
            .bg(parallax::gpui::transparent_black())
            .when_some(frame.map(|m| m.reach(ui.wallpaper.blur)), |s, m| {
                s.backdrop(m)
            })
            .map(|s| match crate::chrome::CHROME.draws_bar(window) {
                // Our bar is the window's title bar.
                true => s.title_bar_child(bar).child(body),
                // The system drew its own title bar (Windows): its menu bar goes on the window, and our bar is the
                // first row under them.
                false => s.child(
                    div()
                        .size_full()
                        .flex()
                        .flex_col()
                        .child(parallax_system::AppMenuBar::new())
                        .child(
                            div()
                                .flex_none()
                                .h(px(ui.bar.height))
                                .px(px(ui.bar.inset))
                                .flex()
                                .items_center()
                                .child(bar),
                        )
                        .child(div().flex_1().min_h_0().child(body)),
                ),
            });
        // The wallpaper lies under it all, on the frame colour (where a contained picture leaves room); the frame's
        // shader reads it as its ground. Pictures dropped on the frame (not on a pane) become the wallpaper.
        let frame_on_show = self.film.as_ref().and_then(|(_, f)| f.clone());
        let picture = match &self.wallpaper {
            wallpaper::Shown::Picture(file, px_size) | wallpaper::Shown::Film(_, file, px_size) => {
                let area = window.viewport_size();
                let places = wallpaper::place(&ui.wallpaper, *px_size, area, window.scale_factor());
                let file: std::sync::Arc<std::path::Path> = file.as_path().into();
                Some(div().absolute().size_full().bg(hsla(r.frame)).children(
                    places.into_iter().map(move |b| {
                        let source: ImageSource = match &frame_on_show {
                            Some(f) => f.clone().into(),
                            None => file.clone().into(),
                        };
                        img(source)
                            .absolute()
                            .left(b.origin.x)
                            .top(b.origin.y)
                            .w(b.size.width)
                            .h(b.size.height)
                    }),
                ))
            }
            _ => None,
        };
        let me = cx.entity().downgrade();
        let toast = crate::toast::layer(&self.look, &self.toast, move |_, cx| {
            let _ = me.update(cx, |s, cx| s.toasted(crate::toast::Event::Dismiss, cx));
        });
        div()
            .id("scute-wallpaper")
            .size_full()
            .children(picture)
            .child(scaffold)
            .children(toast)
            .on_drop(cx.listener(|_, paths: &ExternalPaths, _, cx| {
                wallpaper::take(paths.paths().to_vec(), cx)
            }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Server ratios of every kind come out a share a layout can hold.
    #[test]
    fn split_ratios_are_sanitised() {
        for (name, ratio, want) in [
            ("middle", 0.3, 0.3),
            ("nan", f32::NAN, 0.5),
            ("infinite", f32::INFINITY, 0.5),
            ("negative infinity", f32::NEG_INFINITY, 0.5),
            ("negative", -2., 0.05),
            ("zero", 0., 0.05),
            ("one", 1., 0.95),
            ("over one", 7., 0.95),
        ] {
            assert_eq!(split_share(ratio), want, "{name}");
        }
    }

    #[test]
    fn plain_keys_reach_the_program() {
        let (store, _) = scute_config::store::Store::load(None).expect("the bundled design parses");
        for platform in [Platform::Mac, Platform::Other] {
            let (chords, bad) = store.design.ui.chords(platform);
            assert!(bad.is_empty(), "{bad:?}");
            let taken: Vec<_> = grid_chords(&chords)
                .iter()
                .filter(|(_, c)| !(c.ctrl || c.shift || c.alt || c.super_))
                .map(|(n, c)| (n.clone(), c.key.clone()))
                .collect();
            assert_eq!(taken, [("fullscreen".to_owned(), "f11".to_owned())]);
        }
    }
}
