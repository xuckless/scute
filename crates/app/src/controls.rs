//! Our own controls for the settings pane, built from primitives in the menus' vocabulary: the look's grid, squircles,
//! washes of ink for hover, the `well` ground for values. Each takes what it shows and hands changes back.

use crate::look::{Look, hsla};
use parallax::gpui::prelude::FluentBuilder as _;
use parallax::gpui::{
    AnyElement, App, Bounds, BoxShadow, ClickEvent, CornerShape, Div, ElementId, FontWeight,
    Global, InteractiveElement, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, ParentElement, PathBuilder, Pixels, Point, Role, SharedString, Stateful,
    StatefulInteractiveElement, Styled, StyledTransform as _, Toggled, Window, canvas, div,
    linear_color_stop, linear_gradient, point, px,
};
use parallax::icons::icon;
use parallax::prelude::ActiveTheme as _;
use parallax_style::layout_id::LayoutIdExt as _;
use parallax_style::transition::{Props, TransitionExt as _};
use scute_config::{Rgb, RowUi};
use std::cell::Cell;
use std::rc::Rc;

/// Where a control is drawn: on a page of the settings, or in the welcome, which keeps the controls it has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dress {
    Page,
    Welcome,
}

/// Reached with Tab and pressed with Enter or Space, with a ring of the accent inside it while the keyboard is on it.
pub fn reach(d: Stateful<Div>, look: &Look) -> Stateful<Div> {
    let ring = BoxShadow::new(px(0.), px(0.), hsla(look.roles.accent))
        .spread_radius(look.g(look.ui.settings.ring))
        .inset();
    d.tab_index(0).focus_visible(move |s| s.shadow(vec![ring]))
}

/// A row of a setting: washed under the pointer; the caller adds its name and what follows it.
pub fn line(id: impl Into<ElementId>, look: &Look, ui: &RowUi) -> Stateful<Div> {
    div()
        .id(id)
        .group("row")
        .min_h(look.g(ui.height))
        .px(look.g(ui.pad))
        .flex()
        .items_center()
        .gap(look.g(ui.gap))
        .rounded(look.g(ui.radius))
        .corner_shape(CornerShape::Continuous)
        .hover(|d| d.bg(look.wash(ui.hover)))
}

/// What a button on a page is for: it says how loud it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Plain,
    /// The question's answer that takes something away.
    Red,
    Quiet,
}

/// A button of words on a page, with an icon before them if it has one.
pub fn act(
    id: impl Into<ElementId>,
    look: &Look,
    (glyph, label): (Option<&'static str>, String),
    act: Act,
    press: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let (r, ui) = (&look.roles, &look.ui.settings.button);
    let over = look.wash(look.ui.settings.row.hover);
    let (ground, ink) = match act {
        Act::Plain => (look.raised(), r.ink),
        Act::Red => (hsla(r.red), r.ground),
        Act::Quiet => (look.wash(0.), r.ink2),
    };
    reach(div().id(id), look)
        .flex_none()
        .h(look.g(ui.height))
        .px(look.g(ui.pad))
        .flex()
        .items_center()
        .gap(look.g(ui.gap))
        .rounded(look.g(ui.radius))
        .corner_shape(CornerShape::Continuous)
        .font_family(SharedString::from(look.ui.kind.round.clone()))
        .when(act == Act::Red, |d| d.font_weight(FontWeight::MEDIUM))
        .text_color(hsla(ink))
        .bg(ground)
        .cursor_pointer()
        .hover(move |d| d.bg(ground.blend(over)))
        .active(|d| d.scale(ui.press))
        .role(Role::Button)
        .aria_label(SharedString::from(label.clone()))
        .on_click(move |ev, window, cx| {
            cx.stop_propagation();
            press(ev, window, cx)
        })
        .children(glyph.map(|name| icon(name).color(hsla(ink))))
        .child(label)
}

/// The segments of a choice of a few short words: (what it stands for, its words, whether it is the one).
pub fn segments<T: Clone + 'static>(
    id: SharedString,
    look: &Look,
    label: String,
    choices: Vec<(T, String, bool)>,
    pick: impl Fn(T, &mut Window, &mut App) + 'static,
    cx: &App,
) -> AnyElement {
    let (r, ui) = (&look.roles, &look.ui.settings.segment);
    let pick = Rc::new(pick);
    let at = choices.iter().position(|(.., on)| *on);
    let values: Vec<T> = choices.iter().map(|(v, ..)| v.clone()).collect();
    let step = pick.clone();
    let slide = cx.theme().motion.fast_spatial.clone();
    let row = reach(div().id(id.clone()), look)
        .flex_none()
        .flex()
        .p(look.g(ui.inset))
        .rounded(look.g(ui.radius[0]))
        .corner_shape(CornerShape::Continuous)
        .bg(hsla(r.well))
        .role(Role::RadioGroup)
        .aria_label(SharedString::from(label))
        // The arrows pick the one beside it.
        .on_key_down(move |ev, window, cx| {
            let to = match (ev.keystroke.key.as_str(), at) {
                ("left", Some(i)) => i.checked_sub(1),
                ("right", Some(i)) => Some(i + 1),
                ("left" | "right", None) => Some(0),
                (_, _) => return,
            };
            cx.stop_propagation();
            if let Some(v) = to.and_then(|i| values.get(i)) {
                step(v.clone(), window, cx)
            }
        })
        .children(
            choices
                .into_iter()
                .enumerate()
                .map(|(i, (value, words, on))| {
                    let pick = pick.clone();
                    div()
                        .id((id.clone(), i))
                        .relative()
                        .h(look.g(ui.height))
                        .px(look.g(ui.pad))
                        .flex()
                        .items_center()
                        .cursor_pointer()
                        .text_color(hsla(if on { r.ink } else { r.ink2 }))
                        .role(Role::RadioButton)
                        .aria_label(SharedString::from(words.clone()))
                        .aria_selected(on)
                        .on_click(move |_, window, cx| {
                            cx.stop_propagation();
                            pick(value.clone(), window, cx)
                        })
                        // What is chosen slides from one to the next.
                        .children(on.then(|| {
                            div()
                                .absolute()
                                .inset_0()
                                .rounded(look.g(ui.radius[1]))
                                .corner_shape(CornerShape::Continuous)
                                .bg(look.raised())
                                .layout_id(SharedString::from(format!("pill {id}")))
                                .with_transition(slide.clone())
                        }))
                        .child(div().relative().child(words))
                }),
        );
    // The pill moves inside the control, not with the page as it scrolls: this one follows its place at once.
    row.morph_layout(SharedString::from(format!("segments {id}")))
        .with_transition(crate::look::now())
        .into_any_element()
}

/// The slider: a groove filled with the accent up to `at` (0 to 1), a tick at `tick`, and a round knob that grows
/// under the pointer and while `held`. `press` gets the press and where the track is.
pub fn slider(
    id: SharedString,
    look: &Look,
    (at, tick): (f32, Option<f32>),
    held: bool,
    press: impl Fn(&MouseDownEvent, Bounds<Pixels>, &mut Window, &mut App) + 'static,
    cx: &App,
) -> Stateful<Div> {
    let (r, ui) = (&look.roles, &look.ui.settings.slider);
    let g = |n: f32| look.g(n);
    let seen: Rc<Cell<Bounds<Pixels>>> = Rc::default();
    let track = seen.clone();
    let groove = |colour| {
        div()
            .absolute()
            .left_0()
            .top(g((ui.height - ui.groove) / 2.))
            .h(g(ui.groove))
            .rounded_full()
            .bg(hsla(colour))
    };
    let knob = div()
        .id(SharedString::from(format!("knob {id}")))
        .absolute()
        .left(parallax::gpui::relative(at))
        .ml(g(-ui.knob / 2.))
        .top(g((ui.height - ui.knob) / 2.))
        .size(g(ui.knob))
        .rounded_full()
        .bg(hsla(r.ink))
        .group_hover("slider", |d| d.scale(ui.hover))
        .when(held, |d| d.scale(ui.press))
        .transition(Props::SCALE, cx.theme().motion.hover.clone());
    reach(div().id(id), look)
        .group("slider")
        .relative()
        .w(g(ui.width))
        .min_w(g(ui.least))
        .flex_shrink(1.)
        .h(g(ui.height))
        .rounded(g(ui.height / 4.))
        .cursor_pointer()
        .role(Role::Slider)
        .on_mouse_down(MouseButton::Left, move |ev, window, cx| {
            cx.stop_propagation();
            press(ev, seen.get(), window, cx)
        })
        .child(
            canvas(move |b, _, _| track.set(b), |_, _, _, _| {})
                .absolute()
                .size_full(),
        )
        .child(groove(r.line).right_0())
        .child(groove(r.accent).w(parallax::gpui::relative(at)))
        .children(tick.map(|t| {
            div()
                .absolute()
                .left(parallax::gpui::relative(t))
                .ml(g(-ui.tick[0] / 2.))
                .top(g(ui.tick_at))
                .w(g(ui.tick[0]))
                .h(g(ui.tick[1]))
                .rounded_full()
                .bg(hsla(r.ink3))
        }))
        .child(knob)
}

/// The switch on a page: a track that fills with the accent, and a knob that slides across it.
pub fn toggle(
    id: SharedString,
    look: &Look,
    label: String,
    on: bool,
    set: impl Fn(bool, &mut Window, &mut App) + 'static,
    cx: &App,
) -> AnyElement {
    let (r, ui) = (&look.roles, &look.ui.settings.switch);
    let g = |n: f32| look.g(n);
    let motion = &cx.theme().motion;
    let (track, knob, at) = match on {
        true => (r.accent, r.on_accent, ui.width - ui.knob - ui.inset),
        false => (r.line, r.ink2, ui.inset),
    };
    let toggled = if on { Toggled::True } else { Toggled::False };
    reach(div().id(id.clone()), look)
        .flex_none()
        .relative()
        .w(g(ui.width))
        .h(g(ui.height))
        .rounded_full()
        .bg(hsla(track))
        .cursor_pointer()
        .role(Role::Switch)
        .aria_label(SharedString::from(label))
        .aria_toggled(toggled)
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            set(!on, window, cx)
        })
        .child(
            div()
                .id(SharedString::from(format!("knob {id}")))
                .absolute()
                .top(g(ui.inset))
                .left(g(at))
                .size(g(ui.knob))
                .rounded_full()
                .bg(hsla(knob))
                .transition(Props::INSET | Props::COLORS, motion.fast_spatial.clone()),
        )
        .transition(Props::COLORS, motion.hover.clone())
        .into_any_element()
}

/// A glyph button, as the pane header's: an icon in a square that washes under the pointer.
pub fn glyph(
    id: impl Into<ElementId>,
    look: &Look,
    name: &'static str,
    label: impl Into<SharedString>,
    press: impl Fn(&mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .size(look.g(7.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(look.g(2.))
        .corner_shape(CornerShape::Continuous)
        .cursor_pointer()
        .hover(|d| d.bg(look.wash(0.08)))
        .active(|d| d.bg(look.wash(0.14)))
        .role(Role::Button)
        .aria_label(label)
        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            press(window, cx)
        })
        .child(icon(name).color(hsla(look.roles.ink3)))
}

/// A value's ground: the well, a field's height, its words on one line.
pub fn well(id: impl Into<ElementId>, look: &Look) -> Stateful<Div> {
    div()
        .id(id)
        .relative()
        .flex_none()
        .h(look.g(7.))
        .px(look.g(2.))
        .flex()
        .items_center()
        .gap(look.g(1.5))
        .rounded(look.g(2.))
        .corner_shape(CornerShape::Continuous)
        .bg(hsla(look.roles.well))
        .text_color(hsla(look.roles.ink))
        .cursor_pointer()
        .hover(|d| d.bg(hsla(look.roles.well).blend(look.wash(0.06))))
}

/// A button of words on the well: the main one in the accent, the others quieter. The caller adds what a press does.
pub fn button(id: impl Into<ElementId>, look: &Look, label: String, main: bool) -> Stateful<Div> {
    let r = &look.roles;
    well(id, look)
        .role(Role::Button)
        .aria_label(SharedString::from(label.clone()))
        .text_color(hsla(if main { r.accent } else { r.ink2 }))
        .when(main, |d| d.font_weight(FontWeight::MEDIUM))
        .child(label)
}

/// One of the rows' buttons, as the settings' page or the welcome has them.
pub fn pressed(
    id: SharedString,
    look: &Look,
    dress: Dress,
    (label, main): (String, bool),
    press: Box<dyn Fn(&mut App)>,
) -> Stateful<Div> {
    let press = move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
        cx.stop_propagation();
        press(cx)
    };
    match dress {
        Dress::Page => act(id, look, (None, label), Act::Plain, press),
        Dress::Welcome => button(id, look, label, main).on_click(press),
    }
}

/// A button of words with no ground, as a menu row's: a wash under the pointer. The caller adds what a press does.
pub fn plain(id: impl Into<ElementId>, look: &Look, label: String, main: bool) -> Stateful<Div> {
    let (r, m) = (&look.roles, &look.ui.menu);
    div()
        .id(id)
        .flex_none()
        .h(look.g(m.row))
        .px(look.g(m.pad_x))
        .flex()
        .items_center()
        .rounded(look.g(m.radius))
        .corner_shape(CornerShape::Continuous)
        .cursor_pointer()
        .hover(|d| d.bg(look.wash(m.hover)))
        .active(|d| d.bg(look.wash(m.press)))
        .role(Role::Button)
        .aria_label(SharedString::from(label.clone()))
        .text_color(hsla(if main { r.accent } else { r.ink2 }))
        .when(main, |d| d.font_weight(FontWeight::MEDIUM))
        .child(label)
}

/// A switch: a track that fills with the accent, and a knob that slides.
pub fn switch(
    id: impl Into<ElementId>,
    look: &Look,
    on: bool,
    set: impl Fn(bool, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let r = &look.roles;
    div()
        .id(id)
        .flex_none()
        .w(look.g(9.))
        .h(look.g(5.))
        .p(look.g(1.))
        .flex()
        .when(on, |d| d.justify_end())
        .rounded_full()
        .bg(if on { hsla(r.accent) } else { hsla(r.well) })
        .cursor_pointer()
        .role(Role::Switch)
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            set(!on, window, cx)
        })
        .child(div().size(look.g(3.)).rounded_full().bg(if on {
            hsla(r.on_accent)
        } else {
            hsla(r.ink3)
        }))
        .into_any_element()
}

/// A colour's swatch, a squircle of it.
pub fn swatch(look: &Look, c: Rgb, side: Pixels) -> Div {
    div()
        .flex_none()
        .size(side)
        .rounded(side * 0.3)
        .corner_shape(CornerShape::Continuous)
        .bg(hsla(c))
        .border(look.px(1.))
        .border_color(look.wash(0.12))
}

/// A cubic Bézier `[x1, y1, x2, y2]` drawn as its curve from (0, 0) to (1, 1), with its handles.
pub fn curve(
    look: &Look,
    b: [f32; 4],
    handles: bool,
    seen: Rc<Cell<Bounds<Pixels>>>,
) -> AnyElement {
    let (ink, accent, faint) = (
        hsla(look.roles.ink2),
        hsla(look.roles.accent),
        look.wash(0.2),
    );
    // The handles' hairline, the curve's stroke and the handles' knobs, on the look's grid.
    let (hair, stroke, side) = (look.px(1.), look.g(0.375), look.g(2.));
    canvas(
        move |bounds, _, _| {
            seen.set(bounds);
            bounds
        },
        move |_, bounds, window, _| {
            let at = |x: f32, y: f32| {
                point(
                    bounds.left() + bounds.size.width * x,
                    bounds.bottom() - bounds.size.height * y,
                )
            };
            let (from, to, a, c) = (at(0., 0.), at(1., 1.), at(b[0], b[1]), at(b[2], b[3]));
            let line = |p: Point<Pixels>, q: Point<Pixels>, width: Pixels| {
                let mut path = PathBuilder::stroke(width);
                path.move_to(p);
                path.line_to(q);
                path.build().ok()
            };
            if handles {
                for (p, q) in [(from, a), (to, c)] {
                    if let Some(path) = line(p, q, hair) {
                        window.paint_path(path, faint);
                    }
                }
            }
            let mut path = PathBuilder::stroke(stroke);
            path.move_to(from);
            path.cubic_bezier_to(to, a, c);
            if let Ok(path) = path.build() {
                window.paint_path(path, ink);
            }
            if handles {
                for p in [a, c] {
                    window.paint_quad(
                        parallax::gpui::fill(
                            Bounds::new(
                                point(p.x - side / 2., p.y - side / 2.),
                                parallax::gpui::size(side, side),
                            ),
                            accent,
                        )
                        .corner_radii(side / 2.),
                    );
                }
            }
        },
    )
    .size_full()
    .into_any_element()
}

/// Where a press or a drag lands inside `seen`, from 0 to 1 on each axis (y up when `up`).
pub fn spot(seen: &Cell<Bounds<Pixels>>, at: Point<Pixels>, up: bool) -> (f32, f32) {
    let b = seen.get();
    let x = (at.x - b.left()) / b.size.width.max(px(1.));
    let y = (at.y - b.top()) / b.size.height.max(px(1.));
    (
        x.clamp(0., 1.),
        if up {
            1. - y.clamp(0., 1.)
        } else {
            y.clamp(0., 1.)
        },
    )
}

/// The pad the button went down on and is still held over, so a drag begun elsewhere moves none.
struct Held(Option<ElementId>);
impl Global for Held {}

/// A surface pressed and dragged on: `drag` gets each place the pointer is at while the button pressed on it is down.
pub fn pad(
    id: impl Into<ElementId>,
    drag: impl Fn(Point<Pixels>, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let drag = Rc::new(drag);
    let press = drag.clone();
    let id = id.into();
    let (down, moved) = (id.clone(), id.clone());
    let release = |_: &MouseUpEvent, _: &mut Window, cx: &mut App| cx.set_global(Held(None));
    div()
        .id(id)
        .relative()
        .cursor_crosshair()
        .on_mouse_down(MouseButton::Left, move |ev: &MouseDownEvent, window, cx| {
            cx.stop_propagation();
            window.prevent_default();
            cx.set_global(Held(Some(down.clone())));
            press(ev.position, window, cx)
        })
        .on_mouse_up(MouseButton::Left, release)
        .on_mouse_up_out(MouseButton::Left, release)
        .on_mouse_move(move |ev: &MouseMoveEvent, window, cx| {
            let held = cx.try_global::<Held>().and_then(|h| h.0.as_ref());
            if ev.pressed_button == Some(MouseButton::Left) && held == Some(&moved) {
                drag(ev.position, window, cx)
            }
        })
}

/// The colour picker's two surfaces: saturation across and value up for the hue, and the hue strip under it.
/// `pick` gets the new (hue 0..360, saturation 0..1, value 0..1).
pub fn picker(
    look: &Look,
    hsv: [f32; 3],
    pick: impl Fn([f32; 3], &mut Window, &mut App) + 'static,
) -> AnyElement {
    let [h, s, v] = hsv;
    let pick = Rc::new(pick);
    let (square, strip) = (
        Rc::new(Cell::new(Bounds::default())),
        Rc::new(Cell::new(Bounds::default())),
    );
    let measure = |seen: Rc<Cell<Bounds<Pixels>>>| {
        canvas(move |b, _, _| seen.set(b), |_, _, _, _| {})
            .absolute()
            .size_full()
    };
    let hue = |h: f32| hsla(Rgb(hsv_rgb([h, 1., 1.])));
    let knob = |x: f32, y: f32| {
        div()
            .absolute()
            .left(parallax::gpui::relative(x))
            .top(parallax::gpui::relative(y))
            .ml(-look.g(1.5))
            .mt(-look.g(1.5))
            .size(look.g(3.))
            .rounded_full()
            .border(look.px(2.))
            .border_color(parallax::gpui::white())
    };
    let sv = {
        let (seen, pick) = (square.clone(), pick.clone());
        pad("picker-sv", move |at, window, cx| {
            let (x, y) = spot(&seen, at, true);
            pick([h, x, y], window, cx)
        })
    }
    .h(look.g(30.))
    .w_full()
    .rounded(look.g(2.))
    .corner_shape(CornerShape::Continuous)
    .overflow_hidden()
    .bg(hue(h))
    .child(measure(square))
    .child(div().absolute().size_full().bg(linear_gradient(
        90.,
        linear_color_stop(parallax::gpui::white(), 0.),
        linear_color_stop(parallax::gpui::white().opacity(0.), 1.),
    )))
    .child(div().absolute().size_full().bg(linear_gradient(
        180.,
        linear_color_stop(parallax::gpui::black().opacity(0.), 0.),
        linear_color_stop(parallax::gpui::black(), 1.),
    )))
    .child(knob(s, 1. - v));
    // Six spans of two stops each make the hue wheel unrolled.
    let spans = (0..6).map(|i| {
        let (a, b) = (i as f32 * 60., (i + 1) as f32 * 60.);
        div().flex_1().h_full().bg(linear_gradient(
            90.,
            linear_color_stop(hue(a), 0.),
            linear_color_stop(hue(b), 1.),
        ))
    });
    let bar = {
        let seen = strip.clone();
        pad("picker-hue", move |at, window, cx| {
            let (x, _) = spot(&seen, at, false);
            pick([x * 360., s, v], window, cx)
        })
    }
    .h(look.g(4.))
    .w_full()
    .flex()
    .rounded(look.g(1.))
    .corner_shape(CornerShape::Continuous)
    .overflow_hidden()
    .children(spans)
    .child(measure(strip))
    .child(knob(h / 360., 0.5));
    div()
        .w(look.g(64.))
        .flex()
        .flex_col()
        .gap(look.g(2.))
        .child(sv)
        .child(bar)
        .into_any_element()
}

/// Red, green and blue from hue (0..360), saturation and value (0..1).
pub fn hsv_rgb([h, s, v]: [f32; 3]) -> [u8; 3] {
    let c = v * s;
    let h = (h.rem_euclid(360.)) / 60.;
    let x = c * (1. - (h % 2. - 1.).abs());
    let (r, g, b) = match h as u32 {
        0 => (c, x, 0.),
        1 => (x, c, 0.),
        2 => (0., c, x),
        3 => (0., x, c),
        4 => (x, 0., c),
        _ => (c, 0., x),
    };
    let m = v - c;
    [r, g, b].map(|u| ((u + m) * 255.).round().clamp(0., 255.) as u8)
}

/// Hue (0..360), saturation and value (0..1) from red, green and blue.
pub fn rgb_hsv(rgb: [u8; 3]) -> [f32; 3] {
    let [r, g, b] = rgb.map(|u| u as f32 / 255.);
    let max = r.max(g).max(b);
    let d = max - r.min(g).min(b);
    let h = match () {
        _ if d == 0. => 0.,
        _ if max == r => 60. * ((g - b) / d).rem_euclid(6.),
        _ if max == g => 60. * ((b - r) / d + 2.),
        _ => 60. * ((r - g) / d + 4.),
    };
    [h, if max == 0. { 0. } else { d / max }, max]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_round_trip() {
        let table = [
            [0, 0, 0],
            [255, 255, 255],
            [255, 0, 0],
            [0, 255, 0],
            [0, 0, 255],
            [140, 203, 255],
            [3, 10, 34],
            [237, 178, 122],
        ];
        for rgb in table {
            assert_eq!(hsv_rgb(rgb_hsv(rgb)), rgb, "{rgb:?}");
        }
    }
}
