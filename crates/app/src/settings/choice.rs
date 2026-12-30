//! A choice: a few short words side by side, or a well with our menu under it.

use super::Settings;
use super::mode::{Event, Mode};
use crate::controls::{Dress, segments, well};
use crate::live;
use crate::look::hsla;
use crate::menu::{Place, Row as MenuRow};
use parallax::gpui::prelude::FluentBuilder as _;
use parallax::gpui::{
    Anchor, AnyElement, App, Context, IntoElement, ParentElement, Role, SharedString,
    StatefulInteractiveElement, Styled, div,
};
use parallax::icons::icon;
use scute_config::walk::{Kind, Row, words};
use serde_json::{Value, json};

/// A choice's value as the word it is chosen by: a switch said in two words is `true` or `false`.
fn word(v: &Value) -> String {
    match v {
        Value::Bool(b) => b.to_string(),
        v => v.as_str().unwrap_or_default().to_owned(),
    }
}

/// The value the word `c` stands for, where `now` is.
fn value(now: &Value, c: &str) -> Value {
    match now {
        Value::Bool(_) => json!(c == "true"),
        _ => json!(c),
    }
}

/// What a row shows as chosen: its value, except that a motion mode nobody chose is what the system's wish gives.
fn chosen(row: &Row, now: &Value, cx: &App) -> String {
    match word(now).as_str() {
        "system" if row.path == "ui/motion/mode" => {
            let pace = live::design(cx).ui.motion.pace(cx.reduce_motion());
            word(&json!(pace))
        }
        other => other.to_owned(),
    }
}

impl Settings {
    /// Every choice of a row, in order: the ones settings.json lists, or what its `@` name stands for.
    fn choices(&self, row: &Row, cx: &App) -> Vec<String> {
        let design = live::design(cx);
        match row.meta.choices.first().map(String::as_str) {
            _ if row.kind == Kind::Font => self.fonts.clone(),
            Some("@themes") => design.themes.iter().map(|t| t.name.clone()).collect(),
            Some("@icons") => design.icons.draw.keys().cloned().collect(),
            Some("@actions") => crate::shell::ACTIONS
                .iter()
                .map(|(n, ..)| (*n).to_owned())
                .collect(),
            Some("@looks") => (parallax_looks::LOOKS.iter())
                .map(|(n, _)| (*n).to_owned())
                .collect(),
            _ => row.meta.choices.clone(),
        }
    }

    /// A choice as settings.json words it; fonts, themes and icons by their own names, as written; our own values in
    /// plain words.
    fn worded(&self, row: &Row, c: &str, cx: &App) -> String {
        let from = row.meta.choices.first().map(String::as_str);
        let label = match from {
            _ if row.meta.labels.contains_key(c) => row.meta.labels.get(c).cloned(),
            _ if row.kind == Kind::Font => Some(c.to_owned()),
            Some("@themes" | "@icons") => Some(c.to_owned()),
            Some("@actions") => (live::design(cx).ui.actions.get(c)).map(|a| a.label.clone()),
            Some(_) | None => None,
        };
        label.unwrap_or_else(|| words(c))
    }

    /// The choice before or after the one at `path`, put there: what the arrows do in its open menu.
    pub(super) fn choose(&mut self, path: &str, back: bool, cx: &mut Context<Self>) {
        let walked = self.walked(cx);
        let Some(known) = walked.rows.iter().find(|k| k.row.path == path) else {
            return;
        };
        let choices = self.choices(&known.row, cx);
        let at = (choices.iter()).position(|c| *c == chosen(&known.row, &known.now, cx));
        let to = match (at, back) {
            (Some(i), true) => i.saturating_sub(1),
            (Some(i), false) => i + 1,
            (None, _) => 0,
        };
        if let Some(c) = choices.get(to) {
            self.apply(path, value(&known.now, c), cx)
        }
    }

    /// The control of a choice: segments for a few short words, else a well with the menu.
    pub(super) fn choice(&self, row: &Row, now: &Value, cx: &mut Context<Self>) -> AnyElement {
        let ui = &self.look.ui.settings.segment;
        let few = &row.meta.choices;
        let letters: usize = few
            .iter()
            .map(|c| self.worded(row, c, cx).chars().count())
            .sum();
        let short = row.kind == Kind::Choice
            && !few.is_empty()
            && !few.iter().any(|c| c.starts_with('@'))
            && few.len() <= ui.most
            && letters <= ui.letters;
        match (self.dress(), short) {
            (Dress::Page, true) => {
                let (me, path, was) = (cx.entity().downgrade(), row.path.clone(), now.clone());
                let choices = (few.iter())
                    .map(|c| {
                        (
                            c.clone(),
                            self.worded(row, c, cx),
                            *c == chosen(row, now, cx),
                        )
                    })
                    .collect();
                segments(
                    SharedString::from(format!("choice {path}")),
                    &self.look,
                    row.name.clone(),
                    choices,
                    move |c: String, _, cx| {
                        let _ = me.update(cx, |s, cx| s.apply(&path, value(&was, &c), cx));
                    },
                    cx,
                )
            }
            (Dress::Page, false) | (Dress::Welcome, _) => self.choice_well(row, now, cx),
        }
    }

    fn choice_well(&self, row: &Row, now: &Value, cx: &mut Context<Self>) -> AnyElement {
        let look = &self.look;
        let path = row.path.clone();
        let open = matches!(&self.mode, Mode::Choice(p) if *p == path);
        let text = word(now);
        // The welcome's menus hang from the well's right end, as they did; a page's from its left.
        let dress = self.dress();
        let corner = match dress {
            Dress::Page => Anchor::TopLeft,
            Dress::Welcome => Anchor::TopRight,
        };
        let menu = open.then(|| {
            let iconed = row.meta.choices.first().is_some_and(|c| c == "@icons");
            let rows = self
                .choices(row, cx)
                .into_iter()
                .map(|c| MenuRow::Item {
                    icon: match iconed {
                        true => c.clone().into(),
                        false => SharedString::default(),
                    },
                    label: self.worded(row, &c, cx).into(),
                    keys: String::new(),
                    on: c == text,
                    lit: false,
                    pick: c,
                })
                .collect();
            let me = cx.entity().downgrade();
            let (pick_me, close_me, at, was) = (me.clone(), me, path.clone(), now.clone());
            div()
                .absolute()
                .top(look.g(8.))
                .map(|d| match dress {
                    Dress::Page => d.left_0(),
                    Dress::Welcome => d.right_0(),
                })
                .child(crate::menu::panel(
                    "choice",
                    look,
                    rows,
                    Place::Hang(corner),
                    move |c: String, _, cx| {
                        let _ = pick_me.update(cx, |s, cx| {
                            s.go(Event::Done, cx);
                            s.apply(&at, value(&was, &c), cx)
                        });
                    },
                    move |_, cx| {
                        let _ = close_me.update(cx, |s, cx| s.go(Event::Done, cx));
                    },
                ))
        });
        let shown = self.worded(row, &text, cx);
        well(SharedString::from(format!("choice {path}")), look)
            .map(|d| self.dressed(d))
            .role(Role::ComboBox)
            .aria_label(SharedString::from(row.name.clone()))
            .aria_value(shown.clone())
            .aria_expanded(open)
            .child(shown)
            .child(icon("chevron-down").color(hsla(look.roles.ink3)))
            // The same press opens and shuts.
            .on_click(cx.listener(move |s, _, _, cx| {
                s.go(
                    match open {
                        true => Event::Done,
                        false => Event::Open(Mode::Choice(path.clone())),
                    },
                    cx,
                )
            }))
            .children(menu)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_choice_is_a_word_or_a_switch_said_in_two() {
        let table = [
            ("a word", json!("here"), "home", json!("home")),
            ("on", json!(false), "true", json!(true)),
            ("off", json!(true), "false", json!(false)),
        ];
        for (name, now, pick, want) in table {
            assert_eq!(value(&now, pick), want, "{name}");
            assert_eq!(word(&want), pick, "{name}");
        }
    }
}
