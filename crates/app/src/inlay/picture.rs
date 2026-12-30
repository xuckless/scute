//! A picture: png, jpg, webp, gif (moving), svg, bmp and whatever else GPUI's decoders read. `--light`, `--warmth`
//! and `--colour` grade it with washes over it, so the file is never touched.

use super::svg::PictureFile;
use crate::look::hsla;
use parallax::gpui::prelude::FluentBuilder as _;
use parallax::gpui::{
    AnyElement, App, ImageSource, InteractiveElement, IntoElement, ObjectFit, ParentElement,
    Styled, StyledImage, Window, div, img, relative,
};
use parallax_animated_svg::animated_svg;
use scute_config::scee::Show;
use std::path::PathBuf;

/// (flag, its range's end, the wash it adds towards that end, the wash towards the other end): a grade as data.
/// A wash is a role's colour; `None` there leaves that side alone.
type Wash = fn(&scute_config::Roles) -> scute_config::Rgb;
const GRADES: &[(&str, f32, Wash, Wash)] = &[
    ("light", 50., |r| r.ink, |r| r.ground),
    ("warmth", 50., |r| r.yellow, |r| r.blue),
];

/// How a picture is looked at: how many times the size that fits, and the share of what hangs over that is off to the
/// left and the top (0..1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    zoom: f32,
    at: [f32; 2],
}

/// The size that fits, in the middle.
pub const FITS: View = View {
    zoom: 1.,
    at: [0.5; 2],
};

/// What a key does to the `View`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Look {
    /// This many times closer.
    Zoom(f32),
    Fit,
    /// By this share of the frame, right and down.
    Pan(f32, f32),
}

impl View {
    /// The view after `look`, never closer than `most` times the size that fits nor smaller than it. A picture that
    /// fits has nowhere to pan.
    pub fn after(self, look: Look, most: f32) -> View {
        match look {
            Look::Fit => FITS,
            Look::Zoom(by) => View {
                zoom: (self.zoom * by).clamp(1., most.max(1.)),
                ..self
            },
            Look::Pan(..) if self.zoom <= 1. => FITS,
            Look::Pan(x, y) => View {
                at: [
                    self.at[0] + x / (self.zoom - 1.),
                    self.at[1] + y / (self.zoom - 1.),
                ]
                .map(|a| a.clamp(0., 1.)),
                ..self
            },
        }
    }
}

/// The picture of shown thing `id`, or why there is none. Nothing while a file is being read.
pub fn draw(
    show: &Show,
    id: u64,
    view: View,
    look: &crate::look::Look,
    window: &mut Window,
    cx: &mut App,
) -> Result<AnyElement, &'static str> {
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
    let grey = amount("colour") <= -100.;
    let (still, moving) = match show.src.contains("://") {
        true => (img(show.src.clone()), None),
        false => {
            let key = (PathBuf::from(&show.src), cx.reduce_motion());
            let Some(read) = window.use_asset::<PictureFile>(&key, cx) else {
                return Ok(div().into_any_element());
            };
            let read = read?;
            (img(ImageSource::Render(read.still)), read.moving)
        }
    };
    // Out of the flow: in it, the picture's own shape would set its height, past a split's.
    let (left, top) = (
        relative(view.at[0] * (1. - view.zoom)),
        relative(view.at[1] * (1. - view.zoom)),
    );
    let picture = match moving.filter(|_| !grey) {
        // The engine has no grey: a greyed drawing shows still.
        Some(drawing) => animated_svg(("drawing", id), drawing)
            .absolute()
            .left(left)
            .top(top)
            .size(relative(view.zoom))
            .overflow_hidden()
            .into_any_element(),
        None => still
            // Without an id of its own a moving picture stays on its first frame.
            .id(("picture", id))
            .absolute()
            .left(left)
            .top(top)
            .size(relative(view.zoom))
            .object_fit(ObjectFit::Contain)
            .when(grey, |i| i.grayscale(true))
            .into_any_element(),
    };
    Ok(div()
        .relative()
        .size_full()
        .child(picture)
        .children(washes)
        .into_any_element())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_is_looked_at_by_its_table() {
        let view = |zoom, x, y| View { zoom, at: [x, y] };
        // name, the view, what is done, the view after it
        let rows = [
            ("closer", FITS, Look::Zoom(2.), view(2., 0.5, 0.5)),
            (
                "closest",
                view(6., 0.5, 0.5),
                Look::Zoom(2.),
                view(8., 0.5, 0.5),
            ),
            ("wider", view(4., 0., 1.), Look::Zoom(0.5), view(2., 0., 1.)),
            ("widest", FITS, Look::Zoom(0.5), FITS),
            ("fit", view(4., 0., 1.), Look::Fit, FITS),
            (
                "pan right",
                view(2., 0.5, 0.5),
                Look::Pan(0.25, 0.),
                view(2., 0.75, 0.5),
            ),
            (
                "pan up",
                view(3., 0.5, 0.5),
                Look::Pan(0., -0.5),
                view(3., 0.5, 0.25),
            ),
            (
                "pan to the edge",
                view(2., 0.9, 0.5),
                Look::Pan(0.25, 0.),
                view(2., 1., 0.5),
            ),
            ("nowhere to pan", FITS, Look::Pan(0.25, 0.25), FITS),
        ];
        for (name, from, look, want) in rows {
            assert_eq!(from.after(look, 8.), want, "{name}");
        }
    }
}
