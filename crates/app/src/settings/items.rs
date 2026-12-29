//! Items of a list and keys of a map: added, duplicated, moved, taken away.

use super::Settings;
use super::mode::{Event, Mode};
use crate::field::FieldEvent;
use crate::live;
use parallax::gpui::Context;
use scute_config::walk::join;
use serde_json::{Value, json};

pub(super) fn add_item(s: &mut Settings, cx: &mut Context<Settings>, path: &str) {
    let Some(Value::Array(items)) = live::value(cx, path).0.cloned() else {
        return;
    };
    let new = (items.last().cloned()).map_or(json!(""), |v| renamed(v, &items));
    s.change(path, &join(path, &items.len().to_string()), new, cx)
}

pub(super) fn duplicate(s: &mut Settings, cx: &mut Context<Settings>, path: &str) {
    let Some((parent, i)) = path.rsplit_once('/') else {
        return;
    };
    let Some(Value::Array(mut items)) = live::value(cx, parent).0.cloned() else {
        return;
    };
    let Some(item) = i.parse::<usize>().ok().and_then(|i| items.get(i).cloned()) else {
        return;
    };
    items.push(renamed(item, &items));
    s.change(parent, parent, Value::Array(items), cx)
}

/// A copy of the theme `name` to make one's own: worn, with its colours open.
pub(super) fn add_theme(s: &mut Settings, cx: &mut Context<Settings>, name: &str) {
    let Some(Value::Array(themes)) = live::value(cx, "themes").0.cloned() else {
        return;
    };
    let Some(theme) = themes.iter().find(|t| t["name"] == name).cloned() else {
        return;
    };
    let own = renamed(theme, &themes);
    let (path, named) = (format!("themes/{}", themes.len()), own["name"].clone());
    s.change("themes", &path, own, cx);
    s.apply("ui/theme", named, cx);
    s.dye(&path, cx)
}

/// Takes the person's own theme at `path` away; worn, the shipped one is worn in its place.
pub(super) fn remove_theme(s: &mut Settings, cx: &mut Context<Settings>, path: &str) {
    if live::value(cx, &join(path, "name")).0 == live::value(cx, "ui/theme").0 {
        s.reset("ui/theme", cx)
    }
    remove(s, cx, path)
}

/// A copy of an item, its `name` (if it has one) marked as a copy no other item has: themes are told apart by name.
fn renamed(mut v: Value, items: &[Value]) -> Value {
    if let Some(Value::String(n)) = v.get_mut("name") {
        n.push_str(" copy");
        while items.iter().any(|t| t["name"] == n.as_str()) {
            n.push_str(" copy");
        }
    }
    v
}

pub(super) fn move_up(s: &mut Settings, cx: &mut Context<Settings>, path: &str) {
    let Some((parent, i)) = path.rsplit_once('/') else {
        return;
    };
    let (Some(Value::Array(mut items)), Ok(i)) =
        (live::value(cx, parent).0.cloned(), i.parse::<usize>())
    else {
        return;
    };
    if i > 0 && i < items.len() {
        items.swap(i, i - 1);
        s.change(parent, parent, Value::Array(items), cx)
    }
}

/// Takes an item or a key away; what pointed at its parent's children lets go, since they shift.
pub(super) fn remove(s: &mut Settings, cx: &mut Context<Settings>, path: &str) {
    let parent = path.rsplit_once('/').map_or(path, |(p, _)| p);
    s.change(parent, path, Value::Null, cx)
}

pub(super) fn add_key(s: &mut Settings, cx: &mut Context<Settings>, path: &str) {
    let at = path.to_owned();
    let typing = s.field(
        "",
        "New name",
        move |s, ev, text, cx| {
            let key = text.trim();
            if *ev != FieldEvent::Submit || key.is_empty() {
                return;
            }
            if live::value(cx, &join(&at, key)).0.is_some() {
                s.notes.insert(at.clone(), "Already there".into());
                return cx.notify();
            }
            // A new key starts as its siblings do: a copy of the first one, or an empty object.
            let like = match live::value(cx, &at).0 {
                Some(Value::Object(m)) => m.values().next().cloned().unwrap_or(json!({})),
                Some(_) | None => json!({}),
            };
            s.apply(&join(&at, key), like, cx)
        },
        cx,
    );
    s.go(
        Event::Open(Mode::AddKey {
            path: path.to_owned(),
            typing,
        }),
        cx,
    )
}
