//! A number: its control, and how it is written.

use super::Settings;
use super::mode::{Event, Mode};
use crate::controls::well;
use crate::live;
use crate::look::hsla;
use parallax::gpui::{
    AnyElement, Context, InteractiveElement, IntoElement, MouseButton, ParentElement, SharedString,
    Styled, div, px,
};
use scute_config::walk::{Row, range};
use serde_json::{Value, json};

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

    /// A number: its value over a fill showing where it sits in its range; drag sideways or turn the wheel to change
    /// it, press to type it.
    pub(super) fn number(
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
        let shown = match &row.meta.unit {
            Some(u) => format!("{} {u}", trim(v)),
            None => trim(v),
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
