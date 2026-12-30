//! The find bar: floating at the pane's top right on the menu's frost, a field, the count, up, down and close.
//! What its buttons do are actions by name (`findPrev`, `findNext`, `findClose`), so their keys are the ones in
//! `ui.json`.

use crate::field::Field;
use crate::look::{Look, hsla};
use parallax::gpui::{
    AnyElement, App, CornerShape, Entity, InteractiveElement, IntoElement, MouseButton,
    ParentElement, Role, SharedString, StatefulInteractiveElement, Styled, Window, div, px,
};
use parallax::icons::icon;
use std::rc::Rc;

/// An open find bar: its field and where the search is.
pub struct Find {
    pub field: Entity<Field>,
    /// The field's news, heard for as long as the bar is open.
    pub _events: parallax::gpui::Subscription,
    /// What is being looked for, as last searched.
    pub needle: String,
    /// The match picked (1 is the newest) and how many there are.
    pub at: Option<usize>,
    pub total: usize,
}

/// The bar's buttons: (icon, what it says to a screen reader, action).
const BUTTONS: &[(&str, &str, &str)] = &[
    ("chevron-up", "Older match", "findNext"),
    ("chevron-down", "Newer match", "findPrev"),
    ("x", "Close", "findClose"),
];

/// The bar. `act` runs a button's action.
pub fn bar(
    find: &Find,
    look: &Look,
    act: impl Fn(&'static str, &mut Window, &mut App) + 'static,
) -> AnyElement {
    // The menu's sizes, frost and washes (`ui.menu`): the bar is a one-row menu.
    let (r, m) = (&look.roles, &look.ui.menu);
    let g = |n: f32| look.g(n);
    let size = look.text();
    let act = Rc::new(act);
    let count: SharedString = match (find.at, find.total) {
        (_, 0) if find.needle.is_empty() => "".into(),
        (_, 0) => "No matches".into(),
        (Some(at), n) => format!("{at} of {n}").into(),
        (None, n) => format!("{n}").into(),
    };
    let buttons = BUTTONS.iter().map(|(glyph, label, action)| {
        let act = act.clone();
        div()
            .id(*action)
            .flex_none()
            .size(g(m.row))
            .flex()
            .items_center()
            .justify_center()
            .rounded(g(m.radius))
            .corner_shape(CornerShape::Continuous)
            .cursor_pointer()
            .hover(|d| d.bg(look.wash(m.hover)))
            .active(|d| d.bg(look.wash(m.press)))
            .role(Role::Button)
            .aria_label(*label)
            .on_click(move |_, window, cx| {
                cx.stop_propagation();
                act(action, window, cx)
            })
            .child(icon(*glyph).color(hsla(r.ink2)))
    });
    div()
        .id("find")
        .occlude()
        // A press on the bar is the bar's: the pane under it would take the keys back to the grid.
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .absolute()
        .top(g(m.margin))
        .right(g(m.margin))
        .w(px(look.ui.find.width))
        .p(g(m.pad))
        .flex()
        .items_center()
        .gap(g(m.pad))
        .rounded(g(m.corner))
        .corner_shape(CornerShape::Continuous)
        .backdrop(look.milk(m.milk))
        .shadow(look.shadows().md)
        .text_size(size)
        .child(div().flex_1().min_w_0().child(find.field.clone()))
        .child(
            div()
                .flex_none()
                .px(g(m.pad))
                .text_size(look.small())
                .text_color(hsla(r.ink3))
                .child(count),
        )
        .children(buttons)
        .into_any_element()
}
