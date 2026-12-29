//! One row: its name, its control by kind, its glyphs, and what opens in place below it.

use super::Settings;
use super::items::{add_item, add_key, duplicate, move_up, remove};
use super::mode::{Event, Mode};
use super::numbers::number;
use super::specs_of;
use crate::controls::{
    Dress, curve, glyph, hsv_rgb, line, pad, picker, reach, rgb_hsv, spot, swatch, switch, toggle,
    well,
};
use crate::field::FieldEvent;
use crate::live;
use crate::look::{Look, hsla, keycaps};
use parallax::gpui::prelude::FluentBuilder as _;
use parallax::gpui::{
    AnyElement, AnyView, App, AppContext as _, Bounds, Context, CornerShape, Div,
    InteractiveElement, IntoElement, ParentElement, Pixels, Render, Role, SharedString, Stateful,
    StatefulInteractiveElement, Styled, Window, div,
};
use parallax::icons::icon;
use scute_config::walk::{Kind, Row, range};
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
        let ui = self.row_ui();
        let path = row.path.clone();
        let id = |tag: &str| SharedString::from(format!("{tag} {path}"));
        let control = self.control(row, now, shipped, cx);
        let indent = STEP * depth as f32;
        let heading = matches!(row.kind, Kind::Group | Kind::List);
        // The names make one column and each control starts right after it, never across the window.
        let name = div()
            .flex_none()
            .w(look.g((ui.name - indent).max(0.)))
            .map(|d| match self.dress() {
                // A long name takes a second line.
                Dress::Page => d.py(look.g(1.)),
                Dress::Welcome => d.truncate(),
            })
            .map(|d| match heading {
                true => d.text_size(look.small()).text_color(hsla(r.ink3)),
                false => d.text_color(hsla(r.ink)),
            })
            .child(row.name.clone());
        // Only what ships can go back; something the person added is taken away instead.
        let changed = shipped.is_some_and(|s| s != now);
        let body = div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(look.g(look.ui.settings.well.gap))
            .children(self.note(&path))
            .child(control)
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .children(self.tools(row, shipped, parent, changed, cx)),
            );
        let mut line = line(id("row"), look, &ui)
            .pl(look.g(ui.pad + indent))
            .child(name)
            .child(body);
        if let Some(help) = row.meta.help.clone() {
            line = self.tipped(line, help);
        }
        div()
            .flex()
            .flex_col()
            .child(line)
            .children(self.below(row, now, cx))
            .into_any_element()
    }

    /// Why the last change at `path` was refused, quietly beside it.
    pub(super) fn note(&self, path: &str) -> Option<Div> {
        let look = &self.look;
        self.notes.get(path).map(|n| {
            div()
                .max_w(look.g(look.ui.settings.well.most))
                .truncate()
                .text_size(look.small())
                .text_color(hsla(look.roles.red))
                .child(n.clone())
        })
    }

    /// `line` with its help, shown on hover only.
    pub(super) fn tipped(&self, line: Stateful<Div>, help: String) -> Stateful<Div> {
        let look = self.look.clone();
        line.tooltip(move |_, cx| -> AnyView {
            let (help, look) = (help.clone(), look.clone());
            cx.new(|_| Tip(help.into(), look)).into()
        })
    }

    /// A value's well as this place wears it: on a page its own sizes, and reached by the keyboard.
    pub(super) fn dressed(&self, well: Stateful<Div>) -> Stateful<Div> {
        let (look, ui) = (&self.look, &self.look.ui.settings.well);
        match self.dress() {
            Dress::Page => reach(well, look)
                .px(look.g(ui.pad))
                .gap(look.g(ui.gap))
                .max_w(look.g(ui.most)),
            Dress::Welcome => well,
        }
    }

    /// Whether `path` is a shipped theme's name, which stays (the store refuses otherwise).
    fn fixed(&self, path: &str, cx: &App) -> bool {
        path.starts_with("themes/") && path.ends_with("/name") && live::value(cx, path).1.is_some()
    }

    /// The control a row's kind asks for, or the field it is typed in.
    pub(super) fn control(
        &self,
        row: &Row,
        now: &Value,
        shipped: Option<&Value>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let look = &self.look;
        let r = &look.roles;
        let path = row.path.clone();
        let id = |tag: &str| SharedString::from(format!("{tag} {path}"));
        let dress = self.dress();
        let typing = match &self.mode {
            Mode::Edit { path: p, typing } | Mode::AddKey { path: p, typing } if *p == path => {
                Some(typing.field.clone())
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
            | Mode::Slide { .. }
            | Mode::Hold { .. }
            | Mode::FindKey
            | Mode::Reset => None,
        };
        match (row.kind, typing) {
            // A page's number is typed in its own field, between its minus and plus.
            (Kind::Number, _) if dress == Dress::Page => self.number(row, cx),
            (_, Some(field)) => div().w(look.g(64.)).child(field).into_any_element(),
            (Kind::Group | Kind::List, None) => div().into_any_element(),
            (Kind::Switch, None) => {
                let (me, path) = (cx.entity().downgrade(), path.clone());
                let on = now.as_bool().unwrap_or(false);
                let set = move |v, _: &mut Window, cx: &mut App| {
                    let _ = me.update(cx, |s, cx| s.apply(&path, json!(v), cx));
                };
                match dress {
                    Dress::Page => toggle(id("sw"), look, row.name.clone(), on, set, cx),
                    Dress::Welcome => switch(id("sw"), look, on, set),
                }
            }
            (Kind::Number, None) => self.scrubber(row, now, shipped, cx),
            (Kind::Colour, None) => self.colour_well(row, now, cx),
            (Kind::Choice | Kind::Font, None) => self.choice(row, now, cx),
            (Kind::Bezier, None) => {
                let b = bezier(now);
                self.dressed(well(id("bezier"), look))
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
            (Kind::Key, None) => {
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
            (Kind::Text | Kind::Icon, None) if self.fixed(&path, cx) => div()
                .text_color(hsla(r.ink))
                .child(now.as_str().unwrap_or_default().to_owned())
                .into_any_element(),
            (Kind::Text | Kind::Icon, None) => self.text_well(row, now, cx),
        }
    }

    fn colour_well(&self, row: &Row, now: &Value, cx: &mut Context<Self>) -> AnyElement {
        let look = &self.look;
        let path = row.path.clone();
        let id = |tag: &str| SharedString::from(format!("{tag} {path}"));
        let c = now.as_str().and_then(Rgb::parse).unwrap_or(Rgb([0; 3]));
        self.dressed(well(id("colour"), look))
            .role(Role::Button)
            .aria_label(SharedString::from(format!("{} {}", row.name, c.hex())))
            .child(swatch(look, c, look.g(4.)))
            .child(c.hex())
            .on_click(cx.listener(move |s, _, _, cx| s.pick_colour(&path, c, cx)))
            .into_any_element()
    }

    /// Opens the picker on the colour at `path`, which is `c` now.
    pub(super) fn pick_colour(&mut self, path: &str, c: Rgb, cx: &mut Context<Self>) {
        let at = path.to_owned();
        // The knobs follow the hex as soon as it reads as a colour.
        let typing = self.field(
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
        self.go(
            Event::Open(Mode::Colour {
                path: path.to_owned(),
                hsv: rgb_hsv(c.0),
                typing,
            }),
            cx,
        )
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
        let (text, ink) = match (text.is_empty(), self.dress()) {
            (true, Dress::Page) => (row.meta.empty.clone(), r.ink3),
            (true, Dress::Welcome) | (false, _) => (text, r.ink),
        };
        // The welcome's text wells stay plain.
        let after = Some(&row.meta.icon).filter(|i| !i.is_empty() && self.dress() == Dress::Page);
        let after = after.map(|i| icon(SharedString::from(i.clone())).color(hsla(r.ink2)));
        self.dressed(well(id("text"), look))
            .max_w(look.g(look.ui.settings.well.most))
            .role(Role::Button)
            .aria_label(SharedString::from(row.name.clone()))
            .aria_value(text.clone())
            .when(kind == Kind::Icon, |d| {
                d.child(
                    icon(SharedString::from(
                        path.rsplit('/').next().unwrap_or_default().to_owned(),
                    ))
                    .color(hsla(r.ink)),
                )
            })
            .child(div().min_w_0().truncate().text_color(hsla(ink)).child(text))
            .children(after)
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
        changed: bool,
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
                tool(id("shuffle"), look, "shuffle", "Shuffle", move |_, cx| {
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
                tool(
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
            // The first of a list has none to go above.
            if kind == Kind::List && !path.ends_with("/0") {
                tools.push(
                    on_hover(tool(
                        id("up"),
                        look,
                        "chevron-up",
                        "Move up",
                        on(move_up, path.clone()),
                    ))
                    .into_any_element(),
                );
            }
            if kind == Kind::List {
                tools.push(
                    on_hover(tool(
                        id("copy"),
                        look,
                        "copy",
                        "Duplicate",
                        on(duplicate, path.clone()),
                    ))
                    .into_any_element(),
                );
            }
            if kind == Kind::List || map {
                tools.push(
                    on_hover(tool(
                        id("remove"),
                        look,
                        "x",
                        "Remove",
                        on(remove, path.clone()),
                    ))
                    .into_any_element(),
                );
            }
        }
        if changed {
            tools.push(
                tool(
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

    /// The open colour's picker with its hex field, while one is open.
    pub(super) fn colour_picker(&self, cx: &mut Context<Self>) -> Option<Div> {
        let look = &self.look;
        let Mode::Colour { path, hsv, typing } = &self.mode else {
            return None;
        };
        let (path, me) = (path.clone(), cx.entity().downgrade());
        Some(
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
    }

    /// What opens in place under a row: the colour picker, the Bézier's handles.
    fn below(&self, row: &Row, now: &Value, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (look, ui) = (&self.look, self.row_ui());
        // Under the control, past the name.
        let indent = ui.pad + ui.name + ui.gap;
        match &self.mode {
            Mode::Colour { path: p, .. } if *p == row.path => Some(
                div()
                    .pl(look.g(indent))
                    .pb(look.g(2.))
                    .flex()
                    .children(self.colour_picker(cx))
                    .into_any_element(),
            ),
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
                        .pl(look.g(indent))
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
            | Mode::Slide { .. }
            | Mode::Hold { .. }
            | Mode::FindKey
            | Mode::Reset => (row.path == "ui/wallpaper/file").then(|| {
                let shelf = crate::wallpaper::shelf(look);
                match self.dress() {
                    Dress::Page => shelf.pl(look.g(indent)),
                    Dress::Welcome => shelf.pb(look.g(2.)).pr(look.g(4.)).justify_end(),
                }
                .into_any_element()
            }),
        }
    }
}

/// How far each level of rows inside rows steps in, grid.
const STEP: f32 = 4.;

/// A glyph after a control, reached by the keyboard as the control is.
pub(super) fn tool(
    id: SharedString,
    look: &Look,
    name: &'static str,
    label: impl Into<SharedString>,
    press: impl Fn(&mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    reach(glyph(id, look, name, label, press), look)
}

/// A tool that shows while the pointer is on its row, or the keyboard on it.
pub(super) fn on_hover(tool: Stateful<Div>) -> Stateful<Div> {
    tool.opacity(0.)
        .group_hover("row", |d| d.opacity(1.))
        .focus(|d| d.opacity(1.))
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
