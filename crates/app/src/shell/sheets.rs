//! The active tab's panes on screen: a run of splits with its gaps, a pane on its sheet under its header.

use super::frame::{In, Shows};
use super::motion::{Held, Move, Moving, ease};
use super::view::spot;
use super::{Axis, Drag, Scute, Split, Spot};
use crate::look::hsla;
use crate::pane::{Keys, TermPane};
use crate::programs::{glyph, sign};
use parallax::gpui::{
    AnyElement, App, ClickEvent, Context, CornerShape, ElementId, Entity, EntityId, Hsla,
    InteractiveElement, IntoElement, MouseButton, MouseDownEvent, ParentElement, Pixels, Role,
    SharedString, Size, StatefulInteractiveElement, StyleRefinement, Styled, Window, div, px,
};
use parallax::icons::icon;
use parallax::prelude::*;
use parallax_style::transition::{Props, TransitionExt as _};
use scute_config::{PaneButton, Rgb, When, contrast, legible};
use std::cell::Cell;
use std::rc::Rc;

/// The header buttons (`pane.buttons`) that mean something in a tab of `panes` panes. A zoomed pane's tab still has
/// the others, so its buttons stay.
fn fitting(buttons: &[PaneButton], panes: usize) -> impl Iterator<Item = &PaneButton> {
    buttons.iter().filter(move |b| match b.when {
        When::Always => true,
        When::Split => panes > 1,
    })
}

/// Whose sheets are being drawn: the tab on show's, a tab's on its way off, or a closed pane's.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Stands {
    On,
    Off,
    Closed,
}

impl Scute {
    /// A split as sheets: a pane on its own sheet (its header, then the terminal), a run as its splits in a row or a
    /// column with the frame showing between them.
    pub(super) fn sheets(
        &self,
        split: &Split,
        path: Vec<usize>,
        focused: EntityId,
        stands: Stands,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match split {
            Split::Run(axis, kids) => {
                let total: f32 = kids.iter().map(|(w, _)| *w).sum::<f32>().max(f32::EPSILON);
                let sheets = (kids.iter().enumerate())
                    .map(|(i, (weight, kid))| {
                        let at = path.iter().copied().chain([i]).collect();
                        (weight / total, self.sheets(kid, at, focused, stands, cx))
                    })
                    .collect();
                let gap = |i| Drag::Gap(path.clone(), i);
                self.run(*axis, sheets, Spot::Run(path.clone()), gap, cx)
            }
            Split::Pane(pane) => {
                let sheet = self.pane_sheet(pane, focused, stands, cx);
                let id = pane.entity_id();
                let Some((axis, share)) = pane.read(cx).aside.as_ref().map(|a| (a.axis, a.share))
                else {
                    return sheet;
                };
                let aside = self.aside_sheet(pane, focused, stands, cx);
                let both = vec![(share, sheet), (1. - share, aside)];
                self.run(axis, both, Spot::Aside(id), |_| Drag::Aside(id), cx)
            }
        }
    }

    /// Sheets in a row or a column, each with its share, and between them the gaps where the frame shows: dragged to
    /// share the run out again.
    fn run(
        &self,
        axis: Axis,
        sheets: Vec<(f32, AnyElement)>,
        at: Spot,
        gap: impl Fn(usize) -> Drag,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let down = axis == Axis::Down;
        let last = sheets.len().saturating_sub(1);
        let mut row: Vec<AnyElement> = Vec::new();
        for (i, (share, sheet)) in sheets.into_iter().enumerate() {
            row.push(
                div()
                    .flex()
                    .flex_shrink(1.)
                    .flex_basis(parallax::gpui::relative(share))
                    .min_w_0()
                    .min_h_0()
                    .child(sheet)
                    .into_any_element(),
            );
            if i < last {
                let gap = gap(i);
                row.push(
                    div()
                        .id(SharedString::from(format!("gap-{at:?}-{i}")))
                        .flex_none()
                        .map(|d| {
                            if down {
                                d.h(px(self.look.ui.pane.gap)).w_full().cursor_row_resize()
                            } else {
                                d.w(px(self.look.ui.pane.gap)).h_full().cursor_col_resize()
                            }
                        })
                        .role(Role::Splitter)
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |s, _, window, cx| {
                                s.start_drag(gap.clone(), window, cx)
                            }),
                        )
                        .into_any_element(),
                );
            }
        }
        div()
            .relative()
            .flex()
            .when(down, |d| d.flex_col())
            .flex_1()
            .min_w_0()
            .min_h_0()
            .child(spot(&self.spots, at))
            .children(row)
            .into_any_element()
    }

    /// What a pane's `scee` shows, on a sheet of its own beside it: its name with a button to shut it, then the thing.
    /// It rests and brightens as a pane does.
    fn aside_sheet(
        &self,
        pane: &Entity<TermPane>,
        focused: EntityId,
        stands: Stands,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (r, pn) = (&self.look.roles, &self.look.ui.pane);
        let g = |n: f32| self.look.g(n);
        let id = pane.entity_id().as_u64();
        let Some((name, view)) =
            (pane.read(cx).aside.as_ref()).map(|a| (a.shown.name(), a.view.clone()))
        else {
            return div().into_any_element();
        };
        let on = pane.entity_id() == focused && pane.read(cx).keys() == Keys::Panel;
        let me = pane.downgrade();
        let shut = move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
            let _ = me.update(cx, |p, cx| p.shut_aside(cx));
        };
        let shut = self.header_button(format!("aside-shut-{id}"), "x", "Close", r.ground, shut, cx);
        let spare = Rc::default();
        let body = Held {
            spare: Rc::clone(&spare),
            child: view.clone().into_any_element(),
        };
        let sheet = div()
            .id(("aside", id))
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .rounded(px(pn.radius))
            .corner_shape(CornerShape::Continuous)
            .shadow(self.look.shadows().sm)
            .bg(hsla(r.ground))
            .overflow_hidden()
            .child(spot(&self.spots, Spot::Panel(pane.entity_id())))
            .child(self.covers(view.entity_id(), Shows::Nothing))
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .h(g(pn.header_height))
                    .pl(g(pn.header_pad[0]))
                    .pr(g(pn.header_pad[1]))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(hsla(if on { r.ink } else { r.ink2 }))
                            .child(SharedString::from(name)),
                    )
                    .child(shut),
            )
            .child(self.rested(("aside-rest", id), on, body))
            .child(self.pressed(pane, Keys::Panel, cx));
        let spot = Spot::Panel(pane.entity_id());
        self.moved(spot, pane, stands, spare, sheet.into_any_element())
    }

    /// What a sheet holds under its header, dimmed a little while the keys are elsewhere, as a tiler does (`ui.json`
    /// `pane.restDim`). Only this fades: the sheet is as solid, or as milky, as the one that has the keys.
    fn rested(&self, id: impl Into<ElementId>, on: bool, held: impl IntoElement) -> AnyElement {
        let pn = &self.look.ui.pane;
        div()
            .id(id)
            .relative()
            .flex_1()
            .min_h_0()
            .flex()
            .child(held)
            .opacity(if on || !pn.rest_dim { 1. } else { pn.dim })
            .transition(
                Props::OPACITY,
                ease(self.look.moves.dim, self.look.moves.ease),
            )
            .into_any_element()
    }

    /// `sheet` as it moves: popping and gliding in the tab on show, going away once closed, carried by its tab's
    /// page otherwise.
    fn moved(
        &self,
        at: Spot,
        pane: &Entity<TermPane>,
        stands: Stands,
        spare: Rc<Cell<Size<Pixels>>>,
        sheet: AnyElement,
    ) -> AnyElement {
        let what = match stands {
            Stands::On => Moving::Pane(at, pane.clone()),
            Stands::Closed => Moving::Ghost(at),
            Stands::Off => return sheet,
        };
        Move::new(&self.stage, what, spare, sheet).into_any_element()
    }

    /// Gives the keys to this half of `pane` whatever in it is pressed, with any button, before that hears it and does
    /// what it is for (which may give them on: the find field, a page). It lies over the sheet and lets everything
    /// through: under what `occlude`s, as a shown thing does, the sheet itself would hear nothing.
    fn pressed(
        &self,
        pane: &Entity<TermPane>,
        keys: Keys,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let pane = pane.clone();
        div()
            .absolute()
            .inset_0()
            .capture_any_mouse_down(cx.listener(move |s, _: &MouseDownEvent, window, cx| {
                s.give(pane.clone(), keys, window, cx)
            }))
    }

    /// `c` as it reads on `on`, whatever colour a program gave that: the walk every theme's own inks take
    /// (`derive`), toward the darker or the lighter end of the theme.
    fn reads(&self, c: Rgb, on: Rgb, want: f64) -> Hsla {
        let r = &self.look.roles;
        let end = match contrast(r.ink, on) >= contrast(r.ground, on) {
            true => r.ink,
            false => r.ground,
        };
        hsla(legible(c, on, end, want, self.look.ui.derive.walk))
    }

    /// A small button in a sheet's header, which is `on` this colour.
    fn header_button(
        &self,
        id: String,
        glyph: &str,
        label: &str,
        on: Rgb,
        press: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
        cx: &App,
    ) -> AnyElement {
        let (r, pn, d) = (&self.look.roles, &self.look.ui.pane, &self.look.ui.derive);
        let wash = Hsla {
            a: self.look.wash(pn.button_hover).a,
            ..self.reads(r.ink, on, d.ink)
        };
        div()
            .id(SharedString::from(id))
            .size(self.look.g(pn.button))
            .flex()
            .items_center()
            .justify_center()
            .rounded(self.look.g(pn.button_radius))
            .corner_shape(CornerShape::Continuous)
            .cursor_pointer()
            .hover(move |d| d.bg(wash))
            .role(Role::Button)
            .aria_label(SharedString::from(label.to_owned()))
            .on_click(press)
            .child(icon(SharedString::from(glyph.to_owned())).color(self.reads(r.ink3, on, d.ink3)))
            .transition(Props::COLORS, cx.theme().motion.hover.clone())
            .into_any_element()
    }

    /// A pane on its own sheet: its header, then the terminal; out of focus it dims, and it glides to a new place.
    fn pane_sheet(
        &self,
        pane: &Entity<TermPane>,
        focused: EntityId,
        stands: Stands,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let r = &self.look.roles;
        let pn = &self.look.ui.pane;
        let on = pane.entity_id() == focused && pane.read(cx).keys() == Keys::Terminal;
        let id = pane.entity_id().as_u64();
        let see_through = pn.opacity < 1.;
        let shows = match see_through {
            true => Shows::Blur,
            false => Shows::Nothing,
        };
        pane.update(cx, |p, cx| p.catch_up(cx));
        let header = self.pane_header(pane, on, cx);
        let spare = Rc::default();
        let terminal = Held {
            spare: Rc::clone(&spare),
            child: match pane.read(cx).keeps_still() {
                // Drawn again only when it changed, not with every step of the field around it.
                true => (pane.clone())
                    .cached(StyleRefinement::default().size_full())
                    .into_any_element(),
                false => pane.clone().into_any_element(),
            },
        };
        let sheet = div()
            .id(("sheet", id))
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .rounded(px(pn.radius))
            .corner_shape(CornerShape::Continuous)
            .shadow(self.look.shadows().sm)
            // Solid, or (`pane.opacity` under 1) milky frost over the field, the terminal painting its own
            // ground see-through on top (grid.rs), so nothing is painted twice.
            .map(|d| {
                if see_through {
                    d.backdrop(self.look.milk(pn.frost))
                } else {
                    d.bg(hsla(r.ground))
                }
            })
            .overflow_hidden()
            .child(self.covers(pane.entity_id(), shows))
            .children(see_through.then(|| self.glass(In::Body)))
            .when(pn.header, |d| d.child(header))
            .child(self.rested(("rest", id), on, terminal))
            .child(self.pressed(pane, Keys::Terminal, cx));
        let framed = div()
            .relative()
            .size_full()
            .flex()
            .child(spot(&self.spots, Spot::Pane(pane.entity_id())))
            .child(sheet)
            .children(self.landing_zone(pane.entity_id(), cx))
            .into_any_element();
        div()
            .relative()
            .flex_1()
            // Said, not left to stretch, so it keeps its height at fractional sizes too.
            .h_full()
            .min_w_0()
            .min_h_0()
            .flex()
            .child(self.moved(Spot::Pane(pane.entity_id()), pane, stands, spare, framed))
            .into_any_element()
    }

    /// Where a dragged tab would land beside `pane`: the half it would take, in the row's light frost washed with the
    /// accent,
    /// sliding from half to half as the pointer moves and fading in and out.
    fn landing_zone(&self, pane: EntityId, cx: &App) -> Option<impl IntoElement + use<>> {
        let edge = match &self.drag {
            Some(Drag::Tab(d)) => d.beside(pane)?,
            Some(
                Drag::Landing { .. } | Drag::Window | Drag::Rail | Drag::Gap(..) | Drag::Aside(_),
            )
            | None => {
                return None;
            }
        };
        let [_, _, w, h] = *self.spots.borrow().get(&Spot::Pane(pane))?;
        let (tb, pn) = (&self.look.ui.tabs, &self.look.ui.pane);
        let inset = f32::from(self.look.g(tb.drop_inset));
        let [top, right, bottom, left] = edge.half(w, h, inset);
        let tint = hsla(self.look.roles.accent).opacity(tb.drop_tint);
        Some(
            div()
                .id(("landing", pane.as_u64()))
                .absolute()
                .top(px(top))
                .right(px(right))
                .bottom(px(bottom))
                .left(px(left))
                .rounded(px((pn.radius - inset).max(0.)))
                .corner_shape(CornerShape::Continuous)
                .backdrop(self.look.milk(tb.milk).fallback(tint))
                .bg(tint)
                .transition(
                    Props::INSET | Props::OPACITY,
                    cx.theme().motion.fast_spatial.clone(),
                )
                .starting_style(|s| s.opacity(0.)),
        )
    }

    /// A pane's header: the program's mark, the pane's name and its buttons (`pane.buttons`), on the program's top-row
    /// colour, fading from one to the next.
    fn pane_header(&self, pane: &Entity<TermPane>, on: bool, cx: &mut Context<Self>) -> AnyElement {
        let r = &self.look.roles;
        let ui = &self.look.ui;
        let pn = &ui.pane;
        let g = |n: f32| self.look.g(n);
        let id = pane.entity_id().as_u64();
        let (ground, solid) = pane.read(cx).header_ground();
        // The buttons of the tab it is in; one just closed was in a split.
        let panes = (self.tabs.iter())
            .map(|t| t.root.panes())
            .find(|panes| panes.contains(pane))
            .map_or(2, |panes| panes.len());
        // In a narrow pane they are all in its menu, under one button.
        let narrow = (self.spots.borrow().get(&Spot::Pane(pane.entity_id())))
            .is_some_and(|at| px(at[2]) < g(pn.fold));
        let shown = if narrow { 0 } else { usize::MAX };
        let utilities = fitting(&pn.buttons, panes).take(shown).map(|b| {
            let (me, action) = (pane.clone(), b.act.clone());
            let press = cx.listener(move |s, _, window, cx| {
                cx.stop_propagation();
                s.focus_pane(me.clone(), window, cx);
                s.act(&action, window, cx);
            });
            self.header_button(
                format!("pane-button-{id}-{}", b.act),
                &b.icon,
                &b.label,
                ground,
                press,
                cx,
            )
        });
        let me = pane.clone();
        let more = cx.listener(move |s, ev: &ClickEvent, window, cx| {
            cx.stop_propagation();
            s.focus_pane(me.clone(), window, cx);
            me.update(cx, |p, cx| p.open_menu(ev.position(), None, cx));
        });
        let more = narrow.then(|| {
            let id = format!("pane-more-{id}");
            self.header_button(id, "more", "Pane menu", ground, more, cx)
        });
        // The pane's menu, also where a program takes the right click for itself in the grid.
        let me = pane.clone();
        let menu = cx.listener(move |s, ev: &MouseDownEvent, window, cx| {
            s.focus_pane(me.clone(), window, cx);
            me.update(cx, |p, cx| p.open_menu(ev.position, None, cx));
        });
        let p = pane.read(cx);
        let (name, _) = p.names();
        let program = glyph(&ui.programs, &p.program());
        let (ink, want) = if on {
            (r.ink, ui.derive.ink)
        } else {
            (r.ink2, ui.derive.ink2)
        };
        div()
            .id(("pane-header", id))
            .flex_none()
            .flex()
            .items_center()
            .gap(g(pn.header_gap))
            .h(g(pn.header_height))
            .pl(g(pn.header_pad[0]))
            .pr(g(pn.header_pad[1]))
            // The sheet's top corners are the header's: a clip is square, so it rounds its own ground.
            .rounded_t(px(pn.radius))
            .corner_shape(CornerShape::Continuous)
            .on_mouse_down(MouseButton::Right, menu)
            .bg(hsla(ground).opacity(solid))
            .text_color(self.reads(ink, ground, want))
            .child(sign(
                &self.look,
                &program,
                self.reads(r.ink3, ground, ui.derive.ink3),
            ))
            .child(div().flex_1().min_w_0().truncate().child(name))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(pn.button_gap))
                    .children(utilities)
                    .children(more),
            )
            .transition(Props::COLORS, cx.theme().motion.fast_spatial.clone())
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A lone pane is closed by its tab and is in a tab of its own already; in a split both buttons are there.
    #[test]
    fn header_buttons_know_their_tab() {
        let ui = scute_config::Design::defaults().unwrap().ui;
        for (panes, want) in [
            (1, vec!["splitRight", "splitDown"]),
            (2, vec!["splitRight", "splitDown", "paneToTab", "closePane"]),
            (3, vec!["splitRight", "splitDown", "paneToTab", "closePane"]),
        ] {
            let got: Vec<&str> = fitting(&ui.pane.buttons, panes)
                .map(|b| b.act.as_str())
                .collect();
            assert_eq!(got, want, "{panes} panes");
        }
    }

    /// Splitting an even run again keeps it even; a run a person has sized gives up only the split pane's share.
    #[test]
    fn a_split_takes_its_share() {
        for (shares, i, want) in [
            (vec![1., 1.], 0, 1.),
            (vec![1., 1., 1.], 2, 1.),
            (vec![0.5, 0.5], 1, 0.5),
            (vec![3., 1.], 0, 1.5),
            (vec![3., 1.], 1, 0.5),
        ] {
            assert_eq!(super::super::beside(&shares, i), want, "{shares:?} at {i}");
        }
    }
}
