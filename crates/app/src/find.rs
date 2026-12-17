//! The find bar: floating at the pane's top right on the menu's frost, a field, the count, up, down and close.
//! What its buttons do are actions by name (`findPrev`, `findNext`, `findClose`), so their keys are the ones in
//! `ui.json`.

use crate::field::Field;
use crate::look::{Look, hsla};
use parallax::gpui::{
    AnyElement, App, CornerShape, Entity, InteractiveElement, IntoElement, ParentElement, Pixels,
    Role, SharedString, StatefulInteractiveElement, Styled, Window, div, px,
};
use parallax::icons::icon;
use std::rc::Rc;

/// An open find bar: its field and where the search is.
pub struct Find {
    pub field: Entity<Field>,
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

const fn g(n: f32) -> Pixels {
    px(4. * n)
}

/// The bar. `act` runs a button's action.
pub fn bar(
    find: &Find,
    look: &Look,
    act: impl Fn(&'static str, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let r = &look.roles;
    let size = px(look.ui.kind.size);
    let wash = |a: f32| hsla(r.ink).opacity(if look.light { a * 1.6 } else { a });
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
            .size(g(7.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(g(2.))
            .corner_shape(CornerShape::Continuous)
            .cursor_pointer()
            .hover(|d| d.bg(wash(0.08)))
            .active(|d| d.bg(wash(0.14)))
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
        .absolute()
        .top(g(2.))
        .right(g(2.))
        .w(px(look.ui.find.width))
        .p(g(1.))
        .flex()
        .items_center()
        .gap(g(1.))
        .rounded(g(3.))
        .corner_shape(CornerShape::Continuous)
        .backdrop(look.milk(0.72))
        .text_size(size)
        .child(div().flex_1().min_w_0().child(find.field.clone()))
        .child(
            div()
                .flex_none()
                .px(g(1.))
                .text_size(size - px(1.))
                .text_color(hsla(r.ink3))
                .child(count),
        )
        .children(buttons)
        .into_any_element()
}
