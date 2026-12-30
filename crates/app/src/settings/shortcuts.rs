//! The shortcuts: every action, grouped, each with its bindings to record, clear and reset.

use super::list::{Block, make};
use super::mode::{Event, Mode};
use super::row::{on_hover, tool};
use super::view::{Go, View};
use super::{SHORTCUTS, Settings};
use crate::controls::{line, well};
use crate::live;
use crate::look::{hsla, keycaps};
use parallax::gpui::prelude::FluentBuilder as _;
use parallax::gpui::{
    AnyElement, App, Context, Div, IntoElement, ParentElement, Role, SharedString,
    StatefulInteractiveElement, Styled, Window, div,
};
use scute_config::walk::{join, words};
use scute_config::{Chord, Keys, Platform};
use serde_json::json;
use std::rc::Rc;

impl Settings {
    /// The shortcuts page narrowed to `action` (searched by its `label`), waiting for its first binding's new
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

    /// Every action as (name, label).
    fn every_action(&self, cx: &App) -> Vec<(String, String)> {
        let design = live::design(cx);
        // Every action, as ui.json `actions` names it when it does; then any other name bound in `keys`.
        let mut names: Vec<(String, String)> = crate::shell::ACTIONS
            .iter()
            .map(|(n, label, ..)| match design.ui.actions.get(*n) {
                Some(a) => ((*n).to_owned(), a.label.clone()),
                None => ((*n).to_owned(), (*label).to_owned()),
            })
            .collect();
        for name in design.ui.keys.keys() {
            if !names.iter().any(|(n, ..)| n == name) {
                let own = design.ui.actions.get(name).map(|a| a.label.clone());
                let label = own.or(self.meta.meta(&join(SHORTCUTS, name)).name);
                names.push((name.clone(), label.unwrap_or_else(|| words(name))));
            }
        }
        names
    }

    /// The shortcuts by group: every action `query` finds, with its bindings to record, clear and reset.
    pub(super) fn shortcuts(
        &self,
        query: &str,
        cx: &mut Context<Self>,
    ) -> Vec<(String, Vec<Block>)> {
        let platform = Platform::current();
        let names = Rc::new(self.every_action(cx));
        // The groups in order, each with its actions as settings.json lists them; one in no group comes after all.
        let grouped =
            |name: &str| (self.meta.groups.iter()).any(|(_, of)| of.iter().any(|n| n == name));
        let named = |name: &String| names.iter().find(|(n, _)| n == name);
        let groups = (self.meta.groups.iter())
            .map(|(group, of)| {
                (
                    group.clone(),
                    of.iter().filter_map(named).collect::<Vec<_>>(),
                )
            })
            .chain([(
                self.meta.general.clone(),
                names.iter().filter(|(n, _)| !grouped(n)).collect(),
            )]);
        let q = query.to_lowercase();
        let mut out = Vec::new();
        for (group, actions) in groups {
            let mut rows: Vec<Block> = Vec::new();
            for (name, label) in actions {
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
                let (name, label, names) = (name.clone(), label.clone(), names.clone());
                let (key, count) = (SharedString::from(format!("key {name}")), specs.len());
                let row = make(move |s, cx| {
                    s.action_row((&name, &label), &names, (count, chords.clone()), cx)
                });
                rows.push((key, row));
            }
            out.push((group, rows));
        }
        out
    }

    /// One action: its name, a clash if one was caught, its bindings, and add, clear and reset.
    fn action_row(
        &self,
        (name, label): (&String, &String),
        names: &[(String, String)],
        (count, chords): (usize, Vec<(usize, Chord)>),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let look = &self.look;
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
            | Mode::Slide { .. }
            | Mode::Hold { .. }
            | Mode::FindKey
            | Mode::Reset => None,
        };
        let caps = self.caps(name, &chords, &recording, cx);
        let clash = self.clash_note(name, recording, names, cx);
        let changed = live::value(cx, &path).0 != live::value(cx, &path).1;
        let (add_me, clear_me, reset_me) = (me.clone(), me.clone(), me.clone());
        let (n1, n2, p3) = (name.clone(), name.clone(), path.clone());
        let (ui, words) = (self.row_ui(), &self.meta.words);
        line(SharedString::from(format!("action-{name}")), look, &ui)
            .flex_wrap()
            .py(look.g(ui.gap / 2.))
            .child(
                div()
                    .flex_none()
                    .w(look.g(ui.name))
                    .py(look.g(ui.gap / 4.))
                    .child(label.clone()),
            )
            .child(div().flex().gap(look.g(1.)).children(caps))
            .children(self.note(&path))
            .child(
                div()
                    .flex()
                    // A new binding goes past every spec the file holds.
                    .child(on_hover(tool(
                        SharedString::from(format!("bind-add {name}")),
                        look,
                        "plus",
                        words.add_key.clone(),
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
                    )))
                    .child(on_hover(tool(
                        SharedString::from(format!("bind-clear {name}")),
                        look,
                        "x",
                        words.clear_key.clone(),
                        move |_, cx| {
                            let _ = clear_me.update(cx, |s, cx| {
                                let path = join(SHORTCUTS, &n2);
                                s.change(&path, &path, json!(""), cx)
                            });
                        },
                    )))
                    .when(changed, |d| {
                        d.child(tool(
                            SharedString::from(format!("bind-reset {name}")),
                            look,
                            "reset",
                            words.reset_key.clone(),
                            move |_, cx| {
                                let _ = reset_me.update(cx, |s, cx| s.reset(&p3, cx));
                            },
                        ))
                    }),
            )
            // On a line of its own, under the keys.
            .children(clash.map(|d| d.w_full().pl(look.g(ui.name + ui.gap))))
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
            self.dressed(well((SharedString::from(format!("cap-{name}")), i), look))
                .role(Role::Button)
                .aria_label(SharedString::from(words.clone()))
                .when(live, |d| d.bg(hsla(r.accent).opacity(0.2)))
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
                    _ if live => self.meta.words.press_keys.clone(),
                    _ => keycaps(c).join(" "),
                };
                cap(i, shown, live)
            })
            .collect();
        if let Some((at, None)) = &recording
            && !chords.iter().any(|(i, _)| i == at)
        {
            caps.push(cap(*at, self.meta.words.press_keys.clone(), true));
        }
        if caps.is_empty() {
            caps.push(cap(0, self.meta.words.unset.clone(), false));
        }
        caps
    }

    /// Who else has the chord just pressed, and what to do about it.
    fn clash_note(
        &self,
        name: &str,
        recording: Option<(usize, Option<(String, String)>)>,
        names: &[(String, String)],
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
                    .find(|(n, _)| *n == other)
                    .map_or(other.clone(), |(_, l)| l.clone());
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
                    .child(
                        self.dressed(well("use-here", look))
                            .child("Use here instead")
                            .on_click(move |_, _, cx| {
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
                            }),
                    )
                    .child(self.dressed(well("cancel", look)).child("Cancel").on_click(
                        move |_, _, cx| {
                            let _ = me3.update(cx, |s, cx| s.go(Event::Done, cx));
                        },
                    ))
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
