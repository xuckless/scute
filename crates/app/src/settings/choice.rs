//! A choice: a few short words side by side, or a list to pick from (`pick.rs`).

use super::Settings;
use crate::controls::segments;
use crate::live;
use crate::pick::Pick;
use parallax::gpui::{AnyElement, App, Context, IntoElement, SharedString};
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

    /// The control of a choice: segments for a few short words, else a list.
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
        let (me, path, was) = (cx.entity().downgrade(), row.path.clone(), now.clone());
        let id = SharedString::from(format!("choice {path}"));
        let pick = move |c: &str, cx: &mut App| {
            let _ = me.update(cx, |s, cx| s.apply(&path, value(&was, c), cx));
        };
        match short {
            true => {
                let choices = (few.iter())
                    .map(|c| {
                        (
                            c.clone(),
                            self.worded(row, c, cx),
                            *c == chosen(row, now, cx),
                        )
                    })
                    .collect();
                let name = row.name.clone();
                segments(
                    id,
                    &self.look,
                    name,
                    choices,
                    move |c, _, cx| pick(&c, cx),
                    cx,
                )
            }
            false => {
                let items = (self.choices(row, cx).into_iter())
                    .map(|c| (self.worded(row, &c, cx).into(), c.into()))
                    .map(|(words, c)| (c, words))
                    .collect();
                let is = (row.name.clone().into(), word(now).into());
                Pick::new(id, &self.look, is, items, move |c, _, cx| pick(&c, cx))
                    .into_any_element()
            }
        }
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
