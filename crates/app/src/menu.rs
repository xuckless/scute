//! Our menu: a panel of rows on the same flat milky frost as the bar, sized on the 4 px grid. Its rows are data
//! (`Row`); what a row does is the caller's value `T`, handed back when it's picked. A press anywhere outside the
//! panel, or Escape (the caller's), closes it.

use crate::look::{Look, hsla};
use crate::programs::sign;
use parallax::gpui::prelude::FluentBuilder as _;
use parallax::gpui::{
    Anchor, AnyElement, AnyView, App, CornerShape, FontWeight, InteractiveElement, IntoElement,
    MouseButton, ParentElement, Pixels, Point, Role, SharedString, StatefulInteractiveElement,
    Styled, Window, anchored, deferred, div, point, px,
};
use parallax::icons::icon;
use std::rc::Rc;

/// A menu's rows, top to bottom.
pub enum Row<T> {
    /// A quiet heading over the rows below it.
    Head(SharedString),
    /// A hairline between groups.
    Line,
    /// A line typed in place (the palette's query): its text with the caret after it, or the placeholder when empty.
    Typed {
        icon: SharedString,
        text: SharedString,
        placeholder: SharedString,
        caret: Pixels,
    },
    /// A row to pick: its icon (none when empty; `@command` is that program's mark, `programs::glyph`), its words, its keys, and whether it's the current choice (a check
    /// where the keys go).
    Item {
        icon: SharedString,
        label: SharedString,
        keys: String,
        on: bool,
        /// Lit as under the pointer (the palette's row Enter picks).
        lit: bool,
        pick: T,
    },
    /// A row whose right click picks the second value instead, such as a menu about the row's thing.
    Alt(Box<Row<T>>, T),
    /// A row whose pick opens a second step, marked with a chevron.
    More(Box<Row<T>>),
    /// A text field on a row of its own (`field.rs`), such as the answer to a question.
    Field(AnyView),
    /// A quiet last row of what keys do here, right-aligned: (words, keys).
    Hints(Vec<(SharedString, String)>),
}

/// Where the panel goes.
pub enum Place {
    /// Hanging from where it is laid out, by this corner (under a bar button).
    Hang(Anchor),
    /// With its top-left corner at this window point (where the mouse was right-clicked).
    At(Point<Pixels>),
}

/// The panel and the layer under it that closes it. `pick` gets the picked row's value; `close` runs on a press
/// outside the panel.
pub fn panel<T: Clone + 'static>(
    id: &'static str,
    look: &Look,
    rows: Vec<Row<T>>,
    place: Place,
    pick: impl Fn(T, &mut Window, &mut App) + 'static,
    close: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    let r = &look.roles;
    let m = &look.ui.menu;
    let g = |n: f32| look.g(n);
    let size = px(look.ui.kind.size);
    let small = size - px(m.smaller);
    let wash = |a: f32| look.wash(a);
    let squircle = CornerShape::Continuous;
    let pick = Rc::new(pick);
    // The icon column shows only when some row has an icon.
    let icons = rows.iter().any(|r| {
        let r: &Row<T> = match r {
            Row::Alt(inner, _) | Row::More(inner) => inner.as_ref(),
            _ => r,
        };
        matches!(r, Row::Item { icon, .. } if !icon.is_empty())
    });
    let rows = rows.into_iter().enumerate().map(|(i, row)| {
        let (row, more) = match row {
            Row::More(row) => (*row, true),
            row => (row, false),
        };
        let (row, alt) = match row {
            Row::Alt(row, alt) => (*row, Some(alt)),
            row => (row, None),
        };
        match row {
            Row::Head(words) => div()
                .h(g(m.head))
                .px(g(m.pad_x))
                .flex()
                .items_center()
                .text_size(small)
                .text_color(hsla(r.ink3))
                .child(words)
                .into_any_element(),
            Row::Line => div()
                .my(g(m.line_around[0]))
                .mx(g(m.line_around[1]))
                .h(px(m.line_width))
                .bg(wash(m.line))
                .into_any_element(),
            Row::Typed {
                icon: glyph,
                text,
                placeholder,
                caret,
            } => div()
                .h(g(m.row))
                .px(g(m.pad_x))
                .flex()
                .items_center()
                .gap(g(m.gap))
                .child(
                    div()
                        .flex_none()
                        .size(g(m.icon))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(sign(look, &glyph, hsla(r.ink2))),
                )
                // The caret sits right after what's typed, or before the placeholder.
                .child({
                    let caret = div().flex_none().w(caret).h(g(m.icon)).bg(hsla(r.accent));
                    let words = div().truncate();
                    div().flex().items_center().min_w_0().map(|d| {
                        if text.is_empty() {
                            d.child(caret)
                                .child(words.text_color(hsla(r.ink3)).child(placeholder))
                        } else {
                            d.child(words.text_color(hsla(r.ink)).child(text))
                                .child(caret)
                        }
                    })
                })
                .into_any_element(),
            // Alt is unwrapped above; one inside another isn't drawn.
            Row::Alt(..) | Row::More(..) => div().into_any_element(),
            Row::Hints(hints) => div()
                .h(g(m.head))
                .px(g(m.pad_x))
                .flex()
                .items_center()
                .justify_end()
                .gap(g(m.gap))
                .text_size(small)
                .text_color(hsla(r.ink3))
                .children(hints.into_iter().flat_map(|(words, keys)| {
                    [
                        div().child(words).into_any_element(),
                        div()
                            .text_color(hsla(r.ink2))
                            .child(keys)
                            .into_any_element(),
                    ]
                }))
                .into_any_element(),
            // The field fills the panel's width.
            Row::Field(field) => div()
                .h(g(m.row))
                .px(g(m.pad_x))
                .flex()
                .items_center()
                .child(div().flex_1().min_w_0().child(field))
                .into_any_element(),
            Row::Item {
                icon: glyph,
                label,
                keys,
                on,
                lit,
                pick: value,
            } => {
                let (pick, pick_alt) = (pick.clone(), pick.clone());
                div()
                    .when_some(alt, |d, alt| {
                        d.on_mouse_down(MouseButton::Right, move |_, window, cx| {
                            cx.stop_propagation();
                            pick_alt(alt.clone(), window, cx)
                        })
                    })
                    .id((id, i))
                    .h(g(m.row))
                    .px(g(m.pad_x))
                    .flex()
                    .items_center()
                    .gap(g(m.gap))
                    .rounded(g(m.radius))
                    .corner_shape(squircle)
                    .cursor_pointer()
                    .when(lit, |d| d.bg(wash(m.hover)))
                    .hover(|d| d.bg(wash(m.hover)))
                    .active(|d| d.bg(wash(m.press)))
                    .role(Role::MenuItem)
                    .aria_label(label.clone())
                    .on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        pick(value.clone(), window, cx)
                    })
                    .when(icons, |d| {
                        d.child(
                            div()
                                .flex_none()
                                .size(g(m.icon))
                                .flex()
                                .items_center()
                                .justify_center()
                                .when(!glyph.is_empty(), |d| {
                                    d.child(sign(look, &glyph, hsla(r.ink2)))
                                }),
                        )
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(hsla(r.ink))
                            .when(on, |d| d.font_weight(FontWeight::MEDIUM))
                            .child(label),
                    )
                    .map(|d| {
                        if on {
                            d.child(icon("check").color(hsla(r.accent)))
                        } else {
                            d.child(
                                div()
                                    .flex_none()
                                    .text_size(small)
                                    .text_color(hsla(r.ink3))
                                    .child(keys),
                            )
                        }
                    })
                    .when(more, |d| d.child(icon("chevron-right").color(hsla(r.ink3))))
                    .into_any_element()
            }
        }
    });
    let body = div()
        .id(id)
        .occlude()
        .min_w(g(m.width[0]))
        .max_w(g(m.width[1]))
        // A long list (every installed font) scrolls.
        .max_h(g(110.))
        .overflow_y_scroll()
        .p(g(m.pad))
        .flex()
        .flex_col()
        .rounded(g(m.corner))
        .corner_shape(squircle)
        .backdrop(look.milk(m.milk))
        .text_size(size)
        .role(Role::Menu)
        .children(rows);
    let hang = anchored().snap_to_window_with_margin(g(m.margin));
    let hang = match place {
        Place::Hang(corner) => hang.anchor(corner),
        Place::At(at) => hang.position(at),
    };
    // Under the panel, the whole window: a press there (either button) closes the menu and goes nowhere else.
    let close = Rc::new(close);
    let shut = |close: Rc<dyn Fn(&mut Window, &mut App)>| {
        move |_: &parallax::gpui::MouseDownEvent, window: &mut Window, cx: &mut App| {
            cx.stop_propagation();
            close(window, cx)
        }
    };
    let scrim = anchored().position(point(px(0.), px(0.))).child(
        div()
            .id((id, usize::MAX))
            .w(px(1e5))
            .h(px(1e5))
            .occlude()
            .on_mouse_down(MouseButton::Left, shut(close.clone()))
            .on_mouse_down(MouseButton::Right, shut(close)),
    );
    div()
        .child(deferred(scrim).with_priority(1))
        .child(deferred(hang.child(body)).with_priority(2))
        .into_any_element()
}
