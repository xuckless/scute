//! The values: read for the rows, offered, set live, taken back, and typed.

use super::mode::{Event, Mode};
use super::{Settings, Typing};
use crate::controls::Dress;
use crate::field::{Field, FieldEvent, Ground};
use crate::live;
use parallax::gpui::{App, AppContext as _, Context, FocusHandle};
use scute_config::Roles;
use scute_config::store::FILES;
use scute_config::walk::{Kind, Place, Row, matches};
use serde_json::Value;
use std::collections::HashMap;
use std::rc::Rc;

/// A row with its value now, the one it goes back to, and where it is shown.
pub(super) struct Known {
    pub row: Row,
    pub now: Value,
    pub shipped: Option<Value>,
    pub place: Option<Place>,
    /// The kind of the row it is inside, and whether that one's keys are the person's: a list's items move and go, a
    /// map's keys go.
    pub parent: Option<(Kind, bool)>,
}

/// Whether the tool of this name can be had here.
fn reach(tool: &str, cx: &App) -> bool {
    let tool = (live::design(cx).shell.tools.iter()).find(|t| t.name == tool);
    tool.zip(scute_kit::data_dir())
        .is_some_and(|(t, data)| scute_kit::within_reach(t, &data))
}

/// A theme as its card shows it.
pub(super) struct Worn {
    pub name: String,
    pub light: bool,
    pub roles: Roles,
}

/// What the pages are drawn from.
pub(super) struct Walked {
    pub rows: Vec<Known>,
    /// In the files' order: a theme's place here is its place in `themes`.
    pub themes: Vec<Worn>,
}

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
        // The theme worn goes by its name: a new name is still the one worn.
        let renamed = matches("themes/*/name", &at)
            && live::value(cx, &at).0 == live::value(cx, "ui/theme").0;
        let name = renamed.then(|| put.clone());
        match live::set(cx, &at, put).and_then(|()| match name {
            Some(name) => live::set(cx, "ui/theme", name),
            None => Ok(()),
        }) {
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
        let text = match (&now, kind) {
            (_, Kind::Number) => self.typed(path, cx),
            (Value::String(s), _) => s.clone(),
            (v, _) => v.to_string(),
        };
        let times = super::numbers::times(&self.meta.meta(path));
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
                        Ok(n) if n.is_finite() => s.put_number(&at, n / times, cx),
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
        // A page's number is typed in its own field, over what it says now.
        if kind == Kind::Number && self.dress() == Dress::Page {
            typing.field.update(cx, |f, cx| {
                f.ground = Ground::Middle;
                f.select_all(cx)
            })
        }
        self.go(
            Event::Open(Mode::Edit {
                path: path.to_owned(),
                typing,
            }),
            cx,
        )
    }

    /// Every row and every theme as they are now, walked once until something changes.
    pub(super) fn walked(&mut self, cx: &App) -> Rc<Walked> {
        if let Some(walked) = &self.walked {
            return walked.clone();
        }
        let design = live::design(cx);
        let themes = design.themes.iter().map(|t| Worn {
            name: t.name.clone(),
            light: t.is_light(&design.ui.derive),
            roles: t.roles(&design.ui.derive),
        });
        let walked = Rc::new(Walked {
            rows: self.rows_of(cx),
            themes: themes.collect(),
        });
        self.walked = Some(walked.clone());
        walked
    }

    fn rows_of(&self, cx: &App) -> Vec<Known> {
        let rows: Vec<Row> = (FILES.iter())
            .flat_map(|(file, _)| {
                let now = live::value(cx, file).0.cloned().unwrap_or(Value::Null);
                self.meta.walk(file, &now)
            })
            .filter(|row| row.meta.needs.as_deref().is_none_or(|tool| reach(tool, cx)))
            .collect();
        let kinds: HashMap<String, (Kind, bool)> = (rows.iter())
            .map(|r| (r.path.clone(), (r.kind, r.meta.map)))
            .collect();
        rows.into_iter()
            .map(|row| {
                // A key the file doesn't hold (offered by settings.json) is as shipped until it's set.
                let (now, shipped) = live::value(cx, &row.path);
                let held = now.is_some();
                let now = now.cloned().unwrap_or_else(|| row.value.clone());
                let shipped = shipped.cloned().or_else(|| match held {
                    true => self.baseline(&row.path, cx),
                    false => Some(now.clone()),
                });
                let place = self.meta.place(&row.path);
                let parent = row.path.rsplit_once('/').and_then(|(p, _)| kinds.get(p));
                Known {
                    parent: parent.copied(),
                    row,
                    now,
                    shipped,
                    place,
                }
            })
            .collect::<Vec<_>>()
            .into_iter()
            // What a person looks for first goes first (`first` in settings.json).
            .enumerate()
            .map(|(i, r)| {
                let at = self.meta.first.iter().position(|p| *p == r.row.path);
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
