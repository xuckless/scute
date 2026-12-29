//! The rail: every section and what acts on all of them, down the left or along the top.

use super::Settings;
use super::changes::WHOLE;
use super::view::Go;
use crate::look::{Lie, Look, Room, hsla};
use parallax::gpui::prelude::FluentBuilder as _;
use parallax::gpui::{
    AnyElement, Context, CornerShape, Div, FontWeight, InteractiveElement, IntoElement,
    ParentElement, Role, SharedString, Stateful, StatefulInteractiveElement, Styled, div,
};
use parallax::icons::icon;
use parallax::prelude::ActiveTheme as _;
use parallax_style::transition::{Props, TransitionExt as _};
use scute_config::walk::Row;
use serde_json::Value;

/// How the rail is drawn: down the left with names; down the left as icons alone in a tight window; along the top as
/// icons in a portrait one, so a tall narrow window keeps its width for the rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Rail {
    Named,
    Icons,
    Top,
}

/// The rail for every room and lie, each written out: a new room or lie is a row here.
pub(super) fn rail(shape: (Room, Lie)) -> Rail {
    match shape {
        (Room::Regular, Lie::Landscape) | (Room::Wide, Lie::Landscape) => Rail::Named,
        (Room::Tight, Lie::Landscape) => Rail::Icons,
        (Room::Tight, Lie::Portrait)
        | (Room::Regular, Lie::Portrait)
        | (Room::Wide, Lie::Portrait) => Rail::Top,
    }
}

/// A row of the rail, as a side tab: icon and name; the one shown wears the milky pill.
pub(super) fn rail_row(
    look: &Look,
    rail: Rail,
    id: impl Into<parallax::gpui::ElementId>,
    glyph_name: &str,
    label: String,
    on: bool,
) -> parallax::gpui::Stateful<parallax::gpui::Div> {
    let r = &look.roles;
    // Icons alone still say their name to a screen reader.
    let name = match rail {
        Rail::Named => Some(label.clone()),
        Rail::Icons | Rail::Top => None,
    };
    div()
        .id(id)
        .aria_label(SharedString::from(label))
        .flex_none()
        .h(look.g(9.))
        .pl(look.g(2.))
        .pr(look.g(1.5))
        .flex()
        .items_center()
        .gap(look.g(2.))
        .rounded(look.g(2.5))
        .corner_shape(CornerShape::Continuous)
        .cursor_pointer()
        .font_family(SharedString::from(look.ui.kind.round.clone()))
        .map(|d| {
            if on {
                d.backdrop(look.milk(0.72).fallback(hsla(r.raised_hover)))
            } else {
                d.hover(|d| d.bg(look.wash(0.12)))
                    .active(|d| d.bg(look.wash(0.16)))
            }
        })
        .role(Role::Tab)
        .aria_selected(on)
        .child(
            icon(SharedString::from(glyph_name.to_owned())).color(hsla(if on {
                r.ink
            } else {
                r.ink2
            })),
        )
        .children(name.map(|name| {
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(hsla(r.ink).opacity(if on { 1. } else { 0.78 }))
                .font_weight(if on {
                    FontWeight::MEDIUM
                } else {
                    FontWeight::NORMAL
                })
                .child(name)
        }))
}

impl Settings {
    /// The rail beside (or above) a section's rows.
    pub(super) fn rail_column(
        &self,
        shape: Rail,
        shown: Option<&str>,
        all: &[(Row, Value, Option<Value>)],
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let look = self.look.clone();
        let hover = cx.theme().motion.hover.clone();
        // The rail: every section with rows, in the tab rail's vocabulary; then what acts on everything.
        let sections: Vec<AnyElement> = self
            .meta
            .sections
            .iter()
            .filter(|s| {
                [crate::card::RECOMMEND, crate::choices::CHOICES].contains(&s.path.as_str())
                    || all.iter().any(|(row, ..)| {
                        self.meta.section(&row.path).0 == s.path && row.path != s.path
                    })
            })
            .map(|s| {
                let on = shown == Some(s.path.as_str());
                let path = s.path.clone();
                rail_row(
                    &look,
                    shape,
                    SharedString::from(format!("section {}", s.path)),
                    &s.icon,
                    s.name.clone(),
                    on,
                )
                .on_click(cx.listener(move |me, _, _, cx| me.turn(Go::Show(path.clone()), cx)))
                .transition(Props::COLORS, hover.clone())
                .into_any_element()
            })
            .collect();
        let whole: Vec<AnyElement> = WHOLE
            .iter()
            .map(|(glyph_name, label, what)| {
                let what = *what;
                rail_row(
                    &look,
                    shape,
                    *glyph_name,
                    glyph_name,
                    (*label).to_owned(),
                    false,
                )
                .on_click(cx.listener(move |s, _, _, cx| s.whole(what, cx)))
                .into_any_element()
            })
            .collect();
        div()
            .id("settings-rail")
            .flex_none()
            .p(look.g(2.))
            .flex()
            .gap(look.g(1.))
            .map(|d| match shape {
                Rail::Named => d.w(look.g(56.)).h_full().flex_col().overflow_y_scroll(),
                Rail::Icons => d.h_full().flex_col().overflow_y_scroll(),
                Rail::Top => d.w_full().flex_row().overflow_x_scroll(),
            })
            .children(sections)
            .child(div().flex_1().min_h(look.g(4.)).min_w(look.g(4.)))
            .children(whole)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rail_follows_room_and_lie() {
        let table = [
            ((Room::Tight, Lie::Landscape), Rail::Icons),
            ((Room::Regular, Lie::Landscape), Rail::Named),
            ((Room::Wide, Lie::Landscape), Rail::Named),
            ((Room::Tight, Lie::Portrait), Rail::Top),
            ((Room::Regular, Lie::Portrait), Rail::Top),
            ((Room::Wide, Lie::Portrait), Rail::Top),
        ];
        for (shape, want) in table {
            assert_eq!(rail(shape), want, "{shape:?}");
        }
    }
}
