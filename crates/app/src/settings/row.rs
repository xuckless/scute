//! One row: its name, its control by kind, its glyphs, and what opens in place below it.

use super::Settings;
use super::items::{add_item, add_key, duplicate, move_up, remove};
use super::mode::{Event, Mode};
use super::numbers::number;
use super::specs_of;
use super::toggle;
use crate::controls::{curve, glyph, hsv_rgb, pad, picker, rgb_hsv, spot, swatch, switch, well};
use crate::field::FieldEvent;
use crate::live;
use crate::look::{Look, hsla, keycaps};
use crate::menu::{Place, Row as MenuRow};
use parallax::gpui::prelude::FluentBuilder as _;
use parallax::gpui::{
    Anchor, AnyElement, AnyView, App, AppContext as _, Bounds, Context, CornerShape, Div,
    FontWeight, InteractiveElement, IntoElement, ParentElement, Pixels, Render, SharedString,
    StatefulInteractiveElement, Styled, Window, div,
};
use parallax::icons::icon;
use scute_config::walk::{Kind, Row, range, words};
use scute_config::{Chord, Platform, Rgb};
use serde_json::{Value, json};
use std::cell::Cell;
use std::hash::{BuildHasher as _, RandomState};
use std::rc::Rc;

impl Settings {
    /// One row: its name, its control, and a reset glyph when it isn't as shipped.
    pub(super) fn row(
        &self,
        row: &Row,
        now: &Value,
        shipped: Option<&Value>,
        depth: usize,
        parent: Option<(Kind, bool)>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let look = &self.look;
        let r = &look.roles;
        let path = row.path.clone();
        let id = |tag: &str| SharedString::from(format!("{tag} {path}"));
        // Shipped themes keep their names and places (the store refuses otherwise), and come first in the list: the
        // first of the person's own has one above it to stay under.
        let shipped_theme = |n: usize| live::value(cx, &format!("themes/{n}")).1.is_some();
        let theme_at = (path.strip_prefix("themes/")).map(|p| p.strip_suffix("/name").unwrap_or(p));
        let theme_at = theme_at.and_then(|n| n.parse::<usize>().ok());
        let fixed = theme_at.is_some_and(shipped_theme);
        let top = theme_at.is_some_and(|n| n == 0 || shipped_theme(n - 1));
        let control = self.control(row, now, shipped, fixed, cx);
        // Typing in place of the control.
        let control = match &self.mode {
            Mode::Edit { path: p, typing } | Mode::AddKey { path: p, typing } if *p == path => {
                div()
                    .w(look.g(64.))
                    .child(typing.field.clone())
                    .into_any_element()
            }
            Mode::Idle
            | Mode::Edit { .. }
            | Mode::AddKey { .. }
            | Mode::Import(_)
            | Mode::Choice(_)
            | Mode::Colour { .. }
            | Mode::Bezier(_)
            | Mode::Scrub { .. }
            | Mode::Record { .. }
            | Mode::FindKey => control,
        };
        // Only what ships can go back; something the person added is taken away instead.
        let changed = shipped.is_some_and(|s| s != now);
        let tools = self.tools(row, shipped, parent, (fixed, top, changed), cx);
        // A theme: its nine colours and a way to wear it.
        let theme = row.kind == Kind::Group
            && path.starts_with("themes/")
            && path.matches('/').count() == 1;
        let (swatches, wear) = self.theme_parts(theme, &path, now, cx);
        let note = self.notes.get(&path).cloned();
        let heading = matches!(row.kind, Kind::Group | Kind::List) && !theme;
        let mut line = div()
            .id(id("row"))
            .group("row")
            .min_h(look.g(9.))
            .pl(look.g(3.) + look.g(4.) * depth as f32)
            .pr(look.g(2.))
            .flex()
            .items_center()
            .gap(look.g(2.))
            .rounded(look.g(2.))
            .corner_shape(CornerShape::Continuous)
            .hover(|d| d.bg(look.wash(0.04)))
            .child(
                // The names make one column and each control starts right after it, never across the window.
                div()
                    .flex_none()
                    .w(look.g((self.label() - 4. * depth as f32).max(0.)))
                    .truncate()
                    .map(|d| {
                        if heading {
                            d.text_size(look.small()).text_color(hsla(r.ink3))
                        } else {
                            d.text_color(hsla(r.ink))
                                .when(theme, |d| d.font_weight(FontWeight::MEDIUM))
                        }
                    })
                    .child(row.name.clone()),
            )
            .children(note.map(|n| {
                div()
                    .max_w(look.g(60.))
                    .truncate()
                    .text_size(look.small())
                    .text_color(hsla(r.red))
                    .child(n)
            }))
            .children(swatches)
            .child(control)
            .children(wear)
            .child(div().flex().items_center().children(tools));
        if row.meta.folded {
            let path = path.clone();
            line = line
                .cursor_pointer()
                .on_click(cx.listener(move |s, _, _, cx| {
                    toggle(&mut s.unfolded, &path);
                    cx.notify()
                }));
        }
        if let Some(help) = row.meta.help.clone() {
            let look = look.clone();
            line = line.tooltip(move |_, cx| -> AnyView {
                let (help, look) = (help.clone(), look.clone());
                cx.new(|_| Tip(help.into(), look)).into()
            });
        }
        let below = self.below(row, now, cx);
        div()
            .flex()
            .flex_col()
            .child(line)
            .children(below)
            .into_any_element()
    }

    /// The control a row's kind asks for; `fixed` is a shipped theme's, whose name stays.
    fn control(
        &self,
        row: &Row,
        now: &Value,
        shipped: Option<&Value>,
        fixed: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let look = &self.look;
        let r = &look.roles;
        let path = row.path.clone();
        let id = |tag: &str| SharedString::from(format!("{tag} {path}"));
        let me = cx.entity().downgrade();
        match row.kind {
            Kind::Group | Kind::List => div().into_any_element(),
            Kind::Switch => {
                let me = me.clone();
                let path = path.clone();
                switch(
                    id("sw"),
                    look,
                    now.as_bool().unwrap_or(false),
                    move |v, _, cx| {
                        let _ = me.update(cx, |s, cx| s.apply(&path, json!(v), cx));
                    },
                )
            }
            Kind::Number => self.number(row, now, shipped, cx),
            Kind::Colour => self.colour_well(row, now, cx),
            Kind::Choice | Kind::Font => self.choice_well(row, now, cx),
            Kind::Bezier => {
                let b = bezier(now);
                well(id("bezier"), look)
                    .child(div().w(look.g(8.)).h(look.g(5.)).child(curve(
                        look,
                        b,
                        false,
                        Rc::default(),
                    )))
                    .child(b.map(|n| format!("{n}")).join(", "))
                    .on_click(cx.listener({
                        let path = path.clone();
                        move |s, _, _, cx| s.go(Event::Open(Mode::Bezier(path.clone())), cx)
                    }))
                    .into_any_element()
            }
            Kind::Key => {
                let caps = specs_of(cx, path.rsplit('/').next().unwrap_or_default())
                    .first()
                    .and_then(|s| Chord::parse(s, Platform::current()))
                    .map(|c| keycaps(&c).join(" "))
                    .unwrap_or_default();
                div()
                    .text_color(hsla(r.ink3))
                    .child(caps)
                    .into_any_element()
            }
            Kind::Text | Kind::Icon if fixed => div()
                .text_color(hsla(r.ink))
                .child(now.as_str().unwrap_or_default().to_owned())
                .into_any_element(),
            Kind::Text | Kind::Icon => self.text_well(row, now, cx),
        }
    }

    fn colour_well(&self, row: &Row, now: &Value, cx: &mut Context<Self>) -> AnyElement {
        let look = &self.look;
        let path = row.path.clone();
        let id = |tag: &str| SharedString::from(format!("{tag} {path}"));
        let c = now.as_str().and_then(Rgb::parse).unwrap_or(Rgb([0; 3]));
        well(id("colour"), look)
            .child(swatch(look, c, look.g(4.)))
            .child(c.hex())
            .on_click(cx.listener({
                let path = path.clone();
                move |s, _, _, cx| {
                    let at = path.clone();
                    // The knobs follow the hex as soon as it reads as a colour.
                    let typing = s.field(
                        &c.hex(),
                        "#000000",
                        move |s, ev, text, cx| {
                            if *ev != FieldEvent::Change {
                                return;
                            }
                            if let Some(typed) = Rgb::parse(text) {
                                s.go(Event::Hsv(rgb_hsv(typed.0)), cx);
                                s.apply(&at, json!(typed.hex()), cx)
                            }
                        },
                        cx,
                    );
                    s.go(
                        Event::Open(Mode::Colour {
                            path: path.clone(),
                            hsv: rgb_hsv(c.0),
                            typing,
                        }),
                        cx,
                    )
                }
            }))
            .into_any_element()
    }

    fn choice_well(&self, row: &Row, now: &Value, cx: &mut Context<Self>) -> AnyElement {
        let look = &self.look;
        let r = &look.roles;
        let path = row.path.clone();
        let id = |tag: &str| SharedString::from(format!("{tag} {path}"));
        let me = cx.entity().downgrade();
        let open = matches!(&self.mode, Mode::Choice(p) if *p == path);
        let text = now.as_str().unwrap_or_default().to_owned();
        // A choice as settings.json words it; fonts, themes and icons by their own names, as written; our
        // own values in plain words.
        let shown = |c: &str| match row.meta.labels.get(c) {
            Some(l) => l.clone(),
            None if row.kind == Kind::Font
                || matches!(
                    row.meta.choices.first().map(String::as_str),
                    Some("@themes" | "@icons")
                ) =>
            {
                c.to_owned()
            }
            None if row.meta.choices.first().is_some_and(|c| c == "@actions") => {
                match live::design(cx).ui.actions.get(c) {
                    Some(a) => a.label.clone(),
                    None => words(c),
                }
            }
            None => words(c),
        };
        let menu = open.then(|| {
            let choices: Vec<String> = match row.meta.choices.first().map(String::as_str) {
                _ if row.kind == Kind::Font => self.fonts.clone(),
                Some("@themes") => live::design(cx)
                    .themes
                    .iter()
                    .map(|t| t.name.clone())
                    .collect(),
                Some("@icons") => live::design(cx).icons.draw.keys().cloned().collect(),
                Some("@actions") => crate::shell::ACTIONS
                    .iter()
                    .map(|(n, ..)| (*n).to_owned())
                    .collect(),
                Some("@looks") => parallax_looks::LOOKS
                    .iter()
                    .map(|(n, _)| (*n).to_owned())
                    .collect(),
                _ => row.meta.choices.clone(),
            };
            let rows = choices
                .into_iter()
                .map(|c| MenuRow::Item {
                    icon: if row.meta.choices.first().is_some_and(|c| c == "@icons") {
                        c.clone().into()
                    } else {
                        "".into()
                    },
                    label: shown(&c).into(),
                    keys: String::new(),
                    on: c == text,
                    lit: false,
                    pick: c,
                })
                .collect();
            let (pick_me, close_me, at) = (me.clone(), me.clone(), path.clone());
            div()
                .absolute()
                .top(look.g(8.))
                .right_0()
                .child(crate::menu::panel(
                    "choice",
                    look,
                    rows,
                    Place::Hang(Anchor::TopRight),
                    move |c: String, _, cx| {
                        let _ = pick_me.update(cx, |s, cx| {
                            s.go(Event::Done, cx);
                            s.apply(&at, json!(c), cx)
                        });
                    },
                    move |_, cx| {
                        let _ = close_me.update(cx, |s, cx| s.go(Event::Done, cx));
                    },
                ))
        });
        well(id("choice"), look)
            .child(shown(&text))
            .child(icon("chevron-down").color(hsla(r.ink3)))
            .on_click(cx.listener({
                let path = path.clone();
                move |s, _, _, cx| s.go(Event::Open(Mode::Choice(path.clone())), cx)
            }))
            .children(menu)
            .into_any_element()
    }

    fn text_well(&self, row: &Row, now: &Value, cx: &mut Context<Self>) -> AnyElement {
        let look = &self.look;
        let r = &look.roles;
        let path = row.path.clone();
        let id = |tag: &str| SharedString::from(format!("{tag} {path}"));
        let text = match now {
            Value::String(s) => s.clone(),
            v => v.to_string(),
        };
        let kind = row.kind;
        well(id("text"), look)
            .max_w(look.g(80.))
            .when(kind == Kind::Icon, |d| {
                d.child(
                    icon(SharedString::from(
                        path.rsplit('/').next().unwrap_or_default().to_owned(),
                    ))
                    .color(hsla(r.ink)),
                )
            })
            .child(div().min_w_0().truncate().child(text))
            .on_click(cx.listener({
                let path = path.clone();
                move |s, _, _, cx| s.edit(&path, kind, cx)
            }))
            .into_any_element()
    }

    /// The glyphs after a row's control: shuffle, add, a list item's moves, and back to the default.
    fn tools(
        &self,
        row: &Row,
        shipped: Option<&Value>,
        parent: Option<(Kind, bool)>,
        (fixed, top, changed): (bool, bool, bool),
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let look = &self.look;
        let path = row.path.clone();
        let id = |tag: &str| SharedString::from(format!("{tag} {path}"));
        let me = cx.entity().downgrade();
        let on = {
            let me = me.clone();
            move |f: fn(&mut Settings, &mut Context<Settings>, &str), path: String| {
                let me = me.clone();
                move |_: &mut Window, cx: &mut App| {
                    let _ = me.update(cx, |s, cx| f(s, cx, &path));
                }
            }
        };
        let mut tools: Vec<AnyElement> = Vec::new();
        if row.meta.shuffle {
            let me = me.clone();
            let (path, meta, ship) = (
                path.clone(),
                row.meta.clone(),
                shipped.and_then(Value::as_f64).unwrap_or(0.),
            );
            tools.push(
                glyph(id("shuffle"), look, "shuffle", "Shuffle", move |_, cx| {
                    let (min, max, step) = range(&meta, ship);
                    let t = (RandomState::new().hash_one(0u8) % 1_000_000) as f64 / 1e6;
                    let v = ((min + (max - min) * t) / step).round() * step;
                    let _ = me.update(cx, |s, cx| s.put_number(&path, v, cx));
                })
                .into_any_element(),
            );
        }
        if row.kind == Kind::List || row.meta.map {
            let list = row.kind == Kind::List;
            tools.push(
                glyph(
                    id("add"),
                    look,
                    "plus",
                    "Add",
                    on(if list { add_item } else { add_key }, path.clone()),
                )
                .into_any_element(),
            );
        }
        if let Some((kind, map)) = parent {
            if kind == Kind::List && !top {
                tools.push(
                    glyph(
                        id("up"),
                        look,
                        "chevron-up",
                        "Move up",
                        on(move_up, path.clone()),
                    )
                    .into_any_element(),
                );
            }
            if kind == Kind::List {
                tools.push(
                    glyph(
                        id("copy"),
                        look,
                        "copy",
                        "Duplicate",
                        on(duplicate, path.clone()),
                    )
                    .into_any_element(),
                );
            }
            if (kind == Kind::List || map) && !fixed {
                tools.push(
                    glyph(id("remove"), look, "x", "Remove", on(remove, path.clone()))
                        .into_any_element(),
                );
            }
        }
        if changed {
            tools.push(
                glyph(
                    id("reset"),
                    look,
                    "reset",
                    "Back to the default",
                    on(|s, cx, p| s.reset(p, cx), path.clone()),
                )
                .into_any_element(),
            );
        }
        tools
    }

    /// A theme's swatches and its way to be worn; nothing for any other row.
    fn theme_parts(
        &self,
        theme: bool,
        path: &str,
        now: &Value,
        cx: &mut Context<Self>,
    ) -> (Option<Div>, Option<AnyElement>) {
        let look = &self.look;
        let r = &look.roles;
        let id = |tag: &str| SharedString::from(format!("{tag} {path}"));
        let me = cx.entity().downgrade();
        let worn = theme
            && now.get("name").and_then(Value::as_str) == Some(live::design(cx).ui.theme.as_str());
        let swatches = theme.then(|| {
            div().flex().gap(look.g(1.)).children(
                [
                    "ground", "ink", "accent", "red", "green", "yellow", "blue", "magenta", "cyan",
                ]
                .iter()
                .filter_map(|k| now.get(*k).and_then(Value::as_str).and_then(Rgb::parse))
                .map(|c| swatch(look, c, look.g(4.))),
            )
        });
        let wear = theme.then(|| {
            let name = now
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            if worn {
                div()
                    .size(look.g(7.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon("check").color(hsla(r.accent)))
                    .into_any_element()
            } else {
                let me = me.clone();
                glyph(
                    id("wear"),
                    look,
                    "contrast",
                    "Wear this theme",
                    move |_, cx| {
                        let _ = me.update(cx, |s, cx| s.apply("ui/theme", json!(name), cx));
                    },
                )
                .into_any_element()
            }
        });
        (swatches, wear)
    }

    /// What opens in place under a row: the colour picker, the Bézier's handles.
    fn below(&self, row: &Row, now: &Value, cx: &mut Context<Self>) -> Option<AnyElement> {
        let look = &self.look;
        match &self.mode {
            Mode::Colour {
                path: p,
                hsv,
                typing,
            } if *p == row.path => {
                let path = p.clone();
                let me = cx.entity().downgrade();
                Some(
                    div()
                        .pl(look.g(5. + self.label()))
                        .pb(look.g(2.))
                        .flex()
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(look.g(2.))
                                .child(picker(look, *hsv, move |hsv, _, cx| {
                                    let _ = me.update(cx, |s, cx| {
                                        let hexed = Rgb(hsv_rgb(hsv)).hex();
                                        s.go(Event::Hsv(hsv), cx);
                                        if let Mode::Colour { typing, .. } = &s.mode {
                                            let f = typing.field.clone();
                                            f.update(cx, |f, cx| f.set_text(&hexed, cx));
                                        }
                                        s.apply(&path, json!(hexed), cx)
                                    });
                                }))
                                .child(typing.field.clone()),
                        )
                        .into_any_element(),
                )
            }
            Mode::Bezier(p) if *p == row.path => {
                let b = bezier(now);
                let seen: Rc<Cell<Bounds<Pixels>>> = Rc::default();
                let me = cx.entity().downgrade();
                let path = p.clone();
                let drag = {
                    let seen = seen.clone();
                    move |at, _: &mut Window, cx: &mut App| {
                        let (x, y) = spot(&seen, at, true);
                        // The nearer handle follows; y may leave 0..1 in the data, not here.
                        let mut b = b;
                        let near = (x - b[0]).hypot(y - b[1]) > (x - b[2]).hypot(y - b[3]);
                        let i = if near { 2 } else { 0 };
                        (b[i], b[i + 1]) = ((x * 100.).round() / 100., (y * 100.).round() / 100.);
                        // Through f64 so the file holds 0.53, not 0.5299999713897705.
                        let b: Option<Vec<Value>> =
                            b.iter().map(|v| number(f64::from(*v))).collect();
                        if let Some(b) = b {
                            let _ = me.update(cx, |s, cx| s.apply(&path, Value::Array(b), cx));
                        }
                    }
                };
                Some(
                    div()
                        .pb(look.g(2.))
                        .pl(look.g(5. + self.label()))
                        .flex()
                        .child(
                            pad(SharedString::from(format!("bezier-pad {}", p)), drag)
                                .size(look.g(40.))
                                .p(look.g(2.))
                                .rounded(look.g(2.))
                                .corner_shape(CornerShape::Continuous)
                                .bg(hsla(look.roles.well))
                                .child(curve(look, b, true, seen)),
                        )
                        .into_any_element(),
                )
            }
            Mode::Idle
            | Mode::Edit { .. }
            | Mode::AddKey { .. }
            | Mode::Import(_)
            | Mode::Choice(_)
            | Mode::Colour { .. }
            | Mode::Bezier(_)
            | Mode::Scrub { .. }
            | Mode::Record { .. }
            | Mode::FindKey => {
                (row.path == "ui/wallpaper/file").then(|| crate::wallpaper::shelf(look))
            }
        }
    }
}

fn bezier(v: &Value) -> [f32; 4] {
    let n = |i: usize| v.get(i).and_then(Value::as_f64).unwrap_or(0.) as f32;
    [n(0), n(1), n(2), n(3)]
}

/// Help for a row, on hover only: words on the menus' frost.
pub struct Tip(pub SharedString, pub Look);

impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let look = &self.1;
        div()
            .min_w(look.g(48.))
            .max_w(look.g(80.))
            .px(look.g(2.))
            .py(look.g(1.5))
            .rounded(look.g(2.))
            .corner_shape(CornerShape::Continuous)
            .backdrop(look.milk(0.72))
            .font_family(SharedString::from(look.ui.kind.text.clone()))
            .text_size(look.small())
            .text_color(hsla(look.roles.ink2))
            .child(self.0.clone())
    }
}
