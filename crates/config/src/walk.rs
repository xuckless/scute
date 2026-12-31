//! The settings pane as data: every value of every data file walked into rows, each with the control that edits it.
//! A field another file grows shows up here by itself; `data/settings.json` only adds names, help, ranges and choices.

use serde::Deserialize;
use serde_json::{Map, Value};
use std::collections::HashMap;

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
    /// The tool (`shell.json` `tools`) it does nothing without: shown only where that one can be had.
    pub needs: Option<String>,
    /// What one item of this list is called, before its number.
    pub item: Option<String>,
    /// Keys an object may hold but ships without, with the value each starts from when set (the field's shape).
    pub offer: Map<String, Value>,
    /// A number is shown, and typed, this many times its value (an opacity in percent).
    pub shown: Option<f64>,
    /// What an empty text shows, and the icon after a text.
    pub empty: String,
    pub icon: String,
}

/// A group of the rail: a quiet name over its pages.
#[derive(Clone, Debug, Deserialize)]
pub struct Group {
    pub name: String,
    pub pages: Vec<Page>,
}

/// A page of the settings. It owns every row under its roots and its cards' paths; the row that both of two pages could
/// have goes to the longer path (`Settings::place`).
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Page {
    pub id: String,
    pub name: String,
    pub icon: String,
    /// What most people look for here, in order, a card each.
    pub cards: Vec<Vec<Item>>,
    /// Every other row under these goes in the page's Advanced fold; on a page with no cards, on the page itself.
    pub roots: Vec<String>,
    /// Pages of its own, opened from its `Part::Pages`.
    pub pages: Vec<Page>,
}

/// One entry of a card: a part drawn by its own code, or a setting's path (a group's brings its rows).
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(untagged)]
pub enum Item {
    Part(Part),
    Row(String),
}

/// What a card can hold beside settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
pub enum Part {
    /// The themes as cards, and a theme's own colours.
    #[serde(rename = "@themes")]
    Themes,
    #[serde(rename = "@shortcuts")]
    Shortcuts,
    /// The recommended tools, and the agents' row.
    #[serde(rename = "@recommend")]
    Recommend,
    #[serde(rename = "@agents")]
    Agents,
    /// The skill that tells agents what Scute can do.
    #[serde(rename = "@skill")]
    Skill,
    /// The rows that add `scee`'s line to a shell's startup file.
    #[serde(rename = "@lines")]
    Lines,
    /// Rex: installing it, and whether it is here.
    #[serde(rename = "@rex")]
    Rex,
    /// The same, where Rex isn't here, on a page that does nothing without it.
    #[serde(rename = "@needsRex")]
    NeedsRex,
    /// Letting a phone or another computer into this computer's Rex.
    #[serde(rename = "@pair")]
    Pair,
    /// `choices`.
    #[serde(rename = "@choices")]
    Choices,
    /// `pictures.sample` in the terminal's own type.
    #[serde(rename = "@sample")]
    Sample,
    /// The app's mark, its version, and its update.
    #[serde(rename = "@about")]
    About,
    /// The welcome, shown again.
    #[serde(rename = "@welcome")]
    Welcome,
    /// What came with the last updates, shown again.
    #[serde(rename = "@news")]
    News,
    /// The licences of what Scute is made of.
    #[serde(rename = "@licences")]
    Licences,
    /// The page's own pages.
    #[serde(rename = "@pages")]
    Pages,
    /// The folder the settings are kept in.
    #[serde(rename = "@folder")]
    Folder,
}

/// Where a row is shown: its page, on a card or in the fold, and the path that put it there.
#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub page: String,
    pub spot: Spot,
    pub base: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Spot {
    Card,
    Fold,
}

/// The words the settings say (`words`).
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Words {
    pub search: String,
    pub results: String,
    pub find_key: String,
    pub finding: String,
    /// `{}` is the chord.
    pub bound: String,
    pub nothing: String,
    pub advanced: String,
    pub back: String,
    pub close: String,
    pub reset_page: String,
    pub import: String,
    pub paste: String,
    pub refused: String,
    pub export: String,
    pub reset: String,
    /// The question before everything is reset, and its two answers.
    pub ask: String,
    pub yes: String,
    pub no: String,
    /// A shortcut waiting for its keys, one with none, and what its glyphs do.
    pub press_keys: String,
    pub unset: String,
    pub add_key: String,
    pub clear_key: String,
    pub reset_key: String,
    pub themes: String,
    /// What puts a shipped theme's own colours back.
    pub unchange: String,
    pub own: String,
    pub colours: String,
    pub done: String,
    pub duplicate: String,
    pub remove: String,
    pub folder: String,
    pub open: String,
    pub welcome: String,
    pub news: String,
    pub again: String,
    pub licences: String,
    /// Rex's server on its row: how it is (`{}` sessions, or just the one), and its button.
    pub running: String,
    pub session: String,
    pub stopped: String,
    pub stopping: String,
    pub stop: String,
    pub unstopped: String,
    pub starting: String,
    pub start: String,
    pub unstarted: String,
}

/// A small picture of a terminal: its lines, each in pieces of (colour role, colour role under it, words).
pub type Picture = Vec<Vec<(String, String, String)>>;

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Pictures {
    /// On each theme's card, and on the Text page.
    pub theme: Picture,
    pub sample: Picture,
}

/// What settings.json says of its paths, (pattern, meta) in order. There are a thousand of each and every row asks, so a
/// pattern with no `*` is found by its path. A key that does not fit `Meta` is named and left out; the rest of its
/// pattern, and every other pattern, still count.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(from = "Vec<(String, Value)>")]
pub struct Patterns {
    metas: Vec<Value>,
    /// Which of `metas` a path with a pattern of its own has.
    exact: HashMap<String, Vec<usize>>,
    /// The patterns with a `*`, and which of `metas` each has.
    any: Vec<(String, usize)>,
}

impl From<Vec<(String, Value)>> for Patterns {
    fn from(paths: Vec<(String, Value)>) -> Patterns {
        let mut out = Patterns::default();
        for (i, (pattern, meta)) in paths.into_iter().enumerate() {
            let keys = match meta {
                Value::Object(keys) => keys,
                _ => Map::new(),
            };
            let fits = keys.into_iter().filter(|(k, v)| {
                let one = Value::Object(Map::from_iter([(k.clone(), v.clone())]));
                serde_json::from_value::<Meta>(one)
                    .inspect_err(|e| log::warn!("settings.json {pattern} {k}: {e}"))
                    .is_ok()
            });
            out.metas.push(Value::Object(fits.collect()));
            match pattern.split('/').any(|part| part == "*") {
                true => out.any.push((pattern, i)),
                false => out.exact.entry(pattern).or_default().push(i),
            }
        }
        out
    }
}

impl Patterns {
    /// What is said of `path`, in the file's order.
    fn of(&self, path: &str) -> Vec<&Value> {
        let any = (self.any.iter()).filter(|(pattern, _)| matches(pattern, path));
        let mut at: Vec<usize> = (self.exact.get(path).into_iter().flatten())
            .chain(any.map(|(_, i)| i))
            .copied()
            .collect();
        at.sort_unstable();
        at.into_iter().map(|i| &self.metas[i]).collect()
    }
}

/// `settings.json`.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    /// The rail, top to bottom.
    pub rail: Vec<Group>,
    pub words: Words,
    pub pictures: Pictures,
    /// (pattern, meta), merged in order: a later match wins field by field.
    pub paths: Patterns,
    /// Shortcut groups, in order: (name, the actions in it). An action in none goes under `general`.
    pub groups: Vec<(String, Vec<String>)>,
    pub general: String,
    /// The system's menu bar after the app's own menu: (name, its runs of actions, a line between each).
    pub menu_bar: Vec<(String, Vec<Vec<String>>)>,
    /// Paths listed first in their fold, in this order (what a person looks for first).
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
    /// What Next says on the last step of the news.
    pub read: String,
    /// What came with each update, newest first. A person who had Scute before is shown what is newer than what they
    /// saw last; a new one gets the welcome, and has then seen it all.
    pub news: Vec<News>,
}

/// What came with an update: the steps that tell of it. `id` is kept in the person's state once they have seen it, so
/// it never changes.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct News {
    pub id: String,
    pub steps: Vec<Step>,
}

/// The steps the welcome's panel goes through, and what its last button says.
#[derive(Clone, Debug, Default)]
pub struct Tour {
    pub done: String,
    pub steps: Vec<Step>,
}

impl Welcome {
    /// Everything, for a new person.
    pub fn whole(&self) -> Tour {
        Tour {
            done: self.done.clone(),
            steps: self.steps.clone(),
        }
    }

    /// What is newer than the news `seen`; all of it for one that isn't there (an older Scute kept none).
    pub fn since(&self, seen: &str) -> Tour {
        let mut steps: Vec<Step> = Vec::new();
        for step in (self.news.iter().take_while(|n| n.id != seen)).flat_map(|n| &n.steps) {
            if !steps.iter().any(|s| s.id == step.id) {
                steps.push(step.clone());
            }
        }
        Tour {
            done: self.read.clone(),
            steps,
        }
    }

    /// The newest news: what a person has seen once a window opened.
    pub fn newest(&self) -> &str {
        self.news.first().map_or("", |n| &n.id)
    }
}

impl Tour {
    /// The steps' ids in order: the panel moves by id, never by place.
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
    #[serde(default)]
    pub when: When,
    #[serde(flatten)]
    pub body: Body,
}

/// Whom a step is for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum When {
    #[default]
    Always,
    /// Only where there is no Rex yet.
    NoRex,
    /// Only on Windows: a fix nobody else needed.
    Windows,
}

/// One thing that is new, in plain words.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Note {
    pub icon: String,
    pub name: String,
}

/// What a step shows under its title, with what that needs.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Body {
    /// The app's mark.
    Hello,
    /// The themes as pictures, then these settings' rows.
    Looks { rows: Vec<String> },
    /// These settings' rows alone.
    Rows { rows: Vec<String> },
    /// Something new to try on a small stage, then these settings' rows.
    Practice {
        trial: Trial,
        sheets: [Sheet; 2],
        rows: Vec<String>,
    },
    /// What is new, line by line.
    Notes { notes: Vec<Note> },
    /// These Recommendations, by tool name.
    Tools { tools: Vec<String> },
    /// Rex's rows: get it, or how it is.
    Rex,
    /// Recommendations' agents row.
    Agents,
    /// What macOS lets the programs do (`permission.rs`); only a Mac has this step.
    Permission,
    /// Your choices.
    Choices,
}

/// What a person tries on the welcome's stage.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Trial {
    /// The second sheet's tab, dragged onto the first's.
    Tabs,
    /// This web address, pressed in the first sheet: the second opens beside it.
    Link(String),
}

/// A small terminal on that stage, and its tab.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Sheet {
    pub name: String,
    pub icon: String,
    pub lines: Picture,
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

    /// What the patterns say about `path`.
    pub fn meta(&self, path: &str) -> Meta {
        let out = (self.paths.of(path).into_iter()).fold(Value::Object(Map::new()), |out, meta| {
            crate::store::merge(&out, meta)
        });
        serde_json::from_value(out).unwrap_or_default()
    }

    /// Every page, each before the pages it opens.
    pub fn pages(&self) -> impl Iterator<Item = &Page> {
        (self.rail.iter())
            .flat_map(|g| &g.pages)
            .flat_map(|p| std::iter::once(p).chain(&p.pages))
    }

    pub fn page(&self, id: &str) -> Option<&Page> {
        self.pages().find(|p| p.id == id)
    }

    /// The page that opens the page `id`; none for a page of the rail.
    pub fn opener(&self, id: &str) -> Option<&Page> {
        self.pages().find(|p| p.pages.iter().any(|q| q.id == id))
    }

    /// Every path a page claims: (the page, where its rows go, the path).
    fn claims(&self) -> impl Iterator<Item = (&Page, Spot, &str)> {
        self.pages().flat_map(|p| {
            let cards = p.cards.iter().flatten().filter_map(move |item| match item {
                Item::Row(path) => Some((p, Spot::Card, path.as_str())),
                Item::Part(_) => None,
            });
            cards.chain(p.roots.iter().map(move |r| (p, Spot::Fold, r.as_str())))
        })
    }

    /// Where the row at `path` is shown: the longest claim it is under. `None` only for a file no page claims, which a
    /// test refuses.
    pub fn place(&self, path: &str) -> Option<Place> {
        self.claims()
            .filter(|(.., base)| under(path, base))
            .max_by_key(|(.., base)| base.len())
            .map(|(page, spot, base)| Place {
                page: page.id.clone(),
                spot,
                base: base.to_owned(),
            })
    }

    /// The fewest paths that together hold all of the page `id`'s settings and none of another page's: what resetting
    /// the page puts back. `keys` names the keys at a path, now and as shipped.
    pub fn own(&self, id: &str, keys: &impl Fn(&str) -> Vec<String>) -> Vec<String> {
        let claims: Vec<(&str, &str)> = self.claims().map(|(p, _, b)| (p.id.as_str(), b)).collect();
        let mut open: Vec<String> = (claims.iter())
            .filter(|(page, _)| *page == id)
            .map(|(_, base)| (*base).to_owned())
            .collect();
        let mut out: Vec<String> = Vec::new();
        while let Some(path) = open.pop() {
            let foreign = |(page, base): &(&str, &str)| *page != id && under(base, &path);
            match claims.iter().any(foreign) {
                false => out.push(path),
                true => open.extend(
                    (keys(&path).iter().map(|k| join(&path, k)))
                        .filter(|p| self.place(p).is_some_and(|at| at.page == id)),
                ),
            }
        }
        // One inside another is already held.
        let held = |p: &String| out.iter().any(|q| q != p && under(p, q));
        let mut least: Vec<String> = out.iter().filter(|p| !held(p)).cloned().collect();
        least.sort();
        least.dedup();
        least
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
        let (offered, item) = (meta.offer.clone(), meta.item.clone());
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
            // A thing is called what it calls itself (a theme, an action); an item of a list without a name, by the
            // list's word for one and its number.
            let numbered = (item.as_deref().filter(|_| kind == Kind::List))
                .map(|word| format!("{word} {}", k.parse::<usize>().map_or(0, |i| i + 1)));
            let named = own_name(v).map(str::to_owned).or(numbered);
            self.walk_into(&join(path, &k), v, depth + 1, named, out);
        }
    }
}

/// What a thing calls itself: its `name`, else its `label`.
fn own_name(v: &Value) -> Option<&str> {
    ["name", "label"]
        .iter()
        .find_map(|key| v.get(key).and_then(Value::as_str).filter(|s| !s.is_empty()))
}

/// Whether `path` is `root` or inside it.
pub fn under(path: &str, root: &str) -> bool {
    path.strip_prefix(root)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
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

    /// Every file's shipped rows.
    fn shipped(s: &Settings) -> Vec<Row> {
        FILES
            .iter()
            .flat_map(|(file, text)| s.walk(file, &serde_json::from_str(text).unwrap()))
            .collect()
    }

    /// Rows with no name or range of their own to give: drawn by a part of their own, or (the bar and its menus)
    /// named elsewhere.
    const UNNAMED: &[&str] = &["themes", "ui/keys", "ui/bar", "ui/menu"];

    #[test]
    fn every_row_has_a_name_and_every_number_a_range() {
        let s = Settings::parse(DEFAULT_SETTINGS).unwrap();
        let rows = shipped(&s);
        let shown = |r: &&Row| !UNNAMED.iter().any(|root| under(&r.path, root));
        for row in rows.iter().filter(shown) {
            let (up, key) = row.path.rsplit_once('/').unwrap_or(("", &row.path));
            let over = rows.iter().find(|r| r.path == up);
            // A key of the person's own (a host, a command, a drawing) is its name.
            let theirs = over.is_some_and(|o| o.meta.map);
            let listed = over.is_some_and(|o| o.meta.item.is_some());
            assert!(
                row.meta.name.is_some() || own_name(&row.value).is_some() || listed || theirs,
                "{}: {key} is shown as it is written",
                row.path
            );
            if row.kind == Kind::Number {
                let (min, max) = (row.meta.min, row.meta.max);
                let v = row.value.as_f64().unwrap_or_default();
                assert!(
                    min.zip(max).is_some_and(|(min, max)| min <= v && v <= max),
                    "{}: {v} has no range that holds it ({min:?} to {max:?})",
                    row.path
                );
            }
        }
    }

    #[test]
    fn every_row_is_on_exactly_one_page() {
        let s = Settings::parse(DEFAULT_SETTINGS).unwrap();
        let rows = shipped(&s);
        for row in &rows {
            let place = s
                .place(&row.path)
                .unwrap_or_else(|| panic!("{} is on no page", row.path));
            let at = s.claims().filter(|(.., base)| *base == place.base).count();
            assert_eq!(at, 1, "{} is claimed {at} times", place.base);
        }
        for (page, _, base) in s.claims() {
            assert!(
                rows.iter().any(|r| r.path == base),
                "{}: no setting {base}",
                page.id
            );
        }
        // A field of a file no page names is still somewhere.
        for path in FILES.map(|(file, _)| join(file, "brandNew")) {
            assert!(s.place(&path).is_some(), "{path} is on no page");
        }
    }

    #[test]
    fn pages_have_ids_names_and_icons_of_their_own() {
        let s = Settings::parse(DEFAULT_SETTINGS).unwrap();
        let icons: Value = serde_json::from_str(crate::DEFAULT_ICONS).unwrap();
        for page in s.pages() {
            let id = &page.id;
            assert_eq!(s.pages().filter(|p| p.id == *id).count(), 1, "{id} twice");
            assert!(!page.name.is_empty(), "{id} has no name");
            assert!(icons["draw"].get(&page.icon).is_some(), "{id}: no icon");
            assert!(
                !page.pages.is_empty()
                    == page
                        .cards
                        .iter()
                        .flatten()
                        .any(|i| *i == Item::Part(Part::Pages)),
                "{id}: pages and the part that opens them go together"
            );
        }
    }

    #[test]
    fn where_rows_go() {
        let s = Settings::parse(DEFAULT_SETTINGS).unwrap();
        // (path, page, where, the path that put it there)
        let table = [
            ("ui/tabs/startIn", "general", Spot::Card, "ui/tabs/startIn"),
            (
                "ui/tabs/keepClosed",
                "general",
                Spot::Fold,
                "ui/tabs/keepClosed",
            ),
            ("ui/tabs/gap", "layout", Spot::Fold, "ui/tabs"),
            ("ui/tabs", "layout", Spot::Fold, "ui/tabs"),
            (
                "ui/pane/opacity",
                "background",
                Spot::Card,
                "ui/pane/opacity",
            ),
            ("ui/pane/opacityElse", "layout", Spot::Fold, "ui/pane"),
            (
                "ui/backdrop/shader/cell/0",
                "drawing",
                Spot::Fold,
                "ui/backdrop/shader",
            ),
            ("ui/keys/newTab", "shortcuts", Spot::Fold, "ui/keys"),
            ("trust/hosts", "privacy", Spot::Fold, "trust"),
            ("shell/tools/0/version", "kit", Spot::Fold, "shell/tools"),
            ("ui/somethingNew", "sizes", Spot::Fold, "ui"),
        ];
        for (path, page, spot, base) in table {
            let want = Place {
                page: page.into(),
                spot,
                base: base.into(),
            };
            assert_eq!(s.place(path), Some(want), "{path}");
        }
        assert_eq!(s.place("nowhere"), None);
    }

    #[test]
    fn a_page_resets_all_of_its_own_and_nothing_else() {
        let s = Settings::parse(DEFAULT_SETTINGS).unwrap();
        let files: Map<String, Value> = FILES
            .iter()
            .map(|(f, t)| ((*f).to_owned(), serde_json::from_str(t).unwrap()))
            .collect();
        let files = Value::Object(files);
        let keys = |path: &str| match files.pointer(&format!("/{path}")) {
            Some(Value::Object(m)) => m.keys().cloned().collect(),
            _ => Vec::new(),
        };
        let own: Vec<(String, Vec<String>)> = s
            .pages()
            .map(|p| (p.id.clone(), s.own(&p.id, &keys)))
            .collect();
        let held = |page: &str| {
            let paths = own
                .iter()
                .find(|(id, _)| id == page)
                .map(|(_, p)| p.clone());
            paths.unwrap_or_default()
        };
        assert!(held("advanced").is_empty() && held("files").is_empty());
        assert_eq!(held("shortcuts"), ["ui/keys"]);
        assert_eq!(
            held("privacy"),
            ["shell/offer", "trust", "ui/paste", "ui/tabs/confirmClose"]
        );
        let mut all = Vec::new();
        leaves(String::new(), &files, &mut all);
        for path in all.iter().map(|p| p.trim_start_matches('/')) {
            let pages: Vec<&str> = (own.iter())
                .filter(|(_, paths)| paths.iter().any(|p| under(path, p)))
                .map(|(id, _)| id.as_str())
                .collect();
            let place = s.place(path).map(|at| at.page);
            assert_eq!(
                pages,
                place.as_deref().into_iter().collect::<Vec<_>>(),
                "{path}"
            );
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
            ("ui/tabs/endPrograms", Kind::Choice),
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
            ]
            .into(),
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

    #[test]
    fn paths_under_a_root() {
        let table = [
            ("itself", "themes/1", "themes/1", true),
            ("a child", "themes/1/ink", "themes/1", true),
            (
                "a sibling with the same start",
                "themes/10",
                "themes/1",
                false,
            ),
            ("the parent", "themes", "themes/1", false),
            ("elsewhere", "ui/grid", "themes", false),
        ];
        for (name, path, root, want) in table {
            assert_eq!(under(path, root), want, "{name}");
        }
    }
}
