//! What `see` shows in the scrollback: each thing over the rows it reserved, scrolling with the text.

use crate::look::{Look, hsla};
use parallax::gpui::{
    AnyElement, CornerShape, IntoElement, ObjectFit, ParentElement, Pixels, SharedString, Styled,
    StyledImage, div, img, px,
};
use seesaw_config::see::{Kind as ShowKind, Show};
use std::path::PathBuf;

/// Something shown in the scrollback, anchored to the screen row it arrived on.
pub struct Shown {
    pub row: u32,
    pub col: u16,
    pub show: Show,
}

/// `s` at its place on a screen whose first row is `top`, over cells of `cell` (as drawn: stretched edge to edge).
pub fn draw(s: &Shown, top: u32, (grid_w, grid_h): (Pixels, Pixels), look: &Look) -> AnyElement {
    let y = (s.row as f32 - top as f32) * f32::from(grid_h);
    let x = f32::from(s.col) * f32::from(grid_w);
    let (w, h) = (
        f32::from(s.show.cols) * f32::from(grid_w),
        f32::from(s.show.rows) * f32::from(grid_h),
    );
    let body = match s.show.kind {
        ShowKind::Image => img(PathBuf::from(&s.show.src))
            .size_full()
            .object_fit(ObjectFit::Cover)
            .into_any_element(),
        ShowKind::Video | ShowKind::Web => div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(hsla(look.roles.well))
            .text_color(hsla(look.roles.ink2))
            .child(SharedString::from(format!(
                "{} · click to load",
                s.show.src
            )))
            .into_any_element(),
    };
    div()
        .absolute()
        .left(px(x))
        .top(px(y))
        .w(px(w))
        .h(px(h))
        .rounded(px(look.ui.inlay.radius))
        .corner_shape(CornerShape::Continuous)
        .overflow_hidden()
        .child(body)
        .into_any_element()
}
