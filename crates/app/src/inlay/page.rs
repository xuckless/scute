//! A text file or a diff, line by line in the grid's own type; a diff's lines wear the colours of what they did.

use crate::look::{Look, hsla};
use parallax::gpui::{
    AnyElement, FontStyle, FontWeight, InteractiveElement, IntoElement, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, div, px,
};
use seesaw_config::Roles;
use seesaw_config::see::Kind;

/// A diff line's first characters and the colour it wears. The first that matches wins; plain lines are `ink`.
const MARKS: &[(&str, fn(&Roles) -> seesaw_config::Rgb)] = &[
    ("+++", |r| r.ink2),
    ("---", |r| r.ink2),
    ("@@", |r| r.cyan),
    ("+", |r| r.green),
    ("-", |r| r.red),
    ("diff ", |r| r.ink3),
    ("index ", |r| r.ink3),
];

pub fn draw(lines: &[String], kind: Kind, look: &Look) -> AnyElement {
    let r = &look.roles;
    let rows = lines.iter().map(|l| {
        let colour = MARKS
            .iter()
            .find(|(m, _)| kind == Kind::Diff && l.starts_with(m))
            .map_or(r.ink, |(_, c)| c(r));
        div()
            .h(px(look.ui.kind.size * look.ui.kind.row))
            .whitespace_nowrap()
            .text_color(hsla(colour))
            .child(SharedString::from(if l.is_empty() {
                " ".to_owned()
            } else {
                l.replace('\t', "    ")
            }))
    });
    div()
        .id("inlay-page")
        .size_full()
        .overflow_y_scroll()
        .px(px(look.ui.kind.size * 0.6))
        .font(look.mono(FontWeight::NORMAL, FontStyle::Normal))
        .text_size(px(look.ui.kind.size))
        .children(rows)
        .into_any_element()
}
