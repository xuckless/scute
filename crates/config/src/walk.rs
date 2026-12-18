//! The settings pane as data: every value of every data file walked into rows, each with the control that edits it.
//! A field another file grows shows up here by itself; `data/settings.json` only adds names, help, ranges and choices.

use serde::Deserialize;
use serde_json::{Map, Value};

pub const DEFAULT_SETTINGS: &str = include_str!("../../../data/settings.json");

/// The control a row wears.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    /// A heading over the rows under it (an object).
    Group,
    /// A list of items, added, removed and moved (an array); its items follow as rows of their own.
    List,
    Switch,
    Number,
    Text,
    Colour,
    Choice,
    /// Four numbers: a cubic Bézier's two handles.
    Bezier,
    Key,
    Font,
    Icon,
}

/// What `settings.json` says about the paths a pattern matches (`*` is any one part).
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Meta {
    pub name: Option<String>,
    /// Shown on hover only.
    pub help: Option<String>,
    pub kind: Option<Kind>,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub step: Option<f64>,
    pub choices: Vec<String>,
    /// What each choice is called, when its value isn't plain words (`click` is "After a click").
    pub labels: std::collections::BTreeMap<String, String>,
    pub unit: Option<String>,
    /// A number with a shuffle glyph that picks a random value.
    pub shuffle: bool,
    /// An object whose keys are the person's (hosts, commands): keys can be added and taken away.
    pub map: bool,
    /// Left out of the pane.
    pub hidden: bool,
    /// Keys an object may hold but ships without, with the value each starts from when set (the field's shape).
    pub offer: Map<String, Value>,
    /// A group shown as one row until pressed open (a theme).
    pub folded: bool,
}

/// A section in the pane's rail.
#[derive(Clone, Debug, Deserialize)]
pub struct Section {
    /// The path its rows start with (`ui/backdrop`, `trust`).
    pub path: String,
    pub name: String,
    pub icon: String,
    /// More paths shown in it, each under a quiet heading of its own (an advanced section gathering several).
    #[serde(default)]
    pub also: Vec<String>,
}

/// `settings.json`.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    /// The rail, top to bottom; a path in none of them goes in a section named after its file.
    pub sections: Vec<Section>,
    /// (pattern, meta), merged in order: a later match wins field by field.
    pub paths: Vec<(String, Value)>,
    /// Shortcut groups, in order: (name, the actions in it). An action in none goes under `general`.
    pub groups: Vec<(String, Vec<String>)>,
    pub general: String,
    /// Paths listed first in their section, in this order (what a person looks for first).
    pub first: Vec<String>,
    /// What the first start offers, all of it off until turned on.
    pub choices: Vec<Choices>,
    /// The welcome the first start opens on.
    pub welcome: Welcome,
}

/// The welcome: a few steps in order, each one screen, and the words on its buttons. Every word a person reads in it
/// is here.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct Welcome {
    pub next: String,
    pub back: String,
    pub skip: String,
    /// What Next says on the last step.
    pub done: String,
    pub steps: Vec<Step>,
}

impl Welcome {
    /// The steps' ids in order: the welcome moves by id, never by place.
    pub fn ids(&self) -> Vec<String> {
        self.steps.iter().map(|s| s.id.clone()).collect()
    }
}

/// One step of the welcome.
#[derive(Clone, Debug, Deserialize)]
pub struct Step {
    pub id: String,
    /// Its short name in the row of steps.
    pub name: String,
    pub icon: String,
    pub title: String,
    /// One plain line under the title.
    pub about: String,
    #[serde(flatten)]
    pub body: Body,
}

/// What a step shows under its title, with what that needs.
#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Body {
    /// The app's mark.
    Hello,
    /// These settings' rows, as the pane draws them.
    Rows { rows: Vec<String> },
    /// These Recommendations, by tool name.
    Tools { tools: Vec<String> },
    /// Recommendations' agents row.
    Agents,
    /// Your choices.
    Choices,
}

/// Choices that belong together, under one switch.
#[derive(Clone, Debug, Deserialize)]
pub struct Choices {
    pub name: String,
    pub choices: Vec<Choice>,
}

/// One thing a person can turn on, said in plain words.
#[derive(Clone, Debug, Deserialize)]
pub struct Choice {
    pub name: String,
    pub about: String,
    /// Each setting it changes, with its value off and on.
    pub set: std::collections::BTreeMap<String, [Value; 2]>,
}

/// One line of the pane.
#[derive(Clone, Debug)]
pub struct Row {
    /// Its place in the files (`ui/backdrop/seed`).
    pub path: String,
    pub depth: usize,
    pub kind: Kind,
    pub meta: Meta,
    /// The plain name shown.
    pub name: String,
    /// Its value as walked: the file's, or the offered start for a key the file doesn't hold.
    pub value: Value,
}

impl Settings {
    pub fn parse(text: &str) -> Result<Settings, serde_json::Error> {
        serde_json::from_str(text)
    }

    /// What the patterns say about `path`. A key that does not fit `Meta` is named and left out; the rest of its
    /// pattern, and every other pattern, still count.
    pub fn meta(&self, path: &str) -> Meta {
        let mut out = Value::Object(Map::new());
        for (pattern, meta) in self.paths.iter().filter(|(p, _)| matches(p, path)) {
            let Value::Object(keys) = meta else { continue };
            let fits = keys.iter().filter(|(k, v)| {
                let one = Value::Object(Map::from_iter([((*k).clone(), (*v).clone())]));
                let fit = serde_json::from_value::<Meta>(one);
                if let Err(e) = &fit {
                    log::warn!("settings.json {pattern} {k}: {e}");
                }
                fit.is_ok()
            });
            out = crate::store::merge(
                &out,
                &Value::Object(fits.map(|(k, v)| (k.clone(), v.clone())).collect()),
            );
        }
        serde_json::from_value(out).unwrap_or_default()
    }

    /// The section a path is in, and the prefix that put it there: the longest section path (or `also` path) it
    /// starts with, else its file.
    pub fn section<'a>(&'a self, path: &'a str) -> (&'a str, &'a str) {
        let under = |p: &str| path == p || path.starts_with(&format!("{p}/"));
        self.sections
            .iter()
            .flat_map(|s| {
                std::iter::once(&s.path)
                    .chain(&s.also)
                    .map(move |p| (s.path.as_str(), p.as_str()))
            })
            .filter(|(_, p)| under(p))
            .max_by_key(|(_, p)| p.len())
            .unwrap_or_else(|| {
                let file = path.split('/').next().unwrap_or(path);
                (file, file)
            })
    }

    /// Every row under `path`, whose value is `value`.
    pub fn walk(&self, path: &str, value: &Value) -> Vec<Row> {
        let mut rows = Vec::new();
        self.walk_into(path, value, 0, None, &mut rows);
        rows
    }

    fn walk_into(
        &self,
        path: &str,
        value: &Value,
        depth: usize,
        name: Option<String>,
        out: &mut Vec<Row>,
    ) {
        let meta = self.meta(path);
        if meta.hidden {
            return;
        }
        let key = path.rsplit('/').next().unwrap_or(path);
        let name = meta.name.clone().or(name).unwrap_or_else(|| words(key));
        let kind = meta.kind.unwrap_or(match value {
            Value::Object(_) => Kind::Group,
            Value::Array(_) => Kind::List,
            Value::Bool(_) => Kind::Switch,
            Value::Number(_) => Kind::Number,
            _ if !meta.choices.is_empty() => Kind::Choice,
            Value::String(s) if s.starts_with('#') && crate::Rgb::parse(s).is_some() => {
                Kind::Colour
            }
            _ => Kind::Text,
        });
        let offered = meta.offer.clone();
        out.push(Row {
            path: path.to_owned(),
            depth,
            kind,
            meta,
            name,
            value: value.clone(),
        });
        let kids: Vec<(String, &Value)> = match (kind, value) {
            (Kind::Group, Value::Object(m)) => m
                .iter()
                .chain(offered.iter().filter(|(k, _)| !m.contains_key(*k)))
                .map(|(k, v)| (k.clone(), v))
                .collect(),
            (Kind::List, Value::Array(a)) => a
                .iter()
                .enumerate()
                .map(|(i, v)| (i.to_string(), v))
                .collect(),
            _ => Vec::new(),
        };
        for (k, v) in kids {
            // An item of a list is named by its own `name` when it has one (a theme).
            let named = v.get("name").and_then(Value::as_str).map(str::to_owned);
            let item = (kind == Kind::List)
                .then(|| format!("Item {}", k.parse::<usize>().map_or(0, |i| i + 1)));
            self.walk_into(&join(path, &k), v, depth + 1, named.or(item), out);
        }
    }
}

/// `path` and one more part, escaped as a JSON pointer escapes it.
pub fn join(path: &str, key: &str) -> String {
    format!("{path}/{}", key.replace('~', "~0").replace('/', "~1"))
}

/// A key as plain words: `dotStrength` and `local_files` become "Dot strength" and "Local files".
pub fn words(key: &str) -> String {
    let mut out = String::new();
    for (i, c) in key.chars().enumerate() {
        match c {
            '_' | '-' => out.push(' '),
            c if i == 0 => out.extend(c.to_uppercase()),
            c if c.is_uppercase() => {
                out.push(' ');
                out.extend(c.to_lowercase())
            }
            c => out.push(c),
        }
    }
    out
}

/// Whether `path` fits `pattern` part for part, `*` fitting any one part.
pub fn matches(pattern: &str, path: &str) -> bool {
    let (mut p, mut q) = (pattern.split('/'), path.split('/'));
    loop {
        match (p.next(), q.next()) {
            (None, None) => return true,
            (Some(a), Some(b)) if a == "*" || a == b => {}
            _ => return false,
        }
    }
}

/// A number's (min, max, step) from its meta, else guessed from the value it ships with.
pub fn range(meta: &Meta, shipped: f64) -> (f64, f64, f64) {
    let whole = shipped.fract() == 0.;
    let a = shipped.abs();
    let guess = if a == 0. || (a <= 1. && !whole) {
        1.
    } else {
        (a * 4.).max(1.)
    };
    let max = meta.max.unwrap_or(guess);
    let min = meta.min.unwrap_or(if shipped < 0. { -guess } else { 0. });
    let max = max.max(min);
    let step = meta
        .step
        .unwrap_or(if whole && max - min > 2. { 1. } else { 0.01 });
    // A zero/negative/non-finite step would divide by it downstream; fall back to the guess.
    let step = if step > 0. && step.is_finite() {
        step
    } else if whole && max - min > 2. {
        1.
    } else {
        0.01
    };
    (min, max, step)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::FILES;

    fn leaves(path: String, v: &Value, out: &mut Vec<String>) {
        match v {
            Value::Object(m) if !m.is_empty() => {
                m.iter().for_each(|(k, v)| leaves(join(&path, k), v, out))
            }
            Value::Array(a) if !a.is_empty() => a
                .iter()
                .enumerate()
                .for_each(|(i, v)| leaves(join(&path, &i.to_string()), v, out)),
            _ => out.push(path),
        }
    }

    #[test]
    fn every_leaf_is_a_row_with_a_control() {
        let s = Settings::parse(DEFAULT_SETTINGS).unwrap();
        for (file, text) in FILES {
            let value: Value = serde_json::from_str(text).unwrap();
            let rows = s.walk(file, &value);
            let mut all = Vec::new();
            leaves(file.to_owned(), &value, &mut all);
            for path in all {
                let parts: Vec<&str> = path.split('/').collect();
                // Left out on purpose: the path, or one it is inside, is hidden.
                let hidden = (1..=parts.len()).any(|n| s.meta(&parts[..n].join("/")).hidden);
                // Edited whole by a row it is inside (a Bézier).
                let whole = rows.iter().any(|r| {
                    path.starts_with(&format!("{}/", r.path))
                        && !matches!(r.kind, Kind::Group | Kind::List)
                });
                // An empty map takes new keys.
                let row = rows.iter().find(|r| r.path == path);
                assert!(
                    hidden
                        || whole
                        || row.is_some_and(|r| r.kind != Kind::Group
                            || r.meta.map
                            || !r.meta.offer.is_empty()),
                    "{path} has no control"
                );
            }
        }
    }

    #[test]
    fn every_row_is_in_a_section_of_the_rail() {
        let s = Settings::parse(DEFAULT_SETTINGS).unwrap();
        for (file, text) in FILES {
            let value: Value = serde_json::from_str(text).unwrap();
            for row in s.walk(file, &value) {
                let (section, _) = s.section(&row.path);
                assert!(
                    s.sections.iter().any(|x| x.path == section),
                    "{} is in no section",
                    row.path
                );
            }
        }
    }

    #[test]
    fn rows_take_their_kind() {
        let s = Settings::parse(DEFAULT_SETTINGS).unwrap();
        let ui: Value = serde_json::from_str(crate::DEFAULT_UI).unwrap();
        let themes: Value = serde_json::from_str(crate::DEFAULT_THEMES).unwrap();
        let rows: Vec<Row> = [s.walk("ui", &ui), s.walk("themes", &themes)].concat();
        let kind = |p: &str| rows.iter().find(|r| r.path == p).map(|r| r.kind);
        let table = [
            ("ui/type/size", Kind::Number),
            ("ui/window/blur", Kind::Switch),
            ("ui/backdrop/field/ramp", Kind::Number),
            ("ui/tabs/side", Kind::Choice),
            ("ui/motion/out", Kind::Bezier),
            ("ui/keys/newTab", Kind::Key),
            ("ui/type/text", Kind::Font),
            ("ui/type/monoFallbacks", Kind::List),
            ("themes/0/accent", Kind::Colour),
            ("themes/0", Kind::Group),
        ];
        for (path, want) in table {
            assert_eq!(kind(path), Some(want), "{path}");
        }
    }

    #[test]
    fn a_bad_meta_key_costs_only_itself() {
        let s = Settings {
            paths: vec![
                ("a/*".into(), serde_json::json!({"min": "low", "help": "x"})),
                ("a/b".into(), serde_json::json!({"name": "Bee", "max": 5})),
            ],
            ..Settings::default()
        };
        let m = s.meta("a/b");
        assert_eq!(
            (m.name.as_deref(), m.help.as_deref(), m.min, m.max),
            (Some("Bee"), Some("x"), None, Some(5.))
        );
    }

    #[test]
    fn names_and_patterns() {
        let table = [
            ("dotStrength", "Dot strength"),
            ("local_files", "Local files"),
            ("fps", "Fps"),
        ];
        for (key, want) in table {
            assert_eq!(words(key), want);
        }
        let table = [
            ("ui/keys/*", "ui/keys/newTab", true),
            ("ui/keys/*", "ui/keys", false),
            ("themes/*/name", "themes/3/name", true),
            ("ui/type", "ui/types", false),
        ];
        for (pattern, path, want) in table {
            assert_eq!(matches(pattern, path), want, "{pattern} {path}");
        }
    }
}
