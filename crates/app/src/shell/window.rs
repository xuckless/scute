//! A window's life: the app opening, the bundled type, a new window and what it starts with, what it hears of the
//! world, its clocks, the film under the frame, the corner's word, and wearing the design again.

use super::frame::{Frame, Part};
use super::{Closed, Film, Moved, Over, Scute, Shut, TYPING, on_block};
use crate::live::{self, Live};
use crate::look::{Look, Room, Screen, Worn, fit, room, sized};
use crate::restore::{Mode, Saved, State};
use crate::settings::Open;
use crate::wallpaper;
use parallax::OpenedBy;
use parallax::gpui::{
    AnyWindowHandle, App, AppContext, Bounds, Context, Task, Window, WindowBackgroundAppearance,
    WindowBounds, WindowOptions, WindowVisibility, px, size,
};
use parallax::prelude::*;
use parallax::widgets::Root;
use scute_config::{Chord, Platform, place};
use scute_session::install_zsh;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

/// The type Scute is drawn in, bundled so it looks the same everywhere: Geist Plus for the interface, Geist Mono for
/// the grid, Symbols Nerd Font for the prompt's icons (SIL OFL 1.1 and MIT, assets/fonts).
/// The type built into the app, by file: the UI's Geist Plus, the terminal's Geist Mono and the Nerd Font symbols.
const FONTS: &[(&str, &[u8])] = &[
    (
        "GeistPlus-Regular.ttf",
        include_bytes!("../../../../assets/fonts/GeistPlus-Regular.ttf"),
    ),
    (
        "GeistPlus-Medium.ttf",
        include_bytes!("../../../../assets/fonts/GeistPlus-Medium.ttf"),
    ),
    (
        "GeistPlus-SemiBold.ttf",
        include_bytes!("../../../../assets/fonts/GeistPlus-SemiBold.ttf"),
    ),
    (
        "GeistPlus-Bold.ttf",
        include_bytes!("../../../../assets/fonts/GeistPlus-Bold.ttf"),
    ),
    (
        "GeistPlusRounded-Regular.ttf",
        include_bytes!("../../../../assets/fonts/GeistPlusRounded-Regular.ttf"),
    ),
    (
        "GeistPlusRounded-Medium.ttf",
        include_bytes!("../../../../assets/fonts/GeistPlusRounded-Medium.ttf"),
    ),
    (
        "GeistPlusRounded-SemiBold.ttf",
        include_bytes!("../../../../assets/fonts/GeistPlusRounded-SemiBold.ttf"),
    ),
    (
        "GeistMono-Regular.ttf",
        include_bytes!("../../../../assets/fonts/GeistMono-Regular.ttf"),
    ),
    (
        "GeistMono-Medium.ttf",
        include_bytes!("../../../../assets/fonts/GeistMono-Medium.ttf"),
    ),
    (
        "GeistMono-Bold.ttf",
        include_bytes!("../../../../assets/fonts/GeistMono-Bold.ttf"),
    ),
    (
        "GeistMono-Italic.ttf",
        include_bytes!("../../../../assets/fonts/GeistMono-Italic.ttf"),
    ),
    (
        "GeistMono-BoldItalic.ttf",
        include_bytes!("../../../../assets/fonts/GeistMono-BoldItalic.ttf"),
    ),
    (
        "SymbolsNerdFontMono-Regular.ttf",
        include_bytes!("../../../../assets/fonts/SymbolsNerdFontMono-Regular.ttf"),
    ),
    // Noto Color Emoji's CBDT build, renamed so an installed COLRv1 one (which GPUI can't draw) never wins. macOS
    // can't read CBDT and uses its own emoji.
    #[cfg(not(target_os = "macos"))]
    (
        "ScuteEmoji.ttf",
        include_bytes!("../../../../assets/fonts/ScuteEmoji.ttf"),
    ),
];

/// Adds the bundled type to the app's text system.
pub fn fonts(cx: &mut App) {
    // One at a time: a font this system can't read must not take the others with it.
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
    parallax::widgets::init(cx);
    crate::pane::bind(cx);
    parallax_system::init(cx);
    // The prompt marks a shell Scute doesn't start (Rex's) sources from the owner's .zshrc.
    install_zsh();
    if let Err(e) = parallax_notifications::listen(cx) {
        log::info!("notifications: {e}");
    }
    parallax::on_app_opened(cx, |opened, cx| match (opened.by, opened.page) {
        (OpenedBy::File, Some(folder)) => crate::instance::open_folder(folder.into(), cx),
        // A notification clicked or answered: every window looks for the tab it came from.
        (_, page) => cx.set_global(Opened(page, opened.payload)),
    });
    #[cfg(target_os = "macos")]
    crate::services::listen(cx);
    match live::start(cx) {
        Ok(()) => {
            crate::card::follow(cx);
            crate::icon::follow(cx);
            crate::update::follow(cx);
            crate::chrome::menus(cx);
            let restore = live::design(cx).ui.restore.clone();
            let mut state = State::load();
            if !restore.tabs {
                state.tabs.clear();
            }
            if !restore.window {
                (state.window, state.mode) = (None, Mode::Windowed);
            }
            window_for(state, None, cx)
        }
        Err(e) => log::error!("the bundled design doesn't parse: {e}"),
    }
    cx.activate(true);
}

/// A window of its own for a later start of Scute (`instance.rs`), in front.
pub fn another(state: State, cx: &mut App) {
    window_for(state, None, cx);
    cx.activate(true);
}

/// The page and reply of the notification last opened, for the window that has its tab.
#[derive(Default)]
struct Opened(Option<String>, Option<String>);
impl parallax::gpui::Global for Opened {}

/// Opens one more Scute window, as `state` had it (empty: one tab at the default size).
/// A new window on `state`, or holding only what `moved` from another window, its sessions running on.
pub(super) fn window_for(state: State, moved: Option<Moved>, cx: &mut App) {
    // The chrome as the display it opens on sizes it. Its density is known only once the window is open: one device
    // pixel per px until then (`Scute::render` sizes it again for the real one).
    let screen = Screen {
        scale: 1.,
        width: cx
            .primary_display()
            .map(|d| f32::from(d.bounds().size.width)),
        still: cx.reduce_motion(),
    };
    let ui = sized(&live::design(cx).ui, screen).ui;
    let w = &ui.window;
    let background = see_through(w);
    let [width, height] = state.window.unwrap_or([w.width, w.height]);
    // `centered` keeps a restored or default size inside the display's visible bounds: never larger than the screen.
    let bounds = Bounds::centered(None, size(px(width), px(height)), cx);
    // The least is set once, before the window's density is known: the design's grid at this screen's fit, not put on
    // device pixels, as that would take one density for another.
    let design = live::design(cx);
    let grid = design.ui.grid * fit(screen.width.unwrap_or(f32::NAN), &design.ui.fit);
    let [least_w, least_h] = w.least.map(|n| px(n * grid));
    let options = WindowOptions {
        window_bounds: Some(match state.mode {
            Mode::Windowed => WindowBounds::Windowed(bounds),
            Mode::Maximized => WindowBounds::Maximized(bounds),
            Mode::Fullscreen => WindowBounds::Fullscreen(bounds),
        }),
        window_min_size: Some(size(least_w, least_h)),
        window_background: background,
        app_id: Some("cc.skink.Scute".into()),
        // A terminal is watched from beside another window too: no 30 frames a second for one that isn't in front.
        inactive_frame_interval: None,
        ..Default::default()
    };
    // This system's frame, the traffic lights where the bar leaves them room.
    let options = crate::chrome::options(options, &ui.window.lights, &ui.bar);
    let opened = cx.open_window(options, move |window, cx| {
        let app = cx.new(|cx| Scute::with(state, moved, window, cx));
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
/// only while a menu or a field is open, and those with a `place` only in a panel, so they are always the program's.
pub(super) fn grid_chords(chords: &[(String, Chord)]) -> Rc<Vec<(String, Chord)>> {
    let typing = |name: &str| TYPING.iter().any(|(t, _)| *t == name);
    let ours = |name: &str| !typing(name) && place(name).is_none();
    Rc::new(chords.iter().filter(|(n, _)| ours(n)).cloned().collect())
}

/// Every window of Scute's, with what it shows.
pub(super) fn open_windows(cx: &App) -> Vec<(AnyWindowHandle, Entity<Scute>)> {
    (cx.windows().into_iter())
        .filter_map(|window| {
            let root = window.downcast::<Root>()?.read(cx).ok()?;
            Some((window, root.view().clone().downcast::<Scute>().ok()?))
        })
        .collect()
}

/// Quits Scute; where a close asks first, the window with a program it would end comes up and asks.
pub fn quit(cx: &mut App) {
    // The key that quits is still being handled by its window, which can't be asked before that is done.
    cx.defer(|cx| {
        let asks = (open_windows(cx).into_iter()).find(|(_, s)| s.read(cx).asks(&Shut::App, cx));
        let Some((window, scute)) = asks else {
            return cx.quit();
        };
        let _ = window.update(cx, |_, window, cx| {
            window.activate_window();
            scute.update(cx, |s, cx| s.shut(Shut::App, true, window, cx))
        });
    })
}

/// The theme after this one, in every window, and kept.
pub(super) fn next_theme(cx: &mut App) {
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
    fn with(
        state: State,
        moved: Option<Moved>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let look = Look::new(live::design(cx), Screen::of(window, cx));
        look.apply(cx);
        let side = look.ui.tabs.side;
        let shown = wallpaper::shown(&look.ui.wallpaper);
        let (frame_source, rail_w) = (
            look.frame_shader(shown.is_picture()),
            look.g(look.ui.tabs.rail),
        );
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
        let stage = super::motion::Stage::new(&look);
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
            strip: Default::default(),
            strip_room: Default::default(),
            rail_w: state.rail.map_or(rail_w, px),
            app_icons: HashMap::new(),
            drag: None,
            over: Over::None,
            next_tab: 0,
            closed: Vec::new(),
            folders: state.folders.clone(),
            spots: Rc::new(RefCell::new(HashMap::new())),
            known: HashMap::new(),
            title: String::new(),
            recent: Vec::new(),
            rex: None,
            flavors: Vec::new(),
            launch: None,
            host_sessions: HashMap::new(),
            saved_hosts: Vec::new(),
            followed: HashMap::new(),
            frame_shader,
            frame_source,
            wallpaper: shown,
            film: None,
            bar: Part::new(Self::draw_bar, cx),
            body: Part::new(Self::draw_body, cx),
            frame: {
                let me = cx.weak_entity();
                cx.new(|_| Frame(me))
            },
            time: 0.,
            born: std::time::Instant::now(),
            _tick: None,
            seen: Rc::new(Cell::new([[0.; 4]; 2])),
            covers: Rc::default(),
            stage,
            _activation: None,
            resizing: None,
            _bounds: None,
            _design: cx.observe_global_in::<Live>(window, Self::wear),
            settings: None,
            served_rex: HashMap::new(),
            // What was said before this window was opened is not news in it.
            toast: crate::toast::Toast::Quiet {
                said: cx.try_global::<crate::toast::Said>().map_or(0, |s| s.0),
            },
        };
        #[cfg(windows)]
        crate::icon::dress(window, cx);
        this.watch(window, cx);
        this.keep_time(window, cx);
        let show = moved.map(|m| {
            for p in m.tabs.iter().flat_map(|t| t.root.panes()) {
                this.wire(&p, window, cx);
            }
            // Their numbers come with them; the next tab's is past them.
            this.next_tab = m.tabs.iter().map(|t| t.id).max().unwrap_or_default();
            (this.tabs, this.followed) = (m.tabs, m.followed);
            m.show
        });
        let mut whole: HashMap<&String, HashMap<_, _>> = HashMap::new();
        for saved in state.tabs.iter().filter(|_| show.is_none()) {
            this.open_saved(saved, window, cx);
            if let (Saved::Whole(session, _), Some(t)) = (&saved.panes, this.tabs.last()) {
                let made = (t.root.panes().into_iter())
                    .filter_map(|p| Some((p.entity_id(), on_block(&p, cx)?.1)));
                whole.entry(session).or_default().extend(made);
            }
        }
        for (session, made) in whole {
            this.follow_again(session.clone(), made, window, cx);
        }
        let launch = crate::args::launch();
        if let Some(id) = show {
            this.select(this.at(id).unwrap_or_default(), window, cx);
        } else if launch.folder.is_some() || !launch.command.is_empty() {
            this.launch = Some(launch);
            this.new_tab(None, window, cx);
        } else if this.tabs.is_empty() {
            this.new_tab(None, window, cx);
        } else {
            this.select(state.active, window, cx);
        }
        this.serve_rex(window, cx, None);
        match &state.seen {
            None => this.settings(Open::Welcome, window, cx),
            Some(seen) if !crate::settings::news(seen).steps.is_empty() => {
                this.settings(Open::News(seen), window, cx)
            }
            Some(_) => {}
        }
        this
    }

    /// What the window hears of the world: a word said anywhere, coming to the front, a resize, the close button and
    /// a notification opened.
    fn watch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A word said anywhere in the app shows in the window in front, and goes by itself.
        cx.observe_global_in::<crate::toast::Said>(window, |s, window, cx| {
            if window.is_window_active() {
                s.show_said(cx);
            }
        })
        .detach();
        // A Rex terminal takes its size from the client that owns it, and another window (or device) on the same
        // session may have taken it: coming to the front takes it back.
        self._activation = Some(cx.observe_window_activation(window, |s, window, cx| {
            if window.is_window_active() {
                // Parallax's theme is one for the app: windows on screens of two sizes take turns, the one in use
                // wearing its own. (Sizing it as each draws would have them redraw each other for ever.)
                if cx
                    .try_global::<Worn>()
                    .is_some_and(|w| w.0 != s.look.screen)
                {
                    s.look.apply(cx);
                }
                s.claim(cx);
                // A word said while another app was in front shows now, not never.
                s.show_said(cx);
            }
        }));
        self._bounds = Some(cx.observe_window_bounds(window, |s, window, cx| {
            // The design's own time, not the worn one: with motion off a resize still rests before it is saved.
            let rest =
                std::time::Duration::from_secs_f32(live::design(cx).ui.motion.moving / 1000.);
            s.resizing = Some(cx.spawn_in(window, async move |this, cx| {
                cx.background_executor().timer(rest).await;
                let _ = this.update_in(cx, |s, window, cx| {
                    s.resizing = None;
                    s.save(window, cx);
                    cx.notify()
                });
            }));
        }));
        // Closing the window asks first when a program runs; either way the tabs are kept for the next start.
        let me = cx.entity().downgrade();
        window.on_window_should_close(cx, move |window, cx| {
            me.update(cx, |s, cx| {
                if s.asks(&Shut::Window, cx) {
                    s.shut(Shut::Window, true, window, cx);
                    return false;
                }
                s.leave(window, cx);
                true
            })
            .unwrap_or(true)
        });
        cx.on_app_quit(|s, cx| {
            s.end_closed(&[], cx);
            std::future::ready(())
        })
        .detach();
        cx.observe_global_in::<Opened>(window, |s, window, cx| {
            let Opened(page, reply) = cx.global::<Opened>();
            let (page, reply) = (page.clone().unwrap_or_default(), reply.clone());
            s.opened(&page, reply.as_deref(), window, cx);
        })
        .detach();
    }

    /// The window's clocks: the film under the frame, the field's steps and the save every `restore.every`. The
    /// field plays while any of the window shows, the others while it is in front.
    fn keep_time(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.play(window, cx);
        self.tick(window, cx);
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
    }

    /// Draws the frame again, and nothing over it.
    fn step(&self, cx: &mut Context<Self>) {
        self.frame.update(cx, |_, cx| cx.notify())
    }

    /// Steps the frame field at `backdrop.fps` as it is set now; none while still or with reduce motion.
    fn tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let fps = self.look.ui.backdrop.fps;
        let reduce = cx.theme().motion.reduce_motion.resolve(cx.reduce_motion());
        self._tick = (fps > 0. && !reduce).then(|| {
            cx.spawn_in(window, async move |this, cx| {
                loop {
                    let left = this.update_in(cx, |s, window, cx| {
                        // Behind another window too, as long as any of this one shows: a field that stops looks stuck.
                        if window.visibility() == WindowVisibility::Visible {
                            s.step(cx)
                        }
                        // Up to the field's next step, not a whole step from now: a timer always wakes a little late,
                        // and those bits would add up until a step is never drawn.
                        (1. - s.steps(fps).fract()) / f64::from(fps)
                    });
                    let Ok(left) = left else { break };
                    // An hour a step at most: a number past what a timer holds would panic.
                    let left = std::time::Duration::from_secs_f64(left.min(3600.));
                    cx.background_executor().timer(left).await;
                }
            })
        });
    }

    /// Starts, keeps or ends the film under the frame to match the wallpaper; reduce motion shows its still.
    fn play(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let reduce = cx.theme().motion.reduce_motion.resolve(cx.reduce_motion());
        let want = match &self.wallpaper {
            wallpaper::Shown::Film(file, _, still) if !reduce => Some((file.clone(), *still)),
            _ => None,
        };
        if want.as_ref().map(|(f, _)| f) == self.film.as_ref().map(|f| &f.player.file) {
            return;
        }
        if let Some(old) = self.film.take().and_then(|f| f.on_show) {
            let _ = window.drop_image(old);
        }
        let w = &self.look.ui.wallpaper;
        let player = want.and_then(|(file, still)| {
            let player = wallpaper::Player::start(&file, still, w);
            player.inspect_err(|e| log::warn!("wallpaper: {e}")).ok()
        });
        self.film = player.map(|player| Film {
            player,
            on_show: None,
            // The newest frame goes on show at the film's pace while the window is in front; behind others nobody
            // takes frames and ffmpeg waits.
            _reel: cx.spawn_in(window, async move |this, cx| {
                loop {
                    let fps = this.update_in(cx, |s, window, cx| {
                        if let Some(film) = &mut s.film
                            && window.is_window_active()
                            && let Some(next) = film.player.next()
                        {
                            if let Some(old) = film.on_show.replace(next) {
                                let _ = window.drop_image(old);
                            }
                            s.step(cx)
                        }
                        s.look.ui.wallpaper.fps.max(1.)
                    });
                    let Ok(fps) = fps else { break };
                    let wait = std::time::Duration::from_secs_f32(1. / fps);
                    cx.background_executor().timer(wait).await;
                }
            }),
        });
    }

    /// Shows the last word said anywhere, unless this window has shown it.
    fn show_said(&mut self, cx: &mut Context<Self>) {
        // Nothing said yet means no `Said` at all: the window may come to the front before the first word.
        let Some(crate::toast::Said(said, word)) = cx.try_global::<crate::toast::Said>() else {
            return;
        };
        let (said, word) = (*said, word.clone());
        if said <= self.toast.said() {
            return;
        }
        let wait = std::time::Duration::from_millis(self.look.ui.toast.ms);
        let timer = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            let _ = this.update(cx, |s, cx| s.toasted(crate::toast::Event::Over(said), cx));
        });
        self.toasted(crate::toast::Event::Say { said, word, timer }, cx);
    }

    /// The one place the toast changes.
    pub(super) fn toasted(&mut self, ev: crate::toast::Event<Task<()>>, cx: &mut Context<Self>) {
        let toast = std::mem::replace(&mut self.toast, crate::toast::Toast::Quiet { said: 0 });
        self.toast = toast.next(ev);
        cx.notify();
    }

    /// A setting changed: draw the design as it is now, here and in every pane.
    pub(super) fn wear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let side = self.look.ui.tabs.side;
        self.look = Look::new(live::design(cx), Screen::of(window, cx));
        self.look.apply(cx);
        self.chords = chords(&self.look);
        window.set_background_appearance(see_through(&self.look.ui.window));
        self.wallpaper = wallpaper::shown(&self.look.ui.wallpaper);
        self.play(window, cx);
        self.tick(window, cx);
        let source = self.look.frame_shader(self.wallpaper.is_picture());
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
        let held = self.closed.iter().flat_map(Closed::panes);
        for p in (self.tabs.iter().flat_map(|t| t.root.panes())).chain(held) {
            let (look, chords) = (self.look.clone(), grid_chords(&self.chords));
            p.update(cx, |p, cx| p.set_look(look, chords, cx));
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_keys_reach_the_program() {
        let (store, _) = scute_config::store::Store::load(None).expect("the bundled design parses");
        // A Mac's full screen has a chord of its own.
        let kept: &[(&str, &str)] = match std::env::consts::OS {
            "macos" => &[],
            _ => &[("fullscreen", "f11")],
        };
        for platform in [Platform::Mac, Platform::Other] {
            let (chords, bad) = store.design.ui.chords(platform);
            assert!(bad.is_empty(), "{bad:?}");
            let ours = grid_chords(&chords);
            let taken: Vec<_> = (ours.iter())
                .filter(|(_, c)| !(c.ctrl || c.shift || c.alt || c.super_))
                .map(|(n, c)| (n.as_str(), c.key.as_str()))
                .collect();
            assert_eq!(taken, kept);
        }
    }
}
