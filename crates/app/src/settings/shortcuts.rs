//! The shortcuts: every action, grouped, each with its bindings to record, clear and reset.

use super::mode::{Event, Mode};
use super::page::head;
use super::view::{Go, View};
use super::{SHORTCUTS, Settings};
use crate::controls::{glyph, well};
use crate::live;
use crate::look::{hsla, keycaps};
use parallax::gpui::prelude::FluentBuilder as _;
use parallax::gpui::{
    AnyElement, App, Context, CornerShape, Div, InteractiveElement, IntoElement, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, Window, div,
};
use parallax::icons::icon;
use scute_config::walk::{join, words};
use scute_config::{Chord, Keys, Platform};
use serde_json::json;

impl Settings {
    /// The shortcuts section narrowed to `action` (searched by its `label`), waiting for its first binding's new
    /// chord.
    pub fn record(
        &mut self,
        action: &str,
        label: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.look_at(Go::Show(SHORTCUTS.into()), cx);
        self.look_at(Go::Type(label.to_owned()), cx);
        self.go(
            Event::Open(Mode::Record {
                action: action.to_owned(),
                index: 0,
                clash: None,
            }),
            cx,
        );
        window.focus(&self.focus, cx);
    }

    /// Puts `spec` as the action's binding `index` (a new one past the end), or takes that binding away.
    pub(super) fn bind(
        &mut self,
        action: &str,
        index: usize,
        spec: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let mut specs: Vec<String> = specs_of(cx, action);
        match (spec, specs.get_mut(index)) {
            (Some(s), Some(at)) => *at = s,
            (Some(s), None) => specs.push(s),
            (None, Some(_)) => {
                specs.remove(index);
            }
            (None, None) => {}
        }
        let path = join(SHORTCUTS, action);
        // Plain Ctrl with a letter is a program's key (Ctrl+C, Ctrl+R): allowed, but said.
        let taken = specs.iter().any(|s| {
            Chord::parse(s, Platform::Other).is_some_and(|c| {
                c.ctrl && !c.shift && !c.alt && !c.super_ && c.key.chars().count() == 1
            })
        });
        let value = match specs.as_slice() {
            [] => json!(""),
            [one] => json!(one),
            many => json!(many),
        };
        self.change(&path, &path, value, cx);
        if taken {
            self.notes
                .insert(path, "Programs no longer get this key".into());
        }
    }

    /// Every action as (name, label, icon).
    fn every_action(&self, cx: &App) -> Vec<(String, String, String)> {
        let design = live::design(cx);
        // Every action, as ui.json `actions` names it when it does; then any other name bound in `keys`.
        let mut names: Vec<(String, String, String)> = crate::shell::ACTIONS
            .iter()
            .map(|(n, label, glyph, _)| match design.ui.actions.get(*n) {
                Some(a) => ((*n).to_owned(), a.label.clone(), a.icon.clone()),
                None => ((*n).to_owned(), (*label).to_owned(), (*glyph).to_owned()),
            })
            .collect();
        for name in design.ui.keys.keys() {
            if !names.iter().any(|(n, ..)| n == name) {
                let own = design.ui.actions.get(name).map(|a| a.label.clone());
                let label = own.or(self.meta.meta(&join(SHORTCUTS, name)).name);
                names.push((
                    name.clone(),
                    label.unwrap_or_else(|| words(name)),
                    String::new(),
                ));
            }
        }
        names
    }

    /// The shortcuts: every action, grouped, each with its bindings to record, clear and reset.
    pub(super) fn shortcuts(&self, query: &str, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let look = &self.look;
        let platform = Platform::current();
        let names = self.every_action(cx);
        let group_of = |name: &str| {
            self.meta
                .groups
                .iter()
                .find(|(_, names)| names.iter().any(|n| n == name))
                .map_or(self.meta.general.clone(), |(g, _)| g.clone())
        };
        let order: Vec<String> = self
            .meta
            .groups
            .iter()
            .map(|(g, _)| g.clone())
            .chain([self.meta.general.clone()])
            .collect();
        let q = query.to_lowercase();
        let mut out = Vec::new();
        for group in order {
            let mut rows: Vec<AnyElement> = Vec::new();
            for (name, label, glyph_name) in names.iter().filter(|(n, ..)| group_of(n) == group) {
                let specs = specs_of(cx, name);
                // Each chord keeps its place among the specs as the file holds them: that place is what `bind`
                // changes, and a spec that doesn't parse still holds one.
                let chords: Vec<(usize, Chord)> = specs
                    .iter()
                    .enumerate()
                    .filter_map(|(i, s)| Some((i, Chord::parse(s, platform)?)))
                    .collect();
                if !q.is_empty()
                    && !label.to_lowercase().contains(&q)
                    && !name.to_lowercase().contains(&q)
                {
                    continue;
                }
                if let View::Found { chord: f, .. } = &self.view
                    && !chords.iter().any(|(_, c)| c == f)
                {
                    continue;
                }
                let row = (name, label, glyph_name);
                rows.push(self.action_row(row, &names, (specs.len(), chords), cx));
            }
            if !rows.is_empty() {
                out.push(head(look, group.clone()));
                out.extend(rows);
            }
        }
        out
    }

    /// One action: its icon and name, a clash if one was caught, its bindings, and add, clear and reset.
    fn action_row(
        &self,
        (name, label, glyph_name): (&String, &String, &String),
        names: &[(String, String, String)],
        (count, chords): (usize, Vec<(usize, Chord)>),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let look = &self.look;
        let r = &look.roles;
        let me = cx.entity().downgrade();
        let path = join(SHORTCUTS, name);
        let recording = match &self.mode {
            Mode::Record {
                action,
                index,
                clash,
            } if action == name => Some((*index, clash.clone())),
            Mode::Idle
            | Mode::Edit { .. }
            | Mode::AddKey { .. }
            | Mode::Import(_)
            | Mode::Choice(_)
            | Mode::Colour { .. }
            | Mode::Bezier(_)
            | Mode::Scrub { .. }
            | Mode::Record { .. }
            | Mode::FindKey => None,
        };
        let caps = self.caps(name, &chords, &recording, cx);
        let clash = self.clash_note(name, recording, names, cx);
        let changed = live::value(cx, &path).0 != live::value(cx, &path).1;
        let (add_me, clear_me, reset_me) = (me.clone(), me.clone(), me.clone());
        let (n1, n2, p3) = (name.clone(), name.clone(), path.clone());
        // A new binding goes past every spec the file holds.
        let note = self.notes.get(&path).cloned();
        div()
            .id(SharedString::from(format!("action-{name}")))
            .group("row")
            .h(look.g(9.))
            .pl(look.g(3.))
            .pr(look.g(2.))
            .flex()
            .items_center()
            .gap(look.g(2.))
            .rounded(look.g(2.))
            .corner_shape(CornerShape::Continuous)
            .hover(|d| d.bg(look.wash(0.04)))
            .child(
                div()
                    .flex_none()
                    .size(look.g(4.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(!glyph_name.is_empty(), |d| {
                        d.child(icon(SharedString::from(glyph_name.clone())).color(hsla(r.ink2)))
                    }),
            )
            .child(
                div()
                    .flex_none()
                    .w(look.g(self.label()))
                    .truncate()
                    .child(label.clone()),
            )
            .children(note.map(|n| {
                div()
                    .text_size(look.small())
                    .text_color(hsla(r.ink3))
                    .child(n)
            }))
            .children(clash)
            .child(div().flex().gap(look.g(1.)).children(caps))
            .child(glyph(
                SharedString::from(format!("bind-add {}", name)),
                look,
                "plus",
                "Add a binding",
                move |window, cx| {
                    let _ = add_me.update(cx, |s, cx| {
                        window.focus(&s.focus, cx);
                        s.go(
                            Event::Open(Mode::Record {
                                action: n1.clone(),
                                index: count,
                                clash: None,
                            }),
                            cx,
                        )
                    });
                },
            ))
            .child(glyph(
                SharedString::from(format!("bind-clear {}", name)),
                look,
                "x",
                "Clear",
                move |_, cx| {
                    let _ = clear_me.update(cx, |s, cx| {
                        let path = join(SHORTCUTS, &n2);
                        s.change(&path, &path, json!(""), cx)
                    });
                },
            ))
            .when(changed, |d| {
                d.child(glyph(
                    SharedString::from(format!("bind-reset {}", name)),
                    look,
                    "reset",
                    "Back to the default",
                    move |_, cx| {
                        let _ = reset_me.update(cx, |s, cx| s.reset(&p3, cx));
                    },
                ))
            })
            .into_any_element()
    }

    /// An action's bindings as caps to press: a new one is recorded over it.
    fn caps(
        &self,
        name: &str,
        chords: &[(usize, Chord)],
        recording: &Option<(usize, Option<(String, String)>)>,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let look = &self.look;
        let r = &look.roles;
        let platform = Platform::current();
        let me = cx.entity().downgrade();
        let cap = |i: usize, words: String, live: bool| {
            let me = me.clone();
            let name = name.to_owned();
            div()
                .id((SharedString::from(format!("cap-{name}")), i))
                .h(look.g(6.))
                .px(look.g(1.5))
                .flex()
                .items_center()
                .rounded(look.g(1.5))
                .corner_shape(CornerShape::Continuous)
                .bg(if live {
                    hsla(r.accent).opacity(0.2)
                } else {
                    hsla(r.well)
                })
                .text_size(look.small())
                .text_color(hsla(if live { r.ink } else { r.ink2 }))
                .cursor_pointer()
                .hover(|d| d.bg(look.wash(0.1)))
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    let _ = me.update(cx, |s, cx| {
                        window.focus(&s.focus, cx);
                        s.go(
                            Event::Open(Mode::Record {
                                action: name.clone(),
                                index: i,
                                clash: None,
                            }),
                            cx,
                        )
                    });
                })
                .child(words)
                .into_any_element()
        };
        let mut caps: Vec<AnyElement> = chords
            .iter()
            .map(|&(i, ref c)| {
                let live = recording.as_ref().is_some_and(|(at, _)| *at == i);
                // Waiting: what to do; caught on a clash: the chord pressed.
                let shown = match &recording {
                    Some((at, Some((_, spec)))) if *at == i => Chord::parse(spec, platform)
                        .map(|c| keycaps(&c).join(" "))
                        .unwrap_or_default(),
                    _ if live => "Press keys".into(),
                    _ => keycaps(c).join(" "),
                };
                cap(i, shown, live)
            })
            .collect();
        if let Some((at, None)) = &recording
            && !chords.iter().any(|(i, _)| i == at)
        {
            caps.push(cap(*at, "Press keys".into(), true));
        }
        if caps.is_empty() {
            caps.push(cap(0, "Not set".into(), false));
        }
        caps
    }

    /// Who else has the chord just pressed, and what to do about it.
    fn clash_note(
        &self,
        name: &str,
        recording: Option<(usize, Option<(String, String)>)>,
        names: &[(String, String, String)],
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let look = &self.look;
        let r = &look.roles;
        let me = cx.entity().downgrade();
        recording
            .and_then(|(index, c)| c.map(|c| (index, c)))
            .map(|(index, (other, spec))| {
                let other_label = names
                    .iter()
                    .find(|(n, ..)| *n == other)
                    .map_or(other.clone(), |(_, l, _)| l.clone());
                let (me2, me3, name) = (me.clone(), me.clone(), name.to_owned());
                div()
                    .flex()
                    .items_center()
                    .gap(look.g(1.))
                    .child(
                        div()
                            .text_color(hsla(r.ink2))
                            .child(format!("Used by {other_label}")),
                    )
                    .child(well("use-here", look).child("Use here instead").on_click(
                        move |_, _, cx| {
                            let _ = me2.update(cx, |s, cx| {
                                s.go(Event::Done, cx);
                                let theirs = specs_of(cx, &other);
                                let platform = Platform::current();
                                let taken = Chord::parse(&spec, platform);
                                if let Some(i) = theirs
                                    .iter()
                                    .position(|t| Chord::parse(t, platform) == taken)
                                {
                                    s.bind(&other, i, None, cx);
                                }
                                s.bind(&name, index, Some(spec.clone()), cx);
                            });
                        },
                    ))
                    .child(
                        well("cancel", look)
                            .child("Cancel")
                            .on_click(move |_, _, cx| {
                                let _ = me3.update(cx, |s, cx| s.go(Event::Done, cx));
                            }),
                    )
            })
    }
}

/// An action's binding specs as the files hold them.
pub(super) fn specs_of(cx: &App, action: &str) -> Vec<String> {
    live::design(cx)
        .ui
        .keys
        .get(action)
        .map(|k: &Keys| k.specs().into_iter().map(str::to_owned).collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use scute_config::walk::{DEFAULT_SETTINGS, Settings as Meta};
    use serde_json::Value;

    #[test]
    fn every_action_is_in_a_shortcut_group() {
        let meta = Meta::parse(DEFAULT_SETTINGS).unwrap();
        let ui: Value = serde_json::from_str(scute_config::DEFAULT_UI).unwrap();
        let bound = ui["keys"].as_object().unwrap().keys().cloned();
        let actions = crate::shell::ACTIONS.iter().map(|(n, ..)| (*n).to_owned());
        for name in actions.chain(bound) {
            assert!(
                meta.groups.iter().any(|(_, names)| names.contains(&name)),
                "{name} is in no shortcut group (settings.json `groups`)"
            );
        }
    }
}
