//! A number: its slider and its field, and how it is written. The welcome keeps the one well it has.

use super::Settings;
use super::mode::{Event, Mode};
use crate::controls::{Dress, reach, slider, well};
use crate::live;
use crate::look::hsla;
use parallax::gpui::{
    AnyElement, App, ClickEvent, Context, CornerShape, InteractiveElement, IntoElement,
    KeyDownEvent, MouseButton, MouseDownEvent, ParentElement, Role, ScrollEvent, SharedString,
    StatefulInteractiveElement, Styled, Task, div, px,
};
use scute_config::walk::{Kind, Meta, Row, range};
use serde_json::{Value, json};
use std::time::Duration;

/// How many steps a press with Shift takes, on the keys and on a minus or plus.
const FAR: f64 = 10.;

/// The keys that step a number the focus is on, and which way.
const STEPS: &[(&str, f64)] = &[("left", -1.), ("down", -1.), ("right", 1.), ("up", 1.)];

/// The steps a key asks for.
fn steps(ev: &KeyDownEvent, keys: &[(&str, f64)]) -> Option<f64> {
    let k = &ev.keystroke;
    let far = if k.modifiers.shift { FAR } else { 1. };
    (keys.iter())
        .find(|(key, _)| *key == k.key)
        .map(|(_, by)| by * far)
}

/// A number's step and what settings.json holds it between: a guessed range holds nothing back.
fn settled(meta: &Meta, step: f64, v: f64) -> f64 {
    ((v / step).round() * step)
        .max(meta.min.unwrap_or(f64::NEG_INFINITY))
        .min(meta.max.unwrap_or(f64::INFINITY))
}

impl Settings {
    /// A number at `path`; one that JSON can't hold (not finite) is refused on the row, never written as nothing.
    pub(super) fn put_number(&mut self, path: &str, v: f64, cx: &mut Context<Self>) {
        match number(v) {
            Some(n) => self.apply(path, n, cx),
            None => {
                self.notes.insert(path.to_owned(), "Not a number".into());
                cx.notify()
            }
        }
    }

    /// How many times its value a number is shown and typed as; the welcome shows it as it is.
    pub(super) fn times(&self, meta: &Meta) -> f64 {
        match self.dress() {
            Dress::Page => meta.shown.unwrap_or(1.),
            Dress::Welcome => 1.,
        }
    }

    /// The value at `path` now, and its range: (value, lowest, highest, step).
    fn span(&self, path: &str, cx: &App) -> (f64, [f64; 3]) {
        let (now, shipped) = live::value(cx, path);
        let of = |v: Option<&Value>| v.and_then(Value::as_f64);
        let from = of(shipped).or_else(|| self.offered(path)?.as_f64());
        let v = of(now).or(from).unwrap_or(0.);
        let (min, max, step) = range(&self.meta.meta(path), from.unwrap_or(v));
        (v, [min, max, step])
    }

    /// The number at `path` goes to `to(its value, its range)`, on a step and within what settings.json allows.
    pub(super) fn turn_to(
        &mut self,
        path: &str,
        to: impl Fn(f64, [f64; 3]) -> f64,
        cx: &mut Context<Self>,
    ) {
        let (v, span) = self.span(path, cx);
        let v = settled(&self.meta.meta(path), span[2], to(v, span));
        self.put_number(path, v, cx);
        if let Mode::Edit { path: p, typing } = &self.mode
            && p == path
        {
            let text = trim(v * self.times(&self.meta.meta(path)));
            typing.field.update(cx, |f, cx| f.set_text(&text, cx))
        }
    }

    pub(super) fn step(&mut self, path: &str, by: f64, cx: &mut Context<Self>) {
        self.turn_to(path, |v, [.., step]| v + by * step, cx)
    }

    /// The number at `path` as it is typed.
    pub(super) fn typed(&self, path: &str, cx: &App) -> String {
        trim(self.span(path, cx).0 * self.times(&self.meta.meta(path)))
    }

    /// A number on a page: a slider where settings.json gives its range, then its field.
    pub(super) fn number(&self, row: &Row, cx: &mut Context<Self>) -> AnyElement {
        let (look, path) = (&self.look, row.path.clone());
        let (v, [min, max, _]) = self.span(&path, cx);
        let along = |v: f64| ((v - min) / (max - min).max(f64::EPSILON)).clamp(0., 1.) as f32;
        let tick = live::value(cx, &path).1.and_then(Value::as_f64).map(along);
        let held = matches!(&self.mode, Mode::Slide { path: p, .. } if *p == path);
        let ranged = row.meta.min.is_some() && row.meta.max.is_some();
        let track = ranged.then(|| {
            let (me, at) = (cx.entity().downgrade(), path.clone());
            let press = move |ev: &MouseDownEvent,
                              track: parallax::gpui::Bounds<_>,
                              _: &mut _,
                              cx: &mut App| {
                let _ = me.update(cx, |s, cx| match ev.click_count {
                    1 => {
                        s.go(
                            Event::Open(Mode::Slide {
                                path: at.clone(),
                                left: f32::from(track.left()),
                                width: f32::from(track.size.width),
                            }),
                            cx,
                        );
                        s.go(
                            Event::Move {
                                x: f32::from(ev.position.x),
                                left: true,
                            },
                            cx,
                        )
                    }
                    // Twice: back to the shipped value.
                    _ => s.reset(&at, cx),
                });
            };
            let at = path.clone();
            slider(
                SharedString::from(format!("slider {path}")),
                look,
                (along(v), tick),
                held,
                press,
                cx,
            )
            .aria_label(SharedString::from(row.name.clone()))
            .aria_numeric_value(v)
            .aria_min_numeric_value(min)
            .aria_max_numeric_value(max)
            .on_key_down(cx.listener(move |s, ev, _, cx| {
                if let Some(by) = steps(ev, STEPS) {
                    cx.stop_propagation();
                    s.step(&at, by, cx)
                }
            }))
        });
        div()
            .flex()
            .flex_shrink(1.)
            .min_w_0()
            .items_center()
            .gap(look.g(look.ui.settings.row.pad))
            .children(track)
            .child(self.number_field(row, v, cx))
            .into_any_element()
    }

    /// The number's field: minus, the value with its unit, plus. Press the value to type it, drag it sideways to
    /// scrub it, turn the wheel over it once the pointer rests there.
    fn number_field(&self, row: &Row, v: f64, cx: &mut Context<Self>) -> AnyElement {
        let (look, path) = (&self.look, row.path.clone());
        let (r, ui) = (&look.roles, &look.ui.settings.number);
        let shown = trim(v * self.times(&row.meta));
        let shown = match &row.meta.unit {
            Some(u) => format!("{shown} {u}"),
            None => shown,
        };
        let id = |tag: &str| SharedString::from(format!("{tag} {path}"));
        let typing = match &self.mode {
            Mode::Edit { path: p, typing } if *p == path => Some(typing.field.clone()),
            Mode::Edit { .. }
            | Mode::Idle
            | Mode::AddKey { .. }
            | Mode::Import(_)
            | Mode::Choice(_)
            | Mode::Colour { .. }
            | Mode::Bezier(_)
            | Mode::Scrub { .. }
            | Mode::Record { .. }
            | Mode::Slide { .. }
            | Mode::Hold { .. }
            | Mode::FindKey
            | Mode::Reset => None,
        };
        let value = match typing {
            Some(field) => {
                let path = path.clone();
                div()
                    .flex_1()
                    .min_w_0()
                    // Up and down step it while it is typed; the field's own use of them is for words.
                    .capture_key_down(cx.listener(move |s, ev: &KeyDownEvent, _, cx| {
                        if let Some(by) = steps(ev, &[("down", -1.), ("up", 1.)]) {
                            cx.stop_propagation();
                            s.step(&path, by, cx)
                        }
                    }))
                    .child(field)
                    .into_any_element()
            }
            None => {
                let (scrub, typed, keyed) = (path.clone(), path.clone(), path.clone());
                reach(div().id(id("value")), look)
                    .flex_1()
                    .h_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_ew_resize()
                    .role(Role::SpinButton)
                    .aria_label(SharedString::from(row.name.clone()))
                    .aria_numeric_value(v)
                    .aria_value(shown.clone())
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |s, ev: &MouseDownEvent, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                            s.go(
                                Event::Open(Mode::Scrub {
                                    path: scrub.clone(),
                                    from: f32::from(ev.position.x),
                                    was: v,
                                    moved: false,
                                }),
                                cx,
                            )
                        }),
                    )
                    .on_key_down(cx.listener(move |s, ev, _, cx| {
                        if let Some(by) = steps(ev, STEPS) {
                            cx.stop_propagation();
                            s.step(&keyed, by, cx)
                        }
                    }))
                    // The mouse's press is a scrub that never moved; this one is the keyboard's.
                    .on_click(cx.listener(move |s, ev, _, cx| match ev {
                        ClickEvent::Keyboard(_) => s.edit(&typed, Kind::Number, cx),
                        ClickEvent::Mouse(_) | ClickEvent::Touch(_) => {}
                    }))
                    .child(shown)
                    .into_any_element()
            }
        };
        let (rests, turned) = (path.clone(), path.clone());
        div()
            .id(id("number"))
            .flex_none()
            .h(look.g(ui.height))
            .min_w(look.g(ui.width))
            .flex()
            .items_center()
            .overflow_hidden()
            .rounded(look.g(ui.radius))
            .corner_shape(CornerShape::Continuous)
            .bg(hsla(r.well))
            .child(self.number_button(row, "−", -1., cx))
            .child(value)
            .child(self.number_button(row, "+", 1., cx))
            // Only a pointer brought here turns it: one the page scrolled under does not.
            .on_mouse_move(cx.listener(move |s, _, _, _| s.resting = Some(rests.clone())))
            .on_scroll(cx.listener(move |s, ev: &ScrollEvent, window, cx| {
                let d = ev
                    .delta
                    .pixel_delta(window.line_height(), window.viewport_size());
                if d.y == px(0.) || s.resting.as_ref() != Some(&turned) {
                    return;
                }
                cx.stop_propagation();
                s.step(&turned, if d.y > px(0.) { 1. } else { -1. }, cx)
            }))
            .into_any_element()
    }

    /// The minus or plus of a number's field: one step at a press, and on while it is held.
    fn number_button(
        &self,
        row: &Row,
        sign: &'static str,
        by: f64,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (look, path) = (&self.look, row.path.clone());
        let (r, ui) = (&look.roles, &look.ui.settings.number);
        let clicked = path.clone();
        div()
            .id(SharedString::from(format!("{sign} {path}")))
            .flex_none()
            .w(look.g(ui.button))
            .h_full()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .text_color(hsla(r.ink3))
            .hover(|d| d.bg(look.raised()).text_color(hsla(r.ink)))
            .role(Role::Button)
            .aria_label(SharedString::from(format!("{} {sign}", row.name)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |s, ev: &MouseDownEvent, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    let by = if ev.modifiers.shift { by * FAR } else { by };
                    s.step(&path, by, cx);
                    let beat = s.beat(cx);
                    let path = path.clone();
                    s.go(Event::Open(Mode::Hold { path, by, beat }), cx)
                }),
            )
            // A screen reader's press has no button to hold.
            .on_click(cx.listener(move |s, ev, _, cx| match ev {
                ClickEvent::Keyboard(_) => s.step(&clicked, by, cx),
                ClickEvent::Mouse(_) | ClickEvent::Touch(_) => {}
            }))
            .child(sign)
            .into_any_element()
    }

    /// Beats while a button is held: after a moment, then on and on, until the mode that keeps it goes.
    fn beat(&self, cx: &mut Context<Self>) -> Task<()> {
        let [first, every] = (self.look.ui.settings.number.repeat_ms).map(Duration::from_millis);
        cx.spawn(async move |me, cx| {
            cx.background_executor().timer(first).await;
            while me.update(cx, |s, cx| s.go(Event::Beat, cx)).is_ok() {
                cx.background_executor().timer(every).await;
            }
        })
    }

    /// The welcome's number: its value over a fill showing where it sits in its range; drag sideways or turn the wheel
    /// to change it, press to type it.
    pub(super) fn scrubber(
        &self,
        row: &Row,
        now: &Value,
        shipped: Option<&Value>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let look = &self.look;
        let v = now.as_f64().unwrap_or(0.);
        let from = shipped.and_then(Value::as_f64);
        let from = from.or_else(|| self.offered(&row.path)?.as_f64());
        let (min, max, step) = range(&row.meta, from.unwrap_or(v));
        let t = ((v - min) / (max - min).max(f64::EPSILON)).clamp(0., 1.) as f32;
        let path = row.path.clone();
        // A share is shown as it is here, with no unit.
        let shown = match (&row.meta.unit, row.meta.shown) {
            (Some(u), None) => format!("{} {u}", trim(v)),
            (Some(_), Some(_)) | (None, _) => trim(v),
        };
        well(SharedString::from(format!("number {}", path)), look)
            .w(look.g(24.))
            .overflow_hidden()
            .justify_end()
            .cursor_ew_resize()
            .child(
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .bottom_0()
                    .w(parallax::gpui::relative(t))
                    .bg(hsla(look.roles.accent).opacity(0.18)),
            )
            .child(div().relative().child(shown))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener({
                    let path = path.clone();
                    move |s, ev: &parallax::gpui::MouseDownEvent, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                        s.go(
                            Event::Open(Mode::Scrub {
                                path: path.clone(),
                                from: f32::from(ev.position.x),
                                was: v,
                                moved: false,
                            }),
                            cx,
                        )
                    }
                }),
            )
            .on_scroll(
                cx.listener(move |s, ev: &parallax::gpui::ScrollEvent, window, cx| {
                    let d = ev
                        .delta
                        .pixel_delta(window.line_height(), window.viewport_size())
                        .y;
                    if d == px(0.) {
                        return;
                    }
                    cx.stop_propagation();
                    let now = live::value(cx, &path)
                        .0
                        .and_then(Value::as_f64)
                        .unwrap_or(v);
                    let up = if d > px(0.) { step } else { -step };
                    s.put_number(&path, ((now + up) / step).round() * step, cx)
                }),
            )
            .into_any_element()
    }
}

/// A number as JSON: whole numbers as integers, so whole-number settings take them. `None` for one JSON can't hold
/// (NaN, infinity): never `null`, which would take the setting away.
pub(super) fn number(v: f64) -> Option<Value> {
    if v.fract() == 0. && v.abs() < 1e15 {
        return Some(json!(v as i64));
    }
    // Four places, read back through text so an f32's tail (0.5299999713897705) goes too.
    let v = format!("{v:.4}").parse::<f64>().unwrap_or(v);
    serde_json::Number::from_f64(v).map(Value::Number)
}

fn trim(v: f64) -> String {
    let s = format!("{:.3}", v);
    s.trim_end_matches('0').trim_end_matches('.').to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_number_lands_on_a_step_within_its_bounds() {
        let meta = |min, max| Meta {
            min,
            max,
            ..Meta::default()
        };
        // (name, bounds, step, asked, got)
        let table = [
            ("on a step", meta(Some(0.), Some(10.)), 1., 3., 3.),
            ("between two", meta(Some(0.), Some(10.)), 0.5, 3.3, 3.5),
            ("under the least", meta(Some(2.), Some(10.)), 1., -4., 2.),
            ("over the most", meta(Some(2.), Some(10.)), 1., 40., 10.),
            ("no bounds given", meta(None, None), 1., 4000., 4000.),
            ("below nothing", meta(None, Some(4.)), 1., -7., -7.),
        ];
        for (name, meta, step, asked, got) in table {
            assert_eq!(settled(&meta, step, asked), got, "{name}");
        }
    }

    #[test]
    fn numbers_json_can_hold() {
        let table = [
            ("whole", 3., Some(json!(3))),
            ("fraction", 0.5299999713897705, Some(json!(0.53))),
            ("negative", -2.25, Some(json!(-2.25))),
            ("nan", f64::NAN, None),
            ("infinity", f64::INFINITY, None),
            ("minus infinity", f64::NEG_INFINITY, None),
        ];
        for (name, v, want) in table {
            assert_eq!(number(v), want, "{name}");
        }
    }
}
