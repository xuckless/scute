//! The active tab's panes on screen: a run of splits with its gaps, a pane on its sheet under its header.

use super::frame::{In, Shows};
use super::view::spot;
use super::{Axis, Drag, Scute, Split, Spot};
use crate::look::hsla;
use crate::pane::{Keys, TermPane};
use crate::programs::{glyph, sign};
use parallax::gpui::{
    AnyElement, App, ClickEvent, Context, CornerShape, Entity, EntityId, Hsla, InteractiveElement,
    IntoElement, MouseButton, MouseDownEvent, ParentElement, Role, SharedString,
    StatefulInteractiveElement, StyleRefinement, Styled, Window, div, px,
};
use parallax::icons::icon;
use parallax::prelude::*;
use parallax_style::layout_id::LayoutIdExt as _;
use parallax_style::transition::{Props, TransitionExt as _};
use scute_config::{PaneButton, Rgb, When, contrast, legible};

/// The header buttons (`pane.buttons`) that mean something in a tab of `panes` panes. A zoomed pane's tab still has
/// the others, so the button that leaves the zoom stays.
fn fitting(buttons: &[PaneButton], panes: usize) -> impl Iterator<Item = &PaneButton> {
    buttons.iter().filter(move |b| match b.when {
        When::Always => true,
        When::Split => panes > 1,
    })
}

impl Scute {
    /// A split as sheets: a pane on its own sheet (its header, then the terminal), a run as its splits in a row or a
    /// column with the frame showing between them.
    pub(super) fn sheets(
        &self,
        split: &Split,
        path: Vec<usize>,
        focused: EntityId,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match split {
            Split::Run(axis, kids) => {
                let total: f32 = kids.iter().map(|(w, _)| *w).sum::<f32>().max(f32::EPSILON);
                let sheets = (kids.iter().enumerate())
                    .map(|(i, (weight, kid))| {
                        let at = path.iter().copied().chain([i]).collect();
                        (weight / total, self.sheets(kid, at, focused, cx))
                    })
                    .collect();
                let gap = |i| Drag::Gap(path.clone(), i);
                self.run(*axis, sheets, Spot::Run(path.clone()), gap, cx)
            }
            Split::Pane(pane) => {
                let sheet = self.pane_sheet(pane, focused, cx);
                let id = pane.entity_id();
                let Some((axis, share)) = pane.read(cx).aside.as_ref().map(|a| (a.axis, a.share))
                else {
                    return sheet;
                };
                let aside = self.aside_sheet(pane, focused, cx);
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
        let bright = on || !pn.rest_dim;
        let shows = match bright {
            true => Shows::Nothing,
            false => Shows::Field,
        };
        let me = pane.downgrade();
        let shut = move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
            let _ = me.update(cx, |p, cx| p.shut_aside(cx));
        };
        let shut = self.header_button(format!("aside-shut-{id}"), "x", "Close", r.ground, shut, cx);
        div()
            .id(("aside", id))
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .rounded(px(pn.radius))
            .corner_shape(CornerShape::Continuous)
            .bg(hsla(r.ground))
            .overflow_hidden()
            .child(spot(&self.spots, Spot::Panel(pane.entity_id())))
            .child(self.covers(view.entity_id(), shows))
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
            .child(div().relative().flex_1().min_h_0().flex().child(view))
            .child(self.pressed(pane, Keys::Panel, cx))
            .opacity(if bright { 1. } else { pn.dim })
            .transition(Props::OPACITY, cx.theme().motion.hover.clone())
            .into_any_element()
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
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let r = &self.look.roles;
        let pn = &self.look.ui.pane;
        let on = pane.entity_id() == focused && pane.read(cx).keys() == Keys::Terminal;
        let id = pane.entity_id().as_u64();
        let motion = cx.theme().motion.clone();
        let see_through = pn.opacity < 1.;
        let bright = on || !pn.rest_dim;
        let shows = match (bright, see_through) {
            (false, _) => Shows::Field,
            (true, true) => Shows::Blur,
            (true, false) => Shows::Nothing,
        };
        pane.update(cx, |p, cx| p.catch_up(cx));
        let header = self.pane_header(pane, on, cx);
        let sheet = div()
            .id(("sheet", id))
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .rounded(px(pn.radius))
            .corner_shape(CornerShape::Continuous)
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
            .child(
                div().relative().flex_1().min_h_0().flex().child(
                    match pane.read(cx).keeps_still() {
                        // Drawn again only when it changed, not with every step of the field around it.
                        true => (pane.clone())
                            .cached(StyleRefinement::default().size_full())
                            .into_any_element(),
                        false => pane.clone().into_any_element(),
                    },
                ),
            )
            .child(self.pressed(pane, Keys::Terminal, cx))
            // A pane resting out of focus dims a little, as a tiler does (ui.json `pane.restDim`).
            .opacity(if bright { 1. } else { pn.dim })
            // Focus dims and brightens softly; a split glides the panes to their new places (the layout id
            // below). Nothing scales or pops: a pane shown again (a tab switch) just appears.
            .transition(Props::OPACITY, motion.hover.clone());
        div()
            .relative()
            .flex_1()
            // Said, not left to stretch: a morph pins an `auto` height to its last target, and at fractional
            // sizes may never let go (Parallax, bugs-found-by-scute.md), so the pane stayed short.
            .h_full()
            .min_w_0()
            .min_h_0()
            .flex()
            .child(spot(&self.spots, Spot::Pane(pane.entity_id())))
            .child(sheet)
            .children(self.landing_zone(pane.entity_id(), cx))
            .map(|d| {
                let glide = SharedString::from(format!("sheet-{id}"));
                // The same id either way, so what the pane holds keeps its state.
                match self.resizing {
                    Some(_) => d.id(glide).into_any_element(),
                    None => d
                        .layout_id(glide)
                        .with_transition(motion.fast_spatial)
                        .into_any_element(),
                }
            })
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
        let panes = (self.tabs.get(self.active)).map_or(0, |t| t.root.panes().len());
        let utilities = fitting(&pn.buttons, panes).map(|b| {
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
                    .children(utilities),
            )
            .transition(Props::COLORS, cx.theme().motion.fast_spatial.clone())
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A lone pane is closed by its tab and has nothing to zoom out of; in a split both buttons are there.
    #[test]
    fn header_buttons_know_their_tab() {
        let ui = scute_config::Design::defaults().unwrap().ui;
        for (panes, want) in [
            (1, vec!["splitRight", "splitDown"]),
            (2, vec!["splitRight", "splitDown", "zoomPane", "closePane"]),
            (3, vec!["splitRight", "splitDown", "zoomPane", "closePane"]),
        ] {
            let got: Vec<&str> = fitting(&ui.pane.buttons, panes)
                .map(|b| b.act.as_str())
                .collect();
            assert_eq!(got, want, "{panes} panes");
        }
    }
}
