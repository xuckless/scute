//! The window: our frame, the tab list and the sheet the active pane sits on. Every app key is an action named in
//! `ui.json`; `ACTIONS` maps each name to what it does.

use crate::look::{Look, hsla};
use crate::pane::{Life, PaneEvent, TermPane};
use parallax::gpui::{
    App, AppContext, Bounds, BoxShadow, Context, CornerShape, Entity, FontWeight, Hsla,
    InteractiveElement, IntoElement, KeyDownEvent, ParentElement, Render, SharedString,
    StatefulInteractiveElement, Styled, Window, WindowBounds, WindowOptions, div,
    linear_color_stop, linear_gradient, point, px, size,
};
use parallax::icons::icon;
use parallax::motion::chain::AnimateExt as _;
use parallax::prelude::*;
use parallax::widgets::{Button, ButtonVariant, Root, Scaffold, WindowChrome};
use parallax_style::aliases::{LoopExt as _, PULSE};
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
    ("theme", |s, _, cx| s.next_theme(cx)),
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

/// The type Seesaw is drawn in, bundled so it looks the same everywhere (Geist, SIL OFL 1.1: assets/fonts/OFL.txt).
const FONTS: &[&[u8]] = &[
    include_bytes!("../../../assets/fonts/GeistMono-Regular.ttf"),
    include_bytes!("../../../assets/fonts/GeistMono-Italic.ttf"),
    include_bytes!("../../../assets/fonts/GeistMono-Bold.ttf"),
    include_bytes!("../../../assets/fonts/GeistMono-BoldItalic.ttf"),
    include_bytes!("../../../assets/fonts/Geist-Regular.ttf"),
    include_bytes!("../../../assets/fonts/Geist-Medium.ttf"),
    include_bytes!("../../../assets/fonts/Geist-Bold.ttf"),
];

pub fn open(cx: &mut App) {
    if let Err(e) = cx.text_system().add_fonts(
        FONTS
            .iter()
            .map(|f| std::borrow::Cow::Borrowed(*f))
            .collect(),
    ) {
        log::warn!("bundled fonts: {e:#}");
    }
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
    fn new(design: Design, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (chords, bad) = design.ui.chords(Platform::current());
        for b in bad {
            log::warn!("key binding not understood: {b}");
        }
        let look = Look::new(&design, 0);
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
        };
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

    fn next_theme(&mut self, cx: &mut Context<Self>) {
        self.theme = (self.theme + 1) % self.design.themes.len().max(1);
        self.look = Look::new(&self.design, self.theme);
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

/// The dot beside a tab, by the program's own word for its state. Add a row to colour a new state; the first row
/// pulses while it lasts.
const TONES: &[(&str, fn(&Roles) -> Rgb)] = &[
    ("working", |r| r.accent),
    ("blocked", |r| r.yellow),
    ("error", |r| r.red),
    ("done", |r| r.green),
];

/// A raised surface's light: the look's shadow under it and a thin bright line along its top edge, the gloss.
fn lit(shadow: &[BoxShadow], light: bool) -> Vec<BoxShadow> {
    let edge = Hsla {
        a: if light { 0.7 } else { 0.07 },
        ..parallax::gpui::white()
    };
    let mut s = shadow.to_vec();
    s.push(BoxShadow {
        color: edge,
        offset: point(px(0.), px(1.)),
        blur_radius: px(0.),
        spread_radius: px(0.),
        inset: true,
    });
    s
}

impl Render for Seesaw {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let r = self.look.roles.clone();
        let light = self.look.light;
        let ui = self.look.ui.clone();
        let gap = px(ui.pane.gap);
        let radius = px(ui.pane.radius);
        let rail_w = px(f32::from(ui.tabs.cols) * ui.kind.size * 0.6);
        let hover = theme.motion.hover.clone();
        let spatial = theme.motion.fast_spatial.clone();
        let squircle = CornerShape::Continuous;

        let tabs = self.tabs.iter().enumerate().map(|(i, t)| {
            let p = t.pane.read(cx);
            let on = i == self.active;
            let tone = TONES
                .iter()
                .find(|(s, _)| *s == p.status.state)
                .map(|(_, f)| f(&r));
            let note = match &p.life {
                Life::Running => (!p.status.message.is_empty()).then(|| p.status.message.clone()),
                Life::Exited(code) => Some(format!(
                    "exited {}",
                    code.map_or("?".into(), |c| c.to_string())
                )),
                Life::Closed(why) => Some(why.clone()),
            };
            let dot = div()
                .size(px(6.))
                .rounded_full()
                .flex_none()
                .bg(hsla(tone.unwrap_or(r.ink3)));
            let dot = if p.status.state == TONES[0].0 {
                dot.animate(("dot", i))
                    .animate_loop(&PULSE)
                    .into_any_element()
            } else {
                dot.into_any_element()
            };
            div()
                .id(("tab", i))
                .relative()
                .flex()
                .flex_col()
                .justify_center()
                .min_h(px(26.))
                .px(px(9.))
                .py(px(4.))
                .rounded(px(7.))
                .corner_shape(squircle)
                .cursor_pointer()
                .text_sm()
                .text_color(hsla(if on { r.ink } else { r.ink2 }))
                .hover(|d| d.text_color(hsla(r.ink)))
                .on_click(cx.listener(move |s, _, window, cx| s.select(i, window, cx)))
                // The pill slides from the old tab to the new one: one layout id, two places.
                .when(on, |d| {
                    d.child(
                        div()
                            .absolute()
                            .inset_0()
                            .rounded(px(7.))
                            .corner_shape(squircle)
                            .bg(linear_gradient(
                                180.,
                                linear_color_stop(hsla(r.raised_hover), 0.),
                                linear_color_stop(hsla(r.raised), 1.),
                            ))
                            .border_1()
                            .border_color(hsla(r.line))
                            .shadow(lit(&theme.shadow.sm, light))
                            .layout_id("tab-pill")
                            .with_transition(spatial.clone()),
                    )
                })
                .child(
                    div()
                        .relative()
                        .flex()
                        .items_center()
                        .gap(px(7.))
                        .child(dot)
                        .child(
                            div()
                                .flex_1()
                                .truncate()
                                .font_weight(if on {
                                    FontWeight::MEDIUM
                                } else {
                                    FontWeight::NORMAL
                                })
                                .child(SharedString::from(p.title())),
                        ),
                )
                .when_some(note.filter(|_| ui.tabs.last_line), |d, note| {
                    d.child(
                        div()
                            .relative()
                            .pl(px(13.))
                            .truncate()
                            .text_xs()
                            .text_color(hsla(r.ink3))
                            .child(SharedString::from(note)),
                    )
                })
                .transition(Props::COLORS, hover.clone())
                .starting_style(|s| s.opacity(0.))
        });

        let rail = div()
            .id("rail")
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(1.))
            .overflow_hidden()
            .w(if self.tabs_open { rail_w } else { px(0.) })
            .opacity(if self.tabs_open { 1. } else { 0. })
            .children(tabs)
            .child(
                div().mt(px(4.)).child(
                    Button::new("new-tab")
                        .variant(ButtonVariant::Ghost)
                        .on_click(cx.listener(|s, _, window, cx| s.new_tab(window, cx)))
                        .child(icon("plus").size(px(13.)).color(hsla(r.ink3)))
                        .child(div().text_sm().text_color(hsla(r.ink3)).child("New tab")),
                ),
            )
            .transition(Props::OPACITY | Props::SIZE, spatial.clone());

        // The sheet: the terminal's ground, raised off the frame by the look's deepest shadow, edged and lit.
        let sheet = div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .rounded(radius)
            .corner_shape(squircle)
            .bg(hsla(r.ground))
            .border_1()
            .border_color(hsla(r.line))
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
                        linear_color_stop(
                            Hsla {
                                a: if light { 0.5 } else { 0.035 },
                                ..parallax::gpui::white()
                            },
                            0.,
                        ),
                        linear_color_stop(
                            Hsla {
                                a: 0.,
                                ..parallax::gpui::white()
                            },
                            1.,
                        ),
                    )),
            )
            .children(self.tabs.get(self.active).map(|t| t.pane.clone()));

        let title = self
            .tabs
            .get(self.active)
            .map(|t| t.pane.read(cx).title())
            .unwrap_or_default();
        let bar = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .pl(px(8.))
            .child(
                Button::new("tabs-toggle")
                    .variant(ButtonVariant::Ghost)
                    .on_click(cx.listener(|s, _, _, cx| {
                        s.tabs_open = !s.tabs_open;
                        cx.notify()
                    }))
                    .child(icon("sidebar").size(px(15.)).color(hsla(r.ink2))),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(hsla(r.ink2))
                    .truncate()
                    .child(SharedString::from(title)),
            );

        let body = div()
            .id("seesaw")
            .size_full()
            .flex()
            .gap(if self.tabs_open { gap } else { px(0.) })
            .p(gap)
            .pt(px(2.))
            .bg(linear_gradient(
                180.,
                linear_color_stop(hsla(r.frame), 0.),
                linear_color_stop(hsla(mix(r.frame, r.ground, 0.5)), 1.),
            ))
            .font_family(SharedString::from(ui.kind.text.clone()))
            .text_color(hsla(r.ink))
            .on_key_down(cx.listener(|s, ev: &KeyDownEvent, window, cx| s.key(ev, window, cx)))
            .child(rail)
            .child(sheet);

        Scaffold::new("seesaw-frame")
            .window_chrome(WindowChrome::Client)
            .fixed()
            .title_bar_child(bar)
            .child(body)
    }
}
