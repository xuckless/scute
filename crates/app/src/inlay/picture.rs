//! A picture: png, jpg, webp, gif (moving), svg, bmp and whatever else GPUI's decoders read. `--light`, `--warmth`
//! and `--colour` grade it with washes over it, so the file is never touched.

use crate::look::{Look, hsla};
use parallax::gpui::prelude::FluentBuilder as _;
use parallax::gpui::{
    AnyElement, IntoElement, ObjectFit, ParentElement, Styled, StyledImage, div, img,
};
use scute_config::scee::Show;
use std::path::PathBuf;

/// (flag, its range's end, the wash it adds towards that end, the wash towards the other end): a grade as data.
/// A wash is a role's colour; `None` there leaves that side alone.
type Wash = fn(&scute_config::Roles) -> scute_config::Rgb;
const GRADES: &[(&str, f32, Wash, Wash)] = &[
    ("light", 50., |r| r.ink, |r| r.ground),
    ("warmth", 50., |r| r.yellow, |r| r.blue),
];

pub fn draw(show: &Show, look: &Look) -> AnyElement {
    let source = match show.src.contains("://") {
        true => img(show.src.clone()),
        false => img(PathBuf::from(&show.src)),
    };
    let amount = |flag: &str| {
        show.flag(flag)
            .and_then(|v| v.parse::<f32>().ok())
            .unwrap_or(0.)
    };
    // The washes over it, half strength at the range's end: past that a picture is gone.
    let washes = GRADES.iter().filter_map(|(flag, end, up, down)| {
        let a = amount(flag) / end;
        let colour = if a >= 0. {
            up(&look.roles)
        } else {
            down(&look.roles)
        };
        (a != 0.).then(|| {
            div()
                .absolute()
                .inset_0()
                .bg(hsla(colour).opacity(a.abs().min(1.) * look.ui.inlay.grade))
        })
    });
    div()
        .relative()
        .size_full()
        .child(
            // Out of the flow: in it, the picture's own shape would set its height, past a split's.
            source
                .absolute()
                .inset_0()
                .size_full()
                .object_fit(ObjectFit::Contain)
                .when(amount("colour") <= -100., |i| i.grayscale(true)),
        )
        .children(washes)
        .into_any_element()
}
