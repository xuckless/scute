//! The rail: the search, the pages in their groups, and what acts on all the settings, down the left or along the top.

use super::Settings;
use super::changes::{WHOLE, Whole};
use super::mode::{Event, Mode};
use super::row::tool;
use super::view::Go;
use crate::controls::reach;
use crate::look::{Lie, Look, Room, hsla};
use parallax::gpui::prelude::FluentBuilder as _;
use parallax::gpui::{
    AnyElement, Context, CornerShape, Div, ElementId, FontWeight, InteractiveElement, IntoElement,
    ParentElement, Role, SharedString, Stateful, StatefulInteractiveElement, Styled, div,
};
use parallax::icons::icon;
use parallax::prelude::ActiveTheme as _;
use parallax_style::transition::{Props, TransitionExt as _};
use scute_config::Rgb;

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

/// A row of the rail: its icon and name in `ink`; the page shown is raised.
fn rail_row(
    look: &Look,
    rail: Rail,
    id: impl Into<ElementId>,
    glyph_name: &str,
    label: String,
    (on, ink): (bool, Rgb),
) -> Stateful<Div> {
    let ui = &look.ui.settings;
    // Icons alone still say their name to a screen reader.
    let name = match rail {
        Rail::Named => Some(label.clone()),
        Rail::Icons | Rail::Top => None,
    };
    reach(div().id(id), look)
        .aria_label(SharedString::from(label))
        .flex_none()
        .h(look.g(ui.rail.row))
        .px(look.g(ui.rail.inset))
        .flex()
        .items_center()
        .gap(look.g(ui.rail.inset))
        .rounded(look.g(ui.rail.radius))
        .corner_shape(CornerShape::Continuous)
        .cursor_pointer()
        .font_family(SharedString::from(look.ui.kind.round.clone()))
        .when(on, |d| d.bg(look.raised()).font_weight(FontWeight::MEDIUM))
        .when(!on, |d| d.hover(|d| d.bg(look.wash(ui.row.hover))))
        .text_color(hsla(ink))
        .child(icon(SharedString::from(glyph_name.to_owned())).color(hsla(ink)))
        .children(name.map(|name| div().flex_1().min_w_0().truncate().child(name)))
}

impl Settings {
    /// The rail beside (or above) a page; `shown` is the page of the rail it shows, or shows a page of.
    pub(super) fn rail_column(
        &self,
        shape: Rail,
        shown: Option<&str>,
        cx: &mut Context<Self>,
    ) -> Div {
        let look = self.look.clone();
        let (r, ui) = (&look.roles, &look.ui.settings.rail);
        let hover = cx.theme().motion.hover.clone();
        let mut pages: Vec<AnyElement> = Vec::new();
        for (i, group) in self.meta.rail.iter().enumerate() {
            let [above, below] = ui.head;
            match shape {
                Rail::Named => pages.push(
                    div()
                        .flex_none()
                        .px(look.g(ui.inset))
                        .pt(look.g(above))
                        .pb(look.g(below))
                        .text_size(look.small())
                        .text_color(hsla(r.ink3))
                        .child(group.name.clone())
                        .into_any_element(),
                ),
                // Icons alone: the groups stand apart, without their names.
                Rail::Icons | Rail::Top if i > 0 => {
                    pages.push(div().flex_none().size(look.g(below)).into_any_element())
                }
                Rail::Icons | Rail::Top => {}
            }
            pages.extend(group.pages.iter().map(|p| {
                let (on, id) = (shown == Some(p.id.as_str()), p.id.clone());
                let ink = if on { r.ink } else { r.ink2 };
                rail_row(
                    &look,
                    shape,
                    SharedString::from(format!("page {}", p.id)),
                    &p.icon,
                    p.name.clone(),
                    (on, ink),
                )
                .role(Role::Tab)
                .aria_selected(on)
                .on_click(cx.listener(move |me, _, _, cx| me.turn(Go::Show(id.clone()), cx)))
                .transition(Props::COLORS, hover.clone())
                .into_any_element()
            }));
        }
        let whole: Vec<AnyElement> = WHOLE
            .iter()
            .map(|row| self.whole_row(shape, row, cx))
            .collect();
        let pages = div()
            .id("settings-rail")
            .flex_1()
            .min_h_0()
            .min_w_0()
            .flex()
            .gap(look.g(ui.gap))
            .map(|d| match shape {
                Rail::Named | Rail::Icons => d.flex_col().overflow_y_scroll(),
                Rail::Top => d.flex_row().overflow_x_scroll(),
            })
            .children(pages);
        let [top, right, bottom, left] = ui.pad;
        div()
            .flex_none()
            .pt(look.g(top))
            .pr(look.g(right))
            .pb(look.g(bottom))
            .pl(look.g(left))
            .flex()
            .gap(look.g(ui.gap))
            .map(|d| match shape {
                Rail::Named => d
                    .w(look.g(ui.width))
                    .h_full()
                    .flex_col()
                    .child(self.finder(cx)),
                Rail::Icons => d.h_full().flex_col(),
                Rail::Top => d.w_full().flex_row(),
            })
            .child(pages)
            .children(whole)
    }

    /// One of the rail's own rows: what it acts on is all the settings. Import opens its field in the row's place.
    fn whole_row(
        &self,
        shape: Rail,
        (glyph_name, words, what): &(&'static str, super::changes::Say, Whole),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (look, what) = (&self.look, *what);
        let label = words(&self.meta.words).clone();
        let ink = match what {
            Whole::Reset => look.roles.red,
            Whole::Import | Whole::Export => look.roles.ink2,
        };
        let row = rail_row(look, shape, *glyph_name, glyph_name, label, (false, ink))
            .role(Role::Button)
            .on_click(cx.listener(move |s, _, window, cx| s.whole(what, window, cx)))
            .into_any_element();
        match (what, shape) {
            // With no words in the rail there is no room: the field and the note go over the page.
            (Whole::Import, Rail::Icons | Rail::Top) | (Whole::Export, _) => row,
            (Whole::Import, Rail::Named) => match self.importing() {
                Some(field) => field.into_any_element(),
                None => div()
                    .flex()
                    .flex_col()
                    .child(row)
                    .children(self.note("import"))
                    .into_any_element(),
            },
            (Whole::Reset, _) => div()
                .relative()
                .child(row)
                .children(self.question(shape, cx))
                .into_any_element(),
        }
    }

    /// The search, and finding what a key does beside it.
    pub(super) fn finder(&self, cx: &mut Context<Self>) -> Div {
        let look = &self.look;
        let ui = &look.ui.settings.rail;
        let me = cx.entity().downgrade();
        let words = &self.meta.words;
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap(look.g(ui.gap))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h(look.g(ui.row))
                    .px(look.g(ui.inset))
                    .flex()
                    .items_center()
                    .gap(look.g(look.ui.settings.well.gap))
                    .rounded(look.g(ui.radius))
                    .corner_shape(CornerShape::Continuous)
                    .bg(hsla(look.roles.well))
                    .child(icon("search").color(hsla(look.roles.ink3)))
                    .child(div().flex_1().min_w_0().child(self.search.clone())),
            )
            .child(tool(
                "find-key".into(),
                look,
                "keyboard",
                words.find_key.clone(),
                move |window, cx| {
                    let _ = me.update(cx, |s, cx| {
                        window.focus(&s.focus, cx);
                        s.go(Event::Open(Mode::FindKey), cx)
                    });
                },
            ))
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
