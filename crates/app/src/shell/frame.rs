//! The window's frame: the field (shaders/frame.wgsl) under everything, and the wallpaper under it. The field's shader
//! is most of what a frame of ours costs the GPU, so it is painted only where no solid sheet covers it.

use super::Scute;
use super::view::{SEEN_BODY, SEEN_PILL, SEEN_SHEET, rgba, tone};
use crate::look::hsla;
use crate::wallpaper;
use parallax::gpui::{
    App, Bounds, ContentMask, CornerShape, Corners, CustomMaterial, Decorations, Div, EntityId,
    ImageSource, IntoElement, ParentElement, Pixels, Styled, Tiling, Window, canvas, div, img,
    point, px,
};
use parallax::prelude::*;
use scute_config::mix;
use std::collections::HashSet;

/// What hides the field. Sheets are laid out before anything is painted, so the field knows where they are in the very
/// frame it is painted in: a sheet that glides, opens or closes never leaves a hole behind.
#[derive(Default)]
pub(super) struct Covers {
    /// The solid parts of this frame's sheets, window px.
    solid: Vec<Bounds<Pixels>>,
    /// What this frame's glass on the field reads of it: more than its own bounds, some of it under a sheet.
    read: Vec<Bounds<Pixels>>,
    /// The views whose sheets were last painted at full strength: one coming into focus is see-through until its fade
    /// ends.
    full: HashSet<EntityId>,
}

/// How the field gets on screen.
pub(super) enum Ground {
    /// Its shader isn't registered: the frame shows nothing of ours.
    Bare,
    /// By the Scaffold, whole, as its own ground: a floating window casts its shadow inside its edge too, under the
    /// field; and over a wallpaper each strip would blur the ones painted before it into its picture.
    Whole(CustomMaterial),
    /// Right under the Scaffold, in strips around the `Covers`.
    Around(CustomMaterial),
}

/// `b` on whole device pixels: its first corner taken to one by `from`, its last by `to`.
fn pixels(
    b: Bounds<Pixels>,
    scale: f32,
    from: fn(f32) -> f32,
    to: fn(f32) -> f32,
) -> Bounds<Pixels> {
    Bounds::from_corners(
        b.origin.map(|n| px(from(f32::from(n) * scale) / scale)),
        b.bottom_right()
            .map(|n| px(to(f32::from(n) * scale) / scale)),
    )
}

/// The parts of a sheet nothing shows through: all of it but the squares its round corners are in (a continuous corner
/// starts within twice its radius), as two rects that cross, each one px inside the sheet, whose own edge is
/// antialiased.
fn solid(sheet: Bounds<Pixels>, radius: Pixels, scale: f32) -> [Bounds<Pixels>; 2] {
    let (edge, corner) = (px(1.), radius * 2.);
    [(edge, corner), (corner, edge)].map(|(x, y)| {
        let by = point(x, y);
        let part = Bounds::from_corners(sheet.origin + by, sheet.bottom_right() - by);
        pixels(part, scale, f32::ceil, f32::floor)
    })
}

/// What is left of `area` without `holes`, as rects that don't overlap.
fn around(area: Bounds<Pixels>, holes: &[Bounds<Pixels>]) -> Vec<Bounds<Pixels>> {
    holes.iter().fold(vec![area], |left, hole| {
        left.into_iter()
            .flat_map(|part| {
                let hole = part.intersect(hole);
                if hole.is_empty() {
                    return vec![part];
                }
                let (a, b) = (part.origin, part.bottom_right());
                let (c, d) = (hole.origin, hole.bottom_right());
                // Above, left of, right of and below the hole.
                [
                    (a, point(b.x, c.y)),
                    (point(a.x, c.y), point(c.x, d.y)),
                    (point(d.x, c.y), point(b.x, d.y)),
                    (point(a.x, d.y), b),
                ]
                .map(|(from, to)| Bounds::from_corners(from, to))
                .into_iter()
                .filter(|part| !part.is_empty())
                .collect()
            })
            .collect()
    })
}

impl Scute {
    /// Says that the sheet this is laid in, view `id`'s, hides the field while it is `opaque` and at full strength.
    pub(super) fn covers(&self, id: EntityId, opaque: bool) -> impl IntoElement + use<> {
        let (laid, painted) = (self.covers.clone(), self.covers.clone());
        let radius = px(self.look.ui.pane.radius);
        canvas(
            move |sheet, window, _| {
                let mut covers = laid.borrow_mut();
                if opaque && covers.full.contains(&id) {
                    let sheet = sheet.intersect(&window.content_mask().bounds);
                    covers
                        .solid
                        .extend(solid(sheet, radius, window.scale_factor()));
                }
            },
            move |_, _, window, _| {
                let full = &mut painted.borrow_mut().full;
                match window.element_opacity() < 1. {
                    true => full.remove(&id),
                    false => full.insert(id),
                };
            },
        )
        .absolute()
        .inset_0()
    }

    /// Says that what this is laid in holds glass on the field, which reads the field that far around it.
    pub(super) fn glass(&self) -> impl IntoElement + use<> {
        let (covers, reach) = (self.covers.clone(), px(self.look.milk(0.).reach()));
        canvas(
            move |glass, window, _| {
                let read = glass.dilate(reach);
                let read = pixels(read, window.scale_factor(), f32::floor, f32::ceil);
                covers.borrow_mut().read.push(read);
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0()
    }

    /// The field as this window can show it.
    pub(super) fn ground(&self, window: &Window, cx: &App) -> Ground {
        let Some(field) = self.field(window, cx) else {
            return Ground::Bare;
        };
        let fills = match window.window_decorations() {
            Decorations::Server => true,
            Decorations::Client { tiling } => tiling == Tiling::tiled(),
        };
        match fills && !self.wallpaper.is_picture() {
            true => Ground::Around(field),
            false => Ground::Whole(field.reach(self.look.ui.wallpaper.blur)),
        }
    }

    /// How many steps the field has taken since the window opened, and how far it is into the next, at `fps` a second.
    pub(super) fn steps(&self, fps: f32) -> f64 {
        self.born.elapsed().as_secs_f64() * f64::from(fps)
    }

    /// The field in strips around this frame's covers: each strip is the whole field, cut to it.
    pub(super) fn strips(&self, field: CustomMaterial) -> impl IntoElement + use<> {
        let (laid, painted) = (self.covers.clone(), self.covers.clone());
        canvas(
            // Laid out before the sheets, which then say where they are.
            move |_, _, _| {
                let mut covers = laid.borrow_mut();
                covers.solid.clear();
                covers.read.clear();
            },
            move |area, _, window, _| {
                // A mask grows to whole device pixels: from a quarter of one inside, it ends on the strip's own.
                let inside = px(0.25 / window.scale_factor());
                let covers = painted.borrow();
                let hidden: Vec<_> = (covers.solid.iter())
                    .flat_map(|sheet| around(*sheet, &covers.read))
                    .collect();
                for strip in around(area, &hidden) {
                    let mask = ContentMask::rect(strip.dilate(-inside));
                    window.with_content_mask(Some(mask), |window| {
                        window.paint_backdrop(
                            area,
                            Corners::default(),
                            CornerShape::default(),
                            field.into(),
                        )
                    });
                }
            },
        )
        .absolute()
        .inset_0()
    }

    /// The field's material, from the theme and where the body, the sheets and the pill landed; `None` while its
    /// shader is not registered.
    fn field(&self, window: &Window, cx: &App) -> Option<CustomMaterial> {
        let (r, light, ui) = (&self.look.roles, self.look.light, &self.look.ui);
        let b = &ui.backdrop;
        let unit = window.scale_factor().round().max(1.);
        let seen = self.seen.get();
        let bar_h = f32::from(cx.theme().layout.scaffold.title_bar_height);
        let (ox, oy) = (seen[SEEN_BODY][0], seen[SEEN_BODY][1] - bar_h);
        let local = |s: usize| {
            let [x, y, w, h] = seen[s];
            if w > 0. {
                [x - ox, y - oy, w, h]
            } else {
                [-1e4, -1e4, 0., 0.]
            }
        };
        let side = |[l, d]: [f32; 2]| if light { l } else { d };
        let light_vignette = [side(b.glow), side(b.vignette)];
        // Read here once, not by the shader for each strip: two strips painted on either side of a step would differ.
        let time = match b.fps > 0. {
            true => self.steps(b.fps).floor() as f32 / b.fps,
            false => 0.,
        };
        self.frame_shader.map(|id| {
            let top_colour = r.frame;
            let bottom = mix(r.frame, r.ground, b.bottom);
            let [t0, t1, t2, _] = rgba(top_colour);
            let [b0, b1, b2, _] = rgba(bottom);
            CustomMaterial::new(id, hsla(top_colour))
                .param(0, [t0, t1, t2, unit])
                .param(1, [b0, b1, b2, 1. / b.size.max(1.)])
                .param(2, [light_vignette[0], light_vignette[1], time, b.drift])
                // One ink, one grid (the owner's portfolio): dots in the theme's accent, glyphs in its ink.
                .param(
                    3,
                    tone(mix(top_colour, r.accent, b.dot_tone), b.dot_strength),
                )
                .param(4, tone(r.ink, b.glyph_strength))
                .param(5, [b.dots, b.glyphs, ui.pane.radius, b.shadow])
                .param(6, local(SEEN_SHEET))
                .param(7, local(SEEN_PILL))
        })
    }

    /// The wallpaper lies under it all, on the frame colour (where a contained picture leaves room); the frame's
    /// shader reads it as its ground. Pictures dropped on the frame (not on a pane) become the wallpaper.
    pub(super) fn picture(&self, window: &Window) -> Option<Div> {
        let frame_on_show = self.film.as_ref().and_then(|(_, f)| f.clone());
        match &self.wallpaper {
            wallpaper::Shown::Picture(file, px_size) | wallpaper::Shown::Film(_, file, px_size) => {
                let area = window.viewport_size();
                let places = wallpaper::place(
                    &self.look.ui.wallpaper,
                    *px_size,
                    area,
                    window.scale_factor(),
                );
                let file: std::sync::Arc<std::path::Path> = file.as_path().into();
                Some(
                    div()
                        .absolute()
                        .size_full()
                        .bg(hsla(self.look.roles.frame))
                        .children(places.into_iter().map(move |b| {
                            let source: ImageSource = match &frame_on_show {
                                Some(f) => f.clone().into(),
                                None => file.clone().into(),
                            };
                            img(source)
                                .absolute()
                                .left(b.origin.x)
                                .top(b.origin.y)
                                .w(b.size.width)
                                .h(b.size.height)
                        })),
                )
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use parallax::gpui::{Point, size};

    fn rect([x, y, w, h]: [f32; 4]) -> Bounds<Pixels> {
        Bounds::new(point(px(x), px(y)), size(px(w), px(h)))
    }

    /// Every pixel of the frame is under a sheet or in one strip, never both and never two strips.
    #[test]
    fn strips_fill_what_the_sheets_leave() {
        let area = rect([0., 0., 40., 30.]);
        for (name, holes, strips) in [
            ("no sheet", vec![], 1),
            ("one in the middle", vec![[5., 5., 20., 10.]], 4),
            ("one flush in a corner", vec![[0., 0., 20., 10.]], 2),
            ("one over it all", vec![[-5., -5., 60., 60.]], 0),
            ("one outside", vec![[50., 5., 10., 10.]], 1),
            ("an empty one", vec![[5., 5., 0., 10.]], 1),
            ("one inside out", vec![[5., 5., -9., 10.]], 1),
            (
                "two side by side",
                vec![[2., 2., 10., 20.], [14., 2., 10., 20.]],
                5,
            ),
            (
                "two that cross",
                vec![[2., 6., 30., 10.], [8., 2., 10., 20.]],
                8,
            ),
            ("the same twice", vec![[5., 5., 20., 10.]; 2], 4),
        ] {
            let holes: Vec<_> = holes.into_iter().map(rect).collect();
            let got = around(area, &holes);
            assert_eq!(got.len(), strips, "{name}: {got:?}");
            for (x, y) in (0..40).flat_map(|x| (0..30).map(move |y| (x, y))) {
                let at: Point<Pixels> = point(px(x as f32 + 0.5), px(y as f32 + 0.5));
                let of = |all: &[Bounds<Pixels>]| all.iter().filter(|b| b.contains(&at)).count();
                let want = usize::from(of(&holes) == 0);
                assert_eq!(of(&got), want, "{name} at {x},{y}");
            }
        }
    }

    /// Solid parts stay inside the sheet, clear of its corners, on whole device pixels at every scale.
    #[test]
    fn solid_parts_keep_clear_of_the_corners() {
        for (scale, sheet) in [
            (1., [8., 40., 600., 400.]),
            (1.25, [8.3, 40.7, 611.1, 402.9]),
            (2., [8.25, 40., 300.5, 77.25]),
        ] {
            let sheet = rect(sheet);
            let parts = solid(sheet, px(16.), scale);
            for part in parts {
                assert!(!part.is_empty() && part.is_contained_within(&sheet));
                for n in [part.left(), part.top(), part.right(), part.bottom()] {
                    let n = f32::from(n) * scale;
                    assert!((n - n.round()).abs() < 1e-3, "{n} at {scale}");
                }
            }
            for corner in [
                sheet.origin,
                sheet.top_right(),
                sheet.bottom_right(),
                sheet.bottom_left(),
            ] {
                let nearest = parts.map(|p| {
                    let [dx, dy] = [corner.x, corner.y].map(f32::from);
                    let x = (f32::from(p.left()) - dx).max(dx - f32::from(p.right()));
                    let y = (f32::from(p.top()) - dy).max(dy - f32::from(p.bottom()));
                    x.max(y)
                });
                assert!(nearest.iter().all(|n| *n >= 32.), "{nearest:?}");
            }
        }
    }
}
