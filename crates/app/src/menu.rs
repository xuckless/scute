//! Our menu: a panel of rows on the same flat milky frost as the bar, sized on the 4 px grid. Its rows are data
//! (`Row`); what a row does is the caller's value `T`, handed back when it's picked. A press anywhere outside the
//! panel, or Escape (the caller's), closes it.

use crate::look::{Look, hsla};
use crate::programs::sign;
use parallax::gpui::prelude::FluentBuilder as _;
use parallax::gpui::{
    Anchor, AnyElement, AnyView, App, CornerShape, InteractiveElement, IntoElement, MouseButton,
    ParentElement, Pixels, Point, Role, SharedString, StatefulInteractiveElement, Styled, Window,
    anchored, deferred, div, point, px,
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
    /// A row with actions of its own at its end.
    With(Box<Row<T>>, Tail<T>),
    /// A row that destroys something, in red.
    Red(Box<Row<T>>),
    /// A row whose pick opens a second step, marked with a chevron.
    More(Box<Row<T>>),
    /// A text field on a row of its own (`field.rs`), such as the answer to a question.
    Field(AnyView),
    /// A quiet last row of what keys do here, right-aligned: (words, keys).
    Hints(Vec<(SharedString, String)>),
}

/// What a row can do beside being picked. The panel stays open for all of it (the owner of the menu sees to that).
pub struct Tail<T> {
    /// Opens the row's own small menu: a chevron at its end, or a right click anywhere on it.
    pub more: Option<T>,
    /// That menu while it is open: its rows, and where the pointer opened it (nothing nested is far from the hand).
    pub open: Option<(Vec<Row<T>>, Point<Pixels>)>,
    /// A cross at the row's end that ends or closes its thing at once, with what it is called.
    pub kill: Option<(SharedString, T)>,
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
    let body = list(id, look, rows, Rc::new(pick));
    float(id, look, body, place, close)
}

/// Anything that floats over the window until it is answered or pressed away from: a menu's panel, a question. `close`
/// runs on a press outside it.
pub fn float(
    id: &'static str,
    look: &Look,
    body: AnyElement,
    place: Place,
    close: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    let hang = anchored().snap_to_window_with_margin(look.g(look.ui.menu.margin));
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

/// A menu's frosted panel of rows; `panel` hangs it, and a row may nest one more.
fn list<T: Clone + 'static>(
    id: &'static str,
    look: &Look,
    rows: Vec<Row<T>>,
    pick: Rc<dyn Fn(T, &mut Window, &mut App)>,
) -> AnyElement {
    let r = &look.roles;
    let m = &look.ui.menu;
    let g = |n: f32| look.g(n);
    let size = look.text();
    let small = look.small();
    let wash = |a: f32| look.wash(a);
    let squircle = CornerShape::Continuous;
    // The icon column shows only when some row has an icon.
    let icons = rows.iter().any(|r| {
        let r: &Row<T> = match r {
            Row::With(inner, _) | Row::More(inner) | Row::Red(inner) => inner.as_ref(),
            _ => r,
        };
        matches!(r, Row::Item { icon, .. } if !icon.is_empty())
    });
    let rows = rows.into_iter().enumerate().map(|(i, row)| {
        let (row, more) = match row {
            Row::More(row) => (*row, true),
            row => (row, false),
        };
        let (row, tail) = match row {
            Row::With(row, tail) => (*row, Some(tail)),
            row => (row, None),
        };
        let (row, red) = match row {
            Row::Red(row) => (*row, true),
            row => (row, false),
        };
        let (more_of, open, kill) = match tail {
            Some(t) => (t.more, t.open, t.kill),
            None => (None, None, None),
        };
        match row {
            // As tall as its words: a question may name a long command.
            Row::Head(words) => div()
                .min_h(g(m.head))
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
            // The wrappers are unwrapped above; one inside its own kind isn't drawn.
            Row::With(..) | Row::More(..) | Row::Red(..) => div().into_any_element(),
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
            // The field fills the panel's width, as a row's highlight does: the same room above it as beside it.
            Row::Field(field) => div()
                .h(g(m.row))
                .mb(g(m.pad))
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
                let (ink, quiet) = match red {
                    true => (r.red, r.red),
                    false => (r.ink, r.ink2),
                };
                let tint = move |a: f32| match red {
                    true => hsla(r.red).opacity(a),
                    false => wash(a),
                };
                // A small target at the row's end: an icon in a square as tall as the row allows.
                let end = |name: &'static str, words: SharedString, colour, over, value: T| {
                    let pick = pick.clone();
                    div()
                        .id(name)
                        .flex_none()
                        .size(g(m.end))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(g(m.radius))
                        .corner_shape(squircle)
                        .hover(move |d| d.bg(over))
                        .role(Role::Button)
                        .aria_label(words)
                        .on_click(move |_, window, cx| {
                            cx.stop_propagation();
                            pick(value.clone(), window, cx)
                        })
                        .child(sign(look, name, colour))
                };
                let ends = [
                    more_of.clone().map(|v| {
                        end(
                            "chevron-right",
                            label.clone(),
                            hsla(r.ink3),
                            wash(m.press),
                            v,
                        )
                    }),
                    kill.map(|(words, v)| {
                        let over = hsla(r.red).opacity(m.press + m.hover);
                        end("x", words, hsla(r.red), over, v)
                    }),
                ];
                let nested = open.map(|(rows, at)| {
                    let body = list("nested", look, rows, pick.clone());
                    let hang = anchored()
                        .snap_to_window_with_margin(g(m.margin))
                        .position(at);
                    deferred(hang.child(body)).with_priority(3)
                });
                let (pick, pick_more) = (pick.clone(), pick.clone());
                div()
                    .when_some(more_of, |d, more| {
                        d.on_mouse_down(MouseButton::Right, move |_, window, cx| {
                            cx.stop_propagation();
                            pick_more(more.clone(), window, cx)
                        })
                    })
                    .children(nested)
                    .id((id, i))
                    .h(g(m.row))
                    .px(g(m.pad_x))
                    .flex()
                    .items_center()
                    .gap(g(m.gap))
                    .rounded(g(m.radius))
                    .corner_shape(squircle)
                    .cursor_pointer()
                    .when(lit, |d| d.bg(tint(m.hover)))
                    .hover(|d| d.bg(tint(m.hover)))
                    .active(|d| d.bg(tint(m.press)))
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
                                    d.child(sign(look, &glyph, hsla(quiet)))
                                }),
                        )
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(hsla(ink))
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
                    .children(ends.into_iter().flatten())
                    .into_any_element()
            }
        }
    });
    div()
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
        .shadow(look.shadows().md)
        .text_size(size)
        .role(Role::Menu)
        .children(rows.map(|row| div().flex_none().child(row)))
        .into_any_element()
}
