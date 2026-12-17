//! The window: our frame, the tab list and the sheet the active pane sits on. Every app key is an action named in
//! `ui.json`; `ACTIONS` maps each name to what it does.

use crate::look::{Look, hsla};
use crate::pane::{PaneEvent, TermPane};
use parallax::gpui::{
    App, AppContext, BackdropMaterial, Bounds, Context, CornerShape, CustomMaterial, Entity,
    FontWeight, Hsla, InteractiveElement, IntoElement, KeyDownEvent, ParentElement, Render, Role,
    ShaderId, SharedString, StatefulInteractiveElement, Styled, Task, Window, WindowBounds,
    WindowOptions, canvas, div, px, size,
};
use parallax::icons::icon;
use parallax::motion::chain::AnimateExt as _;
use parallax::prelude::*;
use parallax::widgets::{Root, Scaffold, Text, WindowChrome};
use parallax_style::aliases::{LoopExt as _, PING};
use parallax_style::layout_id::LayoutIdExt as _;
use parallax_style::transition::{Props, TransitionExt as _};
use seesaw_config::{Chord, Design, Platform, Rgb, Roles, mix};
use seesaw_session::{default_socket, open_best};
use std::cell::Cell;
use std::rc::Rc;

struct Tab {
    pane: Entity<TermPane>,
}

pub struct Seesaw {
    design: Design,
    theme: usize,
    look: Look,
    chords: Rc<Vec<(String, Chord)>>,
    tabs: Vec<Tab>,
    active: usize,
    tabs_open: bool,
    made: usize,
    /// The frame's material, once registered; `None` draws the frame colour.
    frame_shader: Option<ShaderId>,
    /// Steps the frame's field (ui.json `backdrop.fps`) while the window is in front.
    _tick: Option<Task<()>>,
    /// Where the body, the sheet and the pill landed last frame (`measure`).
    seen: Rc<Cell<[[f32; 4]; 3]>>,
}

type Action = fn(&mut Seesaw, &mut Window, &mut Context<Seesaw>);

/// Every app action by its name in `ui.json`'s `keys`. Add a row and a key binding to add one.
const ACTIONS: &[(&str, Action)] = &[
    ("newTab", |s, w, cx| s.new_tab(w, cx)),
    ("closeTab", |s, w, cx| s.close_tab(s.active, w, cx)),
    ("nextTab", |s, w, cx| s.select(s.active + 1, w, cx)),
    ("prevTab", |s, w, cx| {
        s.select(s.active + s.tabs.len().saturating_sub(1), w, cx)
    }),
    ("tabs", |s, _, cx| {
        s.tabs_open = !s.tabs_open;
        cx.notify()
    }),
    ("theme", |s, _, cx| s.set_theme(s.theme + 1, cx)),
    ("paste", |s, _, cx| s.with_pane(cx, |p, cx| p.paste(cx))),
    ("zoomIn", |s, _, cx| {
        s.with_pane(cx, |p, cx| p.zoom(0.1, cx))
    }),
    ("zoomOut", |s, _, cx| {
        s.with_pane(cx, |p, cx| p.zoom(-0.1, cx))
    }),
    ("zoomReset", |s, _, cx| {
        s.with_pane(cx, |p, cx| p.zoom(0.0, cx))
    }),
];

/// The type Seesaw is drawn in, bundled so it looks the same everywhere: Geist Plus for the interface, GeistMono Nerd
/// Font for the grid and the prompt's icons (SIL OFL 1.1 and MIT, assets/fonts).
const FONTS: &[&[u8]] = &[
    include_bytes!("../../../assets/fonts/GeistPlus-Regular.ttf"),
    include_bytes!("../../../assets/fonts/GeistPlus-Medium.ttf"),
    include_bytes!("../../../assets/fonts/GeistPlus-SemiBold.ttf"),
    include_bytes!("../../../assets/fonts/GeistPlus-Bold.ttf"),
    include_bytes!("../../../assets/fonts/GeistPlusRounded-Regular.ttf"),
    include_bytes!("../../../assets/fonts/GeistPlusRounded-Medium.ttf"),
    include_bytes!("../../../assets/fonts/GeistPlusRounded-SemiBold.ttf"),
    include_bytes!("../../../assets/fonts/GeistMonoNerdFontMono-Regular.otf"),
    include_bytes!("../../../assets/fonts/GeistMonoNerdFontMono-Medium.otf"),
    include_bytes!("../../../assets/fonts/GeistMonoNerdFontMono-Bold.otf"),
    include_bytes!("../../../assets/fonts/GeistMonoNerdFontMono-Italic.otf"),
    include_bytes!("../../../assets/fonts/GeistMonoNerdFontMono-BoldItalic.otf"),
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
    let design = match Design::defaults() {
        Ok(d) => d,
        Err(e) => {
            log::error!("the bundled design doesn't parse: {e}");
            return;
        }
    };
    let bounds = Bounds::centered(None, size(px(1180.), px(760.)), cx);
    let options = WindowChrome::Client.options(WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        app_id: Some("dev.seesaw.Seesaw".into()),
        ..Default::default()
    });
    let opened = cx.open_window(options, move |window, cx| {
        let app = cx.new(|cx| Seesaw::new(design, window, cx));
        cx.new(|cx| Root::new(app, window, cx))
    });
    cx.spawn(async move |_| {
        if let Err(e) = opened.await {
            log::error!("cannot open the window: {e:#}");
        }
    })
    .detach();
    cx.activate(true);
}

impl Seesaw {
    pub fn new(design: Design, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (chords, bad) = design.ui.chords(Platform::current());
        for b in bad {
            log::warn!("key binding not understood: {b}");
        }
        let look = Look::new(&design, 0, window.scale_factor());
        look.apply(cx);
        let mut this = Self {
            design,
            theme: 0,
            look,
            chords: Rc::new(chords),
            tabs: Vec::new(),
            active: 0,
            tabs_open: true,
            made: 0,
            frame_shader: cx
                .register_material_shader(include_str!("shaders/frame.wgsl"))
                .inspect_err(|e| log::warn!("frame shader: {e}"))
                .ok(),
            _tick: None,
            seen: Rc::new(Cell::new([[0.; 4]; 3])),
        };
        let fps = this.design.ui.backdrop.fps;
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

    fn new_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Each tab is its own Rex session for now (windows inside one session come with splits).
        let label = if self.made == 0 {
            "seesaw".to_owned()
        } else {
            format!("seesaw-{}", self.made + 1)
        };
        self.made += 1;
        let pane = match open_best(default_socket(), &label, 80, 24) {
            Ok(p) => p,
            Err(e) => {
                log::error!("no session: {e}");
                return;
            }
        };
        let (look, chords) = (self.look.clone(), self.chords.clone());
        let pane = cx.new(|cx| TermPane::new(pane, look, chords, cx));
        cx.observe(&pane, |_, _, cx| cx.notify()).detach();
        cx.subscribe_in(&pane, window, |s, _, ev: &PaneEvent, window, cx| match ev {
            PaneEvent::Action(name) => s.act(name, window, cx),
        })
        .detach();
        self.tabs.push(Tab { pane });
        self.select(self.tabs.len() - 1, window, cx);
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
        let focus = self.tabs[self.active].pane.read(cx).focus.clone();
        window.focus(&focus, cx);
        cx.notify();
    }

    fn set_theme(&mut self, i: usize, cx: &mut Context<Self>) {
        self.theme = i % self.design.themes.len().max(1);
        self.look = Look::new(&self.design, self.theme, self.look.scale);
        self.look.apply(cx);
        for t in &self.tabs {
            let look = self.look.clone();
            t.pane.update(cx, |p, cx| p.set_look(look, cx));
        }
        cx.notify();
    }

    fn with_pane(
        &mut self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut TermPane, &mut Context<TermPane>),
    ) {
        if let Some(t) = self.tabs.get(self.active) {
            t.pane.update(cx, f);
        }
    }

    fn act(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        match ACTIONS.iter().find(|(n, _)| *n == name) {
            Some((_, run)) => run(self, window, cx),
            None => log::info!("action {name} isn't built yet"),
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
}

/// Tab states by the program's own word (OSC 7501 or Rex): (state, colour, icon, pings). An empty icon is a dot. Add a
/// row to show a new state.
/// A program's icon by the first word of its tab title; anything else is a shell. Add a row to know a program.
const PROGRAMS: &[(&str, &str)] = &[
    ("claude", "sparkle"),
    ("codex", "sparkle"),
    ("vim", "pen"),
    ("nvim", "pen"),
    ("hx", "pen"),
    ("htop", "pulse"),
    ("btop", "pulse"),
    ("top", "pulse"),
    ("ssh", "globe"),
    ("git", "branch"),
    ("lazygit", "branch"),
    ("python", "code"),
    ("node", "code"),
    ("cargo", "package"),
    ("man", "book"),
];

const STATES: &[(&str, fn(&Roles) -> Rgb, &str, bool)] = &[
    ("working", |r| r.accent, "", true),
    ("blocked", |r| r.yellow, "", true),
    ("error", |r| r.red, "x", false),
    ("done", |r| r.green, "check", false),
];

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
        // Wubble's sidebar on our grid: rows 9 high on a pitch of 10, inset 3 on the left, an icon box of 4.
        let row_radius = g(3.);
        let wash = |a: f32| tint(r.ink, if light { a * 1.6 } else { a });
        let round = SharedString::from(ui.kind.round.clone());
        // Flat milky frost (the owner's Glassy "Milk"): no bezel, no bending, no rim, no dispersion. Its shadow is
        // traced by the frame, not drawn here.
        let milk = BackdropMaterial::frosted(24.)
            .bezel(0.)
            .ior(1.)
            .dispersion(0.)
            .shine(0.)
            .edge(0.)
            .shadow(0.)
            .tint(hsla(r.raised_hover))
            .milk(0.5)
            .fallback(hsla(r.raised));

        let tabs = self.tabs.iter().enumerate().map(|(i, t)| {
            let p = t.pane.read(cx);
            let on = i == self.active;
            let state = STATES.iter().find(|(s, ..)| *s == p.status.state);
            let (name, _) = p.names();
            let program = name
                .split_whitespace()
                .next()
                .unwrap_or_default()
                .to_ascii_lowercase();
            let program_icon = PROGRAMS
                .iter()
                .find(|(n, _)| *n == program)
                .map_or("terminal", |(_, i)| *i);
            let quiet = if on { r.ink2 } else { r.ink3 };
            let tone = state.map_or(quiet, |(_, f, ..)| f(&r));
            let glyph = match state {
                None => icon(program_icon).color(hsla(quiet)).into_any_element(),
                Some((_, _, name, _)) if !name.is_empty() => {
                    icon(*name).color(hsla(tone)).into_any_element()
                }
                _ => div()
                    .relative()
                    .size(px(6.))
                    .when(state.is_some_and(|s| s.3), |d| {
                        d.child(
                            div()
                                .absolute()
                                .inset_0()
                                .rounded_full()
                                .bg(hsla(tone))
                                .animate(("ping", i))
                                .animate_loop(&PING),
                        )
                    })
                    .child(div().relative().size_full().rounded_full().bg(hsla(tone)))
                    .into_any_element(),
            };
            let close_tab = cx.listener(move |s, _, window, cx| {
                cx.stop_propagation();
                s.close_tab(i, window, cx)
            });
            div()
                .id(("tab", i))
                .group("tab")
                .relative()
                .flex()
                .items_center()
                .gap(g(2.))
                .h(g(9.))
                .pl(g(3.))
                .pr(g(1.5))
                .rounded(row_radius)
                .corner_shape(squircle)
                .cursor_pointer()
                .font_family(round.clone())
                .when(!on, |d| d.hover(|d| d.bg(wash(0.045))))
                .role(Role::Tab)
                .aria_label(SharedString::from(name.clone()))
                .aria_selected(on)
                .on_click(cx.listener(move |s, _, window, cx| s.select(i, window, cx)))
                // The pill slides from the old tab to the new one: one layout id, two places.
                .when(on, |d| {
                    d.child(
                        div()
                            .absolute()
                            .inset_0()
                            .rounded(row_radius)
                            .corner_shape(squircle)
                            .backdrop(milk)
                            .child(measure(&self.seen, SEEN_PILL))
                            .layout_id("tab-pill")
                            .with_transition(spatial.clone()),
                    )
                })
                .child(
                    div()
                        .relative()
                        .flex_none()
                        .size(g(4.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(glyph),
                )
                .child(
                    div().relative().flex_1().min_w_0().child(
                        Text::body(name)
                            .truncate()
                            .text_color(hsla(if on { r.ink } else { r.ink2 }))
                            .font_weight(if on {
                                FontWeight::MEDIUM
                            } else {
                                FontWeight::NORMAL
                            }),
                    ),
                )
                .child(
                    div()
                        .id(("close", i))
                        .relative()
                        .flex_none()
                        .size(g(6.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(g(2.))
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
        });

        let new_tab = div()
            .id("new-tab")
            .flex()
            .items_center()
            .gap(g(2.))
            .h(g(9.))
            .pl(g(3.))
            .rounded(row_radius)
            .corner_shape(squircle)
            .cursor_pointer()
            .font_family(round.clone())
            .hover(|d| d.bg(wash(0.045)))
            .role(Role::Button)
            .aria_label("New tab")
            .on_click(cx.listener(|s, _, window, cx| s.new_tab(window, cx)))
            .child(
                div()
                    .flex_none()
                    .size(g(4.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon("plus").color(hsla(r.ink3))),
            )
            .child(Text::body("New tab").text_color(hsla(r.ink3)))
            .transition(Props::COLORS, hover.clone());

        let via = self
            .tabs
            .get(self.active)
            .map(|t| t.pane.read(cx).via())
            .unwrap_or("local");
        let status = div()
            .mt_auto()
            .flex()
            .items_center()
            .gap(g(2.))
            .h(g(9.))
            .pl(g(3.))
            .child(
                div()
                    .flex_none()
                    .size(g(4.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(div().size(px(6.)).rounded_full().bg(hsla(if via == "rex" {
                        r.green
                    } else {
                        r.ink3
                    }))),
            )
            .child(
                Text::caption(if via == "rex" { "Rex" } else { "Local shell" })
                    .text_color(hsla(r.ink3)),
            );

        // The tabs sit straight on the field (it calms under them); the rail slides, and what it holds keeps its
        // width, so nothing reflows while it moves.
        let rail_w = g(58.);
        let rail = div()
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
                    .children(tabs)
                    .child(new_tab)
                    .child(status),
            )
            .transition(Props::OPACITY | Props::SIZE, spatial.clone());

        // The field (shaders/frame.wgsl): the frame shows it whole and casts the traced shadows of the sheet and the
        // pill; the sheet carries it as faint dots on its ground. Each knows where it sits, so the two line up.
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
        let field = |top: Rgb,
                     bottom: Rgb,
                     light_vignette: [f32; 2],
                     dots: f32,
                     glyphs: f32,
                     six: [f32; 4],
                     seven: [f32; 4]| {
            self.frame_shader.map(|id| {
                let [t0, t1, t2, _] = rgba(top);
                let [b0, b1, b2, _] = rgba(bottom);
                CustomMaterial::new(id, hsla(top))
                    .param(0, [t0, t1, t2, unit])
                    .param(1, [b0, b1, b2, 1. / b.size.max(1.)])
                    .param(2, [light_vignette[0], light_vignette[1], b.fps, b.drift])
                    .param(3, tone(mix(top, r.ink, 0.5), dots))
                    .param(4, tone(r.ink2, glyphs))
                    .param(5, [b.dots, b.glyphs, ui.pane.radius, b.shadow])
                    .param(6, six)
                    .param(7, seven)
            })
        };
        let sheet_local = local(SEEN_SHEET);

        // The sheet: the terminal's ground. A backdrop draws under an element's background, so the sheet has none:
        // the field paints the ground itself. Its edge is its traced shadow, no line.
        let sheet = div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .rounded(px(ui.pane.radius))
            .corner_shape(squircle)
            .when_some(
                field(
                    r.ground,
                    r.ground,
                    [0., 0.],
                    b.sheet_dots,
                    0.,
                    [sheet_local[0], sheet_local[1], 0., 0.],
                    [0.; 4],
                ),
                |d, m| d.backdrop(m),
            )
            .overflow_hidden()
            .child(measure(&self.seen, SEEN_SHEET))
            .children(
                self.tabs
                    .get(self.active)
                    .map(|t| div().absolute().inset_0().flex().child(t.pane.clone())),
            );

        // The bar holds the rail's toggle, centred over the tabs' icons (bar inset 3 + half the toggle 4 = body inset
        // 2 + row inset 3 + half an icon 2 = 7 units), and the OS's window controls. Nothing else: where you are is
        // the tab's name.
        let toggle = div()
            .id("tabs-toggle")
            .size(g(8.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(row_radius)
            .corner_shape(squircle)
            .cursor_pointer()
            .hover(|d| d.bg(wash(0.07)))
            .role(Role::Button)
            .aria_label("Show or hide tabs")
            .on_click(cx.listener(|s, _, _, cx| {
                s.tabs_open = !s.tabs_open;
                cx.notify()
            }))
            .child(icon("sidebar").color(hsla(if self.tabs_open { r.ink2 } else { r.ink3 })))
            .transition(Props::COLORS, hover.clone());

        let body = div()
            .id("seesaw")
            .relative()
            .size_full()
            .flex()
            .gap(if self.tabs_open { g(2.) } else { px(0.) })
            .px(g(2.))
            .pb(g(2.))
            .font_family(SharedString::from(ui.kind.text.clone()))
            .text_color(hsla(r.ink))
            .on_key_down(cx.listener(|s, ev: &KeyDownEvent, window, cx| s.key(ev, window, cx)))
            .child(measure(&self.seen, SEEN_BODY))
            .child(rail)
            .child(sheet);

        let light_vignette = if light { [0.0, 0.05] } else { [0.03, 0.24] };
        let frame = field(
            r.frame,
            mix(r.frame, r.ground, 0.65),
            light_vignette,
            b.dot_strength,
            b.glyph_strength,
            sheet_local,
            local(SEEN_PILL),
        );
        // The Scaffold's own ground would cover the field (a backdrop draws under its element's background).
        Scaffold::new("seesaw-frame")
            .window_chrome(WindowChrome::Client)
            .fixed()
            .bg(parallax::gpui::transparent_black())
            .when_some(frame, |s, m| s.backdrop(m))
            .title_bar_child(toggle)
            .child(body)
    }
}
