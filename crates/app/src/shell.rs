//! The window: our frame, the tab list and the sheet the active pane sits on. Every app key is an action named in
//! `ui.json`; `ACTIONS` maps each name to what it does.

use crate::look::{Look, caps, hsla};
use crate::pane::{Life, PaneEvent, TermPane};
use parallax::gpui::{
    App, AppContext, BackdropMaterial, Bounds, BoxShadow, Context, CornerShape, CustomMaterial,
    Entity, FontWeight, Hsla, InteractiveElement, IntoElement, KeyDownEvent, ParentElement, Render,
    Role, ShaderId, SharedString, StatefulInteractiveElement, Styled, Task, Window, WindowBounds,
    WindowOptions, div, linear_color_stop, linear_gradient, point, px, size,
};
use parallax::icons::icon;
use parallax::motion::chain::AnimateExt as _;
use parallax::prelude::*;
use parallax::widgets::{Root, Scaffold, Space, Text, WindowChrome};
use parallax_style::aliases::{LoopExt as _, PING};
use parallax_style::layout_id::LayoutIdExt as _;
use parallax_style::transition::{Props, TransitionExt as _};
use seesaw_config::{Chord, Design, Platform, Rgb, Roles, mix};
use seesaw_session::{default_socket, open_best};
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

/// A raised surface's light: the look's shadow under it and a bright hairline along its top edge, the gloss.
fn lit(shadow: &[BoxShadow], light: bool) -> Vec<BoxShadow> {
    let mut s = shadow.to_vec();
    s.push(BoxShadow {
        color: Hsla {
            a: if light { 0.8 } else { 0.06 },
            ..parallax::gpui::white()
        },
        offset: point(px(0.), px(1.)),
        blur_radius: px(0.),
        spread_radius: px(0.),
        inset: true,
    });
    s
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
        let inline = Space::Inline.px(window, cx);
        let tight = Space::Tight.px(window, cx);
        let related = Space::Related.px(window, cx);
        let rail_w = px((f32::from(ui.tabs.cols) * ui.kind.size * 0.6).round());
        let hover = theme.motion.hover.clone();
        let spatial = theme.motion.fast_spatial.clone();
        let squircle = CornerShape::Continuous;
        let row_radius = theme.radius.md;
        let mono = SharedString::from(ui.kind.mono.clone());
        let hairline = |a: f32| tint(r.ink, if light { a * 1.6 } else { a });
        // Glass over the living frame: clear, a breath of the ground, a bright rim. Solid ground where glass can't.
        let glass = |milk: f32| {
            BackdropMaterial::glass()
                .tint(hsla(r.ground))
                .milk(milk)
                .shadow(0.16)
                .fallback(hsla(r.raised))
        };

        let tabs = self.tabs.iter().enumerate().map(|(i, t)| {
            let p = t.pane.read(cx);
            let on = i == self.active;
            let state = STATES.iter().find(|(s, ..)| *s == p.status.state);
            let (name, under) = p.names();
            let program = name
                .split_whitespace()
                .next()
                .unwrap_or_default()
                .to_ascii_lowercase();
            let program_icon = PROGRAMS
                .iter()
                .find(|(n, _)| *n == program)
                .map_or("terminal", |(_, i)| *i);
            let note = match &p.life {
                Life::Running if !p.status.message.is_empty() => p.status.message.clone(),
                Life::Running => under,
                Life::Exited(code) => {
                    format!("exited {}", code.map_or("?".into(), |c| c.to_string()))
                }
                Life::Closed(why) => why.clone(),
            };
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
                .gap(tight)
                .min_h(theme.size.min_touch_target)
                .pl(related)
                .pr(inline)
                .py(inline)
                .rounded(row_radius)
                .corner_shape(squircle)
                .cursor_pointer()
                .when(!on, |d| d.hover(|d| d.bg(hairline(0.045))))
                .role(Role::Tab)
                .aria_label(SharedString::from(p.names().0))
                .aria_selected(on)
                .on_click(cx.listener(move |s, _, window, cx| s.select(i, window, cx)))
                // The pill and its accent tick slide from the old tab to the new one: one layout id, two places.
                .when(on, |d| {
                    d.child(
                        div()
                            .absolute()
                            .inset_0()
                            .rounded(row_radius)
                            .corner_shape(squircle)
                            .backdrop(glass(0.35))
                            .border_1()
                            .border_color(hairline(0.08))
                            .shadow(lit(&theme.shadow.sm, light))
                            .child(
                                div()
                                    .absolute()
                                    .left(px(0.))
                                    .top(px(12.))
                                    .bottom(px(12.))
                                    .w(px(2.))
                                    .rounded_full()
                                    .bg(hsla(r.accent)),
                            )
                            .layout_id("tab-pill")
                            .with_transition(spatial.clone()),
                    )
                })
                .child(
                    div().relative().flex_none().w(px(16.)).child(
                        Text::caption(format!("{}", i + 1))
                            .font_family(mono.clone())
                            .text_color(hsla(if on { r.accent } else { r.ink3 })),
                    ),
                )
                .child(
                    div()
                        .relative()
                        .flex_none()
                        .size(px(16.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(glyph),
                )
                .child(
                    div()
                        .relative()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(
                            Text::body(name)
                                .truncate()
                                .text_color(hsla(if on { r.ink } else { r.ink2 }))
                                .font_weight(if on {
                                    FontWeight::MEDIUM
                                } else {
                                    FontWeight::NORMAL
                                }),
                        )
                        .when(ui.tabs.last_line && !note.is_empty(), |d| {
                            d.child(
                                Text::caption(note)
                                    .truncate()
                                    .font_family(mono.clone())
                                    .text_color(hsla(r.ink3)),
                            )
                        }),
                )
                .child(
                    div()
                        .id(("close", i))
                        .relative()
                        .flex_none()
                        .size(px(20.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(theme.radius.sm)
                        .corner_shape(squircle)
                        .opacity(0.)
                        .group_hover("tab", |d| d.opacity(1.))
                        .hover(|d| d.bg(hairline(0.08)))
                        .role(Role::Button)
                        .aria_label("Close tab")
                        .on_click(close_tab)
                        .child(icon("x").color(hsla(r.ink3)))
                        .transition(Props::OPACITY | Props::COLORS, hover.clone()),
                )
                .transition(Props::COLORS, hover.clone())
                .starting_style(|s| s.opacity(0.))
        });

        let keycap = |cap: String| {
            div()
                .px(inline)
                .rounded(theme.radius.sm)
                .corner_shape(squircle)
                .border_1()
                .border_color(hairline(0.1))
                .bg(hairline(0.03))
                .shadow(lit(&[], light))
                .child(
                    Text::caption(cap)
                        .font_family(mono.clone())
                        .text_color(hsla(r.ink3)),
                )
        };
        let new_tab = div()
            .id("new-tab")
            .group("new")
            .relative()
            .flex()
            .items_center()
            .gap(tight)
            .min_h(theme.size.min_touch_target)
            .pl(related)
            .pr(inline)
            .rounded(row_radius)
            .corner_shape(squircle)
            .cursor_pointer()
            .hover(|d| d.bg(hairline(0.045)))
            .role(Role::Button)
            .aria_label("New tab")
            .on_click(cx.listener(|s, _, window, cx| s.new_tab(window, cx)))
            .child(div().flex_none().w(px(16.)))
            .child(
                div()
                    .flex_none()
                    .size(px(16.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon("plus").color(hsla(r.ink3))),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(Text::muted("New tab").truncate()),
            )
            .child(
                div()
                    .id("new-caps")
                    .absolute()
                    .right(inline)
                    .flex()
                    .gap(px(2.))
                    .opacity(0.)
                    .group_hover("new", |d| d.opacity(1.))
                    .children(caps(&self.chords, "newTab").into_iter().map(keycap))
                    .transition(Props::OPACITY, hover.clone()),
            )
            .transition(Props::COLORS, hover.clone());

        let heading = div()
            .flex()
            .items_center()
            .justify_between()
            .px(tight)
            .pb(inline)
            .child(
                Text::caption("SESSIONS")
                    .font_family(mono.clone())
                    .text_color(hsla(r.ink3)),
            )
            .child(
                Text::caption(format!("{:02}", self.tabs.len()))
                    .font_family(mono.clone())
                    .text_color(hsla(r.ink3)),
            );

        // The themes as swatches: each one's ground with its accent at the heart; the one in use is ringed in accent.
        let swatches = self.design.themes.iter().enumerate().map(|(i, t)| {
            let tr = t.roles();
            let on = i == self.theme;
            div()
                .id(("swatch", i))
                .size(px(18.))
                .p(px(2.))
                .rounded(px(6.))
                .corner_shape(squircle)
                .border_1()
                .border_color(if on { hsla(r.accent) } else { tint(r.ink, 0.) })
                .hover(|d| d.border_color(hairline(0.3)))
                .cursor_pointer()
                .role(Role::RadioButton)
                .aria_label(SharedString::from(t.name.clone()))
                .aria_selected(on)
                .on_click(cx.listener(move |s, _, _, cx| s.set_theme(i, cx)))
                .child(
                    div()
                        .size_full()
                        .rounded(px(4.))
                        .corner_shape(squircle)
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(hsla(tr.ground))
                        .border_1()
                        .border_color(tint(tr.ink, 0.18))
                        .child(div().size(px(4.)).rounded_full().bg(hsla(tr.accent))),
                )
                .transition(Props::COLORS, hover.clone())
        });
        let via = self
            .tabs
            .get(self.active)
            .map(|t| t.pane.read(cx).via())
            .unwrap_or("local");
        let footer = div()
            .mt_auto()
            .flex()
            .items_center()
            .justify_between()
            .px(tight)
            .pb(tight)
            .child(div().flex().gap(px(2.)).children(swatches))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(inline)
                    .child(div().size(px(5.)).rounded_full().bg(hsla(if via == "rex" {
                        r.green
                    } else {
                        r.ink3
                    })))
                    .child(
                        Text::caption(via)
                            .font_family(mono.clone())
                            .text_color(hsla(r.ink3)),
                    ),
            );

        // The rail slides; what it holds keeps its width, so nothing reflows while it moves.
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
                    .gap(px(2.))
                    .pt(tight)
                    .child(heading)
                    .children(tabs)
                    .child(new_tab)
                    .child(footer),
            )
            .transition(Props::OPACITY | Props::SIZE, spatial.clone());

        // The living field (shaders/frame.wgsl), one for the window: the frame shows it whole, the sheet only as faint
        // dots, each told where it sits so the two line up. It calms under the rail so its labels stay quiet.
        let b = &ui.backdrop;
        let unit = window.scale_factor().round().max(1.);
        let bar_h = f32::from(theme.layout.scaffold.title_bar_height);
        let sheet_at = [
            if self.tabs_open {
                f32::from(rail_w) + f32::from(related) * 2.
            } else {
                f32::from(related)
            },
            bar_h,
        ];
        let field =
            |top: Rgb, bottom: Rgb, at: [f32; 2], look: [f32; 2], dots: f32, glyphs: f32| {
                self.frame_shader.map(|id| {
                    let [x, y] = at;
                    CustomMaterial::new(id, hsla(top))
                        .param(0, [rgba(top)[0], rgba(top)[1], rgba(top)[2], x])
                        .param(1, [rgba(bottom)[0], rgba(bottom)[1], rgba(bottom)[2], y])
                        .param(2, [look[0], look[1], 1. / b.size.max(1.), unit])
                        .param(3, tone(mix(top, r.ink, 0.5), dots))
                        .param(4, tone(r.ink2, glyphs))
                        .param(5, [b.fps, b.drift, b.dots, b.glyphs])
                        .param(
                            6,
                            if self.tabs_open {
                                [0., bar_h, sheet_at[0], 9999.]
                            } else {
                                [-999., 0., 0., 0.]
                            },
                        )
                        .param(7, tone(r.accent, b.accent))
                })
            };

        // The sheet: the terminal's ground, lifted off the frame by the look's deepest shadow, edged and lit.
        let sheet = div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .rounded(px(ui.pane.radius))
            .corner_shape(squircle)
            .bg(hsla(r.ground))
            .when_some(
                field(r.ground, r.ground, sheet_at, [0., 0.], b.sheet_dots, 0.),
                |d, m| d.backdrop(m),
            )
            .border_1()
            .border_color(hairline(0.09))
            .shadow(lit(&theme.shadow.lg, light))
            .overflow_hidden()
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(px(56.))
                    .bg(linear_gradient(
                        180.,
                        linear_color_stop(hairline(if light { 0.0 } else { 0.022 }), 0.),
                        linear_color_stop(tint(r.ink, 0.), 1.),
                    )),
            )
            .children(
                self.tabs
                    .get(self.active)
                    .map(|t| div().absolute().inset_0().flex().child(t.pane.clone())),
            );

        // The bar: the rail's toggle, then where you are, in the middle, on a glass capsule.
        let (host, path, grid) = self
            .tabs
            .get(self.active)
            .map(|t| {
                let p = t.pane.read(cx);
                let (host, path) = p.whereabouts();
                (host, path, p.grid)
            })
            .unwrap_or_default();
        let parts: Vec<String> = path
            .split('/')
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect();
        let last = parts.len().saturating_sub(1);
        let crumbs = parts.into_iter().enumerate().flat_map(|(i, part)| {
            let sep = (i > 0).then(|| icon("chevron-right").color(hsla(r.ink3)).into_any_element());
            let word = Text::caption(part)
                .font_family(mono.clone())
                .text_color(hsla(if i == last { r.ink } else { r.ink2 }))
                .into_any_element();
            sep.into_iter().chain([word])
        });
        let dot = || div().size(px(3.)).rounded_full().bg(hairline(0.3));
        let capsule = div()
            .flex()
            .items_center()
            .gap(inline)
            .h(px(26.))
            .px(related)
            .rounded_full()
            .backdrop(glass(0.2))
            .border_1()
            .border_color(hairline(0.08))
            .shadow(lit(&theme.shadow.sm, light))
            .child(icon("terminal").color(hsla(r.accent)))
            .when(!host.is_empty(), |d| {
                d.child(
                    Text::caption(host)
                        .font_family(mono.clone())
                        .text_color(hsla(r.ink3)),
                )
                .child(dot())
            })
            .children(crumbs)
            .when(grid.0 > 0, |d| {
                d.child(dot()).child(
                    Text::caption(format!("{}×{}", grid.0, grid.1))
                        .font_family(mono.clone())
                        .text_color(hsla(r.ink3)),
                )
            });
        let toggle = div()
            .id("tabs-toggle")
            .size(px(28.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(theme.radius.md)
            .corner_shape(squircle)
            .cursor_pointer()
            .hover(|d| d.bg(hairline(0.06)))
            .role(Role::Button)
            .aria_label("Show or hide tabs")
            .on_click(cx.listener(|s, _, _, cx| {
                s.tabs_open = !s.tabs_open;
                cx.notify()
            }))
            .child(icon("sidebar").color(hsla(if self.tabs_open { r.ink2 } else { r.ink3 })))
            .transition(Props::COLORS, hover.clone());
        let bar = div()
            .flex_1()
            .h_full()
            .flex()
            .items_center()
            .child(div().w(px(96.)).pl(inline).flex().child(toggle))
            .child(div().flex_1().flex().justify_center().child(capsule))
            .child(div().w(px(96.)));

        let body = div()
            .id("seesaw")
            .size_full()
            .flex()
            .gap(if self.tabs_open { related } else { px(0.) })
            .p(related)
            .pt(px(0.))
            .font_family(SharedString::from(ui.kind.text.clone()))
            .text_color(hsla(r.ink))
            .on_key_down(cx.listener(|s, ev: &KeyDownEvent, window, cx| s.key(ev, window, cx)))
            .child(rail)
            .child(sheet);

        let (light_amount, vignette) = if light { (0.0, 0.05) } else { (0.03, 0.24) };
        let frame = field(
            r.frame,
            mix(r.frame, r.ground, 0.65),
            [0., 0.],
            [light_amount, vignette],
            b.dot_strength,
            b.glyph_strength,
        );
        Scaffold::new("seesaw-frame")
            .window_chrome(WindowChrome::Client)
            .fixed()
            .when_some(frame, |s, m| s.backdrop(m))
            .title_bar_child(bar)
            .child(body)
    }
}
