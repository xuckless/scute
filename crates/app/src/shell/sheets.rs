//! The active tab's panes on screen: a run of splits with its gaps, a pane on its sheet under its header.

use super::view::spot;
use super::{Axis, Drag, Scute, Split, Spot};
use crate::look::hsla;
use crate::pane::TermPane;
use crate::programs::{glyph, sign};
use parallax::gpui::{
    AnyElement, App, Context, CornerShape, Div, Entity, EntityId, InteractiveElement, IntoElement,
    MouseButton, MouseDownEvent, ParentElement, Role, SharedString, StatefulInteractiveElement,
    StyleRefinement, Styled, div, px,
};
use parallax::icons::icon;
use parallax::prelude::*;
use parallax_style::layout_id::LayoutIdExt as _;
use parallax_style::transition::{Props, TransitionExt as _};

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
                let down = *axis == Axis::Down;
                let last = kids.len().saturating_sub(1);
                let total: f32 = kids.iter().map(|(w, _)| *w).sum::<f32>().max(f32::EPSILON);
                let mut row: Vec<AnyElement> = Vec::new();
                for (i, (weight, kid)) in kids.iter().enumerate() {
                    let mut at = path.clone();
                    at.push(i);
                    row.push(
                        div()
                            .flex()
                            .flex_shrink(1.)
                            .flex_basis(parallax::gpui::relative(*weight / total))
                            .min_w_0()
                            .min_h_0()
                            .child(self.sheets(kid, at, focused, cx))
                            .into_any_element(),
                    );
                    // The gap after it, where the frame shows: dragged to share the run out again.
                    if i < last {
                        let gap = Drag::Gap(path.clone(), i);
                        row.push(
                            div()
                                .id(SharedString::from(format!("gap-{path:?}-{i}")))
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
                    .child(spot(&self.spots, Spot::Run(path)))
                    .children(row)
                    .into_any_element()
            }
            Split::Pane(pane) => self.pane_sheet(pane, focused, cx),
        }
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
        let on = pane.entity_id() == focused;
        let id = pane.entity_id().as_u64();
        let motion = cx.theme().motion.clone();
        let see_through = pn.opacity < 1.;
        let header = self.pane_header(pane, on, cx);
        let me = pane.clone();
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
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |s, _, window, cx| s.focus_pane(me.clone(), window, cx)),
            )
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
            // A pane resting out of focus dims a little, as a tiler does (ui.json `pane.restDim`).
            .opacity(if on || !pn.rest_dim { 1. } else { pn.dim })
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
            Some(Drag::Landing { .. } | Drag::Rail | Drag::Gap(..)) | None => return None,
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
    /// colour.
    fn pane_header(&self, pane: &Entity<TermPane>, on: bool, cx: &mut Context<Self>) -> Div {
        let r = &self.look.roles;
        let ui = &self.look.ui;
        let pn = &ui.pane;
        let g = |n: f32| self.look.g(n);
        let id = pane.entity_id().as_u64();
        let hover = cx.theme().motion.hover.clone();
        let utilities = pn.buttons.iter().enumerate().map(|(i, b)| {
            let me = pane.clone();
            let action = b.act.clone();
            div()
                .id(SharedString::from(format!("pane-button-{id}-{i}")))
                .size(g(pn.button))
                .flex()
                .items_center()
                .justify_center()
                .rounded(g(pn.button_radius))
                .corner_shape(CornerShape::Continuous)
                .cursor_pointer()
                .hover(|d| d.bg(self.look.wash(pn.button_hover)))
                .role(Role::Button)
                .aria_label(SharedString::from(b.label.clone()))
                .on_click(cx.listener(move |s, _, window, cx| {
                    cx.stop_propagation();
                    s.focus_pane(me.clone(), window, cx);
                    s.act(&action, window, cx);
                }))
                .child(icon(SharedString::from(b.icon.clone())).color(hsla(r.ink3)))
                .transition(Props::COLORS, hover.clone())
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
        // The header wears the program's top-row colour, so it blends into whatever the program paints; as
        // see-through as the terminal's ground (`pane.opacity`).
        let ground = p.header_ground().unwrap_or(hsla(r.ground));
        let see_through = pn.opacity < 1.;
        div()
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
            .bg(if see_through {
                ground.opacity(pn.opacity)
            } else {
                ground
            })
            .child(sign(&self.look, &program, hsla(r.ink3)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(hsla(if on { r.ink } else { r.ink2 }))
                    .child(name),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(pn.button_gap))
                    .children(utilities),
            )
    }
}
