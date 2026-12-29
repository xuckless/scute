//! Your choices: what Scute may ask about and what closing does, in plain words, off until turned on, but for reading the
//! clipboard, which programs may not do until it is allowed.
//! The welcome's last step draws them; they stay in the settings for good. What each choice sets is data (`settings.json`
//! `choices`).

use crate::controls::switch;
use crate::live;
use crate::look::{Look, hsla};
use parallax::gpui::{AnyElement, App, CornerShape, FontWeight, SharedString, div};
use parallax::icons::icon;
use parallax::prelude::*;
use scute_config::walk::{Choice, Choices};
use std::collections::HashSet;

/// The settings section drawn here.
pub const CHOICES: &str = "choices";

fn on(c: &Choice, cx: &App) -> bool {
    c.set
        .iter()
        .all(|(path, [_, on])| live::value(cx, path).0 == Some(on))
}

fn turn(c: &Choice, to: bool, cx: &mut App) {
    for (path, values) in &c.set {
        if let Err(e) = live::set(cx, path, values[usize::from(to)].clone()) {
            log::warn!("{path}: {e}");
        }
    }
}

/// The groups, each a row that folds and a switch for all of it, over its choices. `shut` names the folded ones.
pub fn rows(
    groups: &[Choices],
    shut: &HashSet<String>,
    look: &Look,
    fold: impl Fn(String, &mut App) + Clone + 'static,
    cx: &App,
) -> Vec<AnyElement> {
    let r = &look.roles;
    let row = |id: String| {
        div()
            .id(SharedString::from(id))
            .px(look.g(3.))
            .py(look.g(1.5))
            .flex()
            .items_center()
            .gap(look.g(2.))
            .rounded(look.g(2.))
            .corner_shape(CornerShape::Continuous)
            .cursor_pointer()
            .hover(|d| d.bg(look.wash(0.04)))
    };
    let mut out = Vec::new();
    for group in groups {
        let folded = shut.contains(&group.name);
        let all = group.choices.iter().all(|c| on(c, cx));
        let (name, fold, every) = (group.name.clone(), fold.clone(), group.choices.clone());
        out.push(
            row(format!("choices {}", group.name))
                .on_click(move |_, _, cx| fold(name.clone(), cx))
                .child(switch(
                    SharedString::from(format!("all {}", group.name)),
                    look,
                    all,
                    move |to, _, cx| every.iter().for_each(|c| turn(c, to, cx)),
                ))
                .child(
                    div()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(hsla(r.ink))
                        .child(group.name.clone()),
                )
                .child(
                    icon(if folded {
                        "chevron-right"
                    } else {
                        "chevron-down"
                    })
                    .color(hsla(r.ink3)),
                )
                .into_any_element(),
        );
        for c in group.choices.iter().filter(|_| !folded) {
            let is = on(c, cx);
            let (whole, knob) = (c.clone(), c.clone());
            out.push(
                row(format!("choice {}", c.name))
                    .pl(look.g(7.))
                    .items_start()
                    .on_click(move |_, _, cx| turn(&whole, !is, cx))
                    .child(switch(
                        SharedString::from(format!("is {}", c.name)),
                        look,
                        is,
                        move |to, _, cx| turn(&knob, to, cx),
                    ))
                    .child(
                        div()
                            .max_w(look.g(130.))
                            .flex()
                            .flex_col()
                            .text_color(hsla(r.ink))
                            .child(c.name.clone())
                            .child(
                                div()
                                    .text_size(look.text())
                                    .text_color(hsla(r.ink2))
                                    .child(c.about.clone()),
                            ),
                    )
                    .into_any_element(),
            );
        }
    }
    out
}
