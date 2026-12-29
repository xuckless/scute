//! The values: read for the rows, offered, set live, taken back, and typed.

use super::mode::{Event, Mode};
use super::{Settings, Typing};
use crate::field::{Field, FieldEvent};
use crate::live;
use parallax::gpui::{App, AppContext as _, Context, FocusHandle};
use scute_config::store::FILES;
use scute_config::walk::{Kind, Row};
use serde_json::Value;

impl Settings {
    /// What settings.json offers at `path`, a part of an offered value too.
    pub(super) fn offered(&self, path: &str) -> Option<Value> {
        let (parent, key) = path.rsplit_once('/')?;
        let meta = self.meta.meta(parent);
        meta.offer
            .get(key)
            .cloned()
            .or_else(|| self.offered(parent)?.pointer(&format!("/{key}")).cloned())
    }

    /// What the row at `path` goes back to when nothing ships there: a key only offered is taken away (`null`), an
    /// item of an offered list is the offered one. `None` for something the person added.
    pub(super) fn baseline(&self, path: &str, cx: &App) -> Option<Value> {
        let offered = self.offered(path)?;
        let (parent, _) = path.rsplit_once('/')?;
        match live::value(cx, parent).0 {
            Some(Value::Array(_)) => Some(offered),
            _ => Some(Value::Null),
        }
    }

    /// Puts `value` at `path`, live; a refusal shows on the row.
    pub(super) fn apply(&mut self, path: &str, value: Value, cx: &mut Context<Self>) {
        // A part of something offered that the file doesn't hold yet: the whole offered value goes in, with this
        // part changed.
        let (mut at, mut put) = (path.to_owned(), value);
        while let Some((parent, key)) = at.rsplit_once('/')
            && live::value(cx, parent).0.is_none()
            && let Some(mut whole) = self.offered(parent)
            && let Some(slot) = whole.pointer_mut(&format!("/{key}"))
        {
            *slot = put;
            (at, put) = (parent.to_owned(), whole);
        }
        match live::set(cx, &at, put) {
            Ok(()) => self.notes.remove(path),
            Err(e) => self.notes.insert(path.to_owned(), e),
        };
        cx.notify()
    }

    /// A change that moves, copies or takes away what is under `root`: whatever points into it lets go first.
    pub(super) fn change(&mut self, root: &str, path: &str, value: Value, cx: &mut Context<Self>) {
        self.go(Event::Changed(root.to_owned()), cx);
        self.apply(path, value, cx)
    }

    pub(super) fn reset(&mut self, path: &str, cx: &mut Context<Self>) {
        let shipped = live::value(cx, path).1.cloned();
        let shipped = shipped.or_else(|| self.baseline(path, cx));
        self.change(path, path, shipped.unwrap_or(Value::Null), cx)
    }

    /// A field to type in, focused; `on` hears each of its events with its words. Enter and Escape end the mode.
    pub(super) fn field(
        &mut self,
        text: &str,
        hint: &str,
        on: impl Fn(&mut Settings, &FieldEvent, &str, &mut Context<Settings>) + 'static,
        cx: &mut Context<Self>,
    ) -> Typing {
        let field = cx.new(|cx| Field::new(text, hint, self.look.clone(), cx));
        let sub = cx.subscribe(&field, move |s, f, ev: &FieldEvent, cx| {
            let text = f.read(cx).text().to_owned();
            on(s, ev, &text, cx);
            match ev {
                FieldEvent::Change => {}
                FieldEvent::Submit | FieldEvent::Cancel => {
                    s.go(Event::Done, cx);
                    focus_later(s.focus.clone(), cx)
                }
            }
        });
        focus_later(field.read(cx).focus.clone(), cx);
        Typing { field, _sub: sub }
    }

    /// Starts typing the value at `path`: words as they are, anything else as JSON.
    pub(super) fn edit(&mut self, path: &str, kind: Kind, cx: &mut Context<Self>) {
        let now = live::value(cx, path).0.cloned();
        let now = now.or_else(|| self.offered(path)).unwrap_or(Value::Null);
        let text = match &now {
            Value::String(s) => s.clone(),
            v => v.to_string(),
        };
        let at = path.to_owned();
        let typing = self.field(
            &text,
            "",
            move |s, ev, text, cx| {
                if *ev != FieldEvent::Change {
                    return;
                }
                match kind {
                    Kind::Text | Kind::Icon | Kind::Font | Kind::Choice | Kind::Colour => {
                        s.apply(&at, Value::String(text.to_owned()), cx)
                    }
                    // Only a finite number is a number: "nan" and "inf" parse, but JSON has no word for them.
                    Kind::Number => match text.trim().parse::<f64>() {
                        Ok(n) if n.is_finite() => s.put_number(&at, n, cx),
                        Ok(_) | Err(_) => {
                            s.notes.insert(at.clone(), "Not a number".into());
                            cx.notify()
                        }
                    },
                    Kind::Group | Kind::List | Kind::Switch | Kind::Bezier | Kind::Key => {
                        match serde_json::from_str(text) {
                            Ok(v) => s.apply(&at, v, cx),
                            Err(e) => {
                                s.notes.insert(at.clone(), e.to_string());
                                cx.notify()
                            }
                        }
                    }
                }
            },
            cx,
        );
        self.go(
            Event::Open(Mode::Edit {
                path: path.to_owned(),
                typing,
            }),
            cx,
        )
    }

    pub(super) fn rows_of(&self, cx: &App) -> Vec<(Row, Value, Option<Value>)> {
        FILES
            .iter()
            .flat_map(|(file, _)| {
                let now = live::value(cx, file).0.cloned().unwrap_or(Value::Null);
                self.meta.walk(file, &now)
            })
            .map(|row| {
                // A key the file doesn't hold (offered by settings.json) is as shipped until it's set.
                let (now, shipped) = live::value(cx, &row.path);
                let held = now.is_some();
                let now = now.cloned().unwrap_or_else(|| row.value.clone());
                let shipped = shipped.cloned().or_else(|| match held {
                    true => self.baseline(&row.path, cx),
                    false => Some(now.clone()),
                });
                (row, now, shipped)
            })
            .collect::<Vec<_>>()
            .into_iter()
            // What a person looks for first goes first (`first` in settings.json).
            .enumerate()
            .map(|(i, r)| {
                let at = self.meta.first.iter().position(|p| *p == r.0.path);
                (at.unwrap_or(i + self.meta.first.len()), r)
            })
            .collect::<std::collections::BTreeMap<_, _>>()
            .into_values()
            .collect()
    }
}

/// Focuses `focus` once the change under way is done (a field just made, or the pane after a field ends).
fn focus_later(focus: FocusHandle, cx: &mut Context<Settings>) {
    cx.defer(move |cx| {
        if let Some(w) = cx.active_window() {
            let _ = w.update(cx, |_, window, cx| window.focus(&focus, cx));
        }
    });
}
