//! The window's frame: the field (shaders/frame.wgsl) under everything, and the wallpaper under it. The field's shader
//! is most of what a frame of ours costs the GPU, so it is painted only where no solid sheet covers it; and a step of
//! the field draws the frame alone: the bar and the body over it are views of their own (`Part`), kept as they were.

use super::Scute;
use super::view::{SEEN_BODY, SEEN_PILL, SEEN_SHEET, rgba, tone};
use crate::look::hsla;
use crate::wallpaper;
use parallax::gpui::{
    AnyElement, App, AppContext, Bounds, ContentMask, Context, CornerShape, Corners,
    CustomMaterial, Decorations, Div, Entity, EntityId, ImageSource, IntoElement, ParentElement,
    Pixels, Render, Styled, Subscription, Tiling, WeakEntity, Window, canvas, div, img, point, px,
    size,
};
use parallax::prelude::*;
use scute_config::{Field, RAMPS, mix};
use std::collections::HashSet;

/// A part of the window with a view of its own, drawn again only when the window's state says so (`Scute` notifies) or
/// something in it does.
pub(super) struct Part {
    app: WeakEntity<Scute>,
    draw: fn(&mut Scute, &mut Window, &mut Context<Scute>) -> AnyElement,
    _told: Subscription,
}

impl Part {
    pub(super) fn new(
        draw: fn(&mut Scute, &mut Window, &mut Context<Scute>) -> AnyElement,
        cx: &mut Context<Scute>,
    ) -> Entity<Part> {
        let app = cx.entity();
        cx.new(|cx| Part {
            app: app.downgrade(),
            draw,
            _told: cx.observe(&app, |_, _, cx| cx.notify()),
        })
    }
}

impl Render for Part {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let draw = self.draw;
        self.app
            .update(cx, |app, cx| draw(app, window, cx))
            .unwrap_or_else(|_| div().into_any_element())
    }
}

/// The field where it is painted in strips. A step of it (and a film's next frame) notifies this view, so the window is
/// drawn again without its `Part`s.
pub(super) struct Frame(pub(super) WeakEntity<Scute>);

impl Render for Frame {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let strips = self
            .0
            .read_with(cx, |app, cx| match app.ground(window, cx) {
                Ground::Bare | Ground::Whole(_) => None,
                Ground::Around(field) => Some(app.strips(field, None, window, cx)),
                Ground::Beside { field, sheet } => Some(app.strips(field, Some(sheet), window, cx)),
            });
        // Painted by the window's own measures: it takes no room, wherever it is laid in.
        div().absolute().size_0().children(strips.ok().flatten())
    }
}

/// Where in the window something is: each `Part` says what covers the field in it, and says it anew when it is drawn.
#[derive(Clone, Copy)]
pub(super) enum In {
    Bar,
    Body,
}

/// What shows of the field through a sheet at full strength.
#[derive(Clone, Copy)]
pub(super) enum Shows {
    /// All of it: the sheet is dimmed, or about to be.
    Field,
    /// Its blur, under a see-through pane's frost.
    Blur,
    Nothing,
}

/// What hides the field. Sheets are laid out before anything is painted, so the field knows where they are in the very
/// frame it is painted in: a sheet that glides, opens or closes never leaves a hole behind.
#[derive(Default)]
pub(super) struct Covers {
    /// By `In`.
    parts: [Laid; 2],
    /// The views whose sheets were last painted at full strength: one coming into focus is see-through until its fade
    /// ends.
    full: HashSet<EntityId>,
}

/// What one part of the window laid over the field, window px.
#[derive(Default)]
struct Laid {
    /// The parts of its sheets nothing shows through.
    solid: Vec<Bounds<Pixels>>,
    /// The parts of its sheets only a blur shows through.
    frosted: Vec<Bounds<Pixels>>,
    /// What its glass on the field reads of it: more than its own bounds, some of it under a sheet.
    read: Vec<Bounds<Pixels>>,
}

/// How the field gets on screen.
pub(super) enum Ground {
    /// Its shader isn't registered: the frame shows nothing of ours.
    Bare,
    /// By the Scaffold, whole, as its own ground: over a blurred wallpaper each strip would blur the ones painted
    /// before it into its picture, and in a see-through floating window two paintings can't meet without a seam.
    Whole(CustomMaterial),
    /// Right under the Scaffold, in strips around the `Covers`.
    Around(CustomMaterial),
    /// In a floating window, whose shadow the Scaffold casts inside its edge too, under the field: by the Scaffold
    /// beside the sheets, and over that, in `sheet` (window px), in strips.
    Beside {
        field: CustomMaterial,
        sheet: Bounds<Pixels>,
    },
}

/// What the shader works out, as its first param says it; above 0, only what a blur keeps (`Scute::tile`).
const ALL: f32 = 0.;
pub(super) const BESIDE_SHEET: f32 = -1.;

/// Where the Scaffold paints the frame: the window, less the room it leaves for the shadow on each side that floats.
fn frame_area(window: &Window, cx: &App) -> Bounds<Pixels> {
    let inset = cx.theme().layout.scaffold.window_inset;
    let tiling = match window.window_decorations() {
        Decorations::Server => Tiling::tiled(),
        Decorations::Client { tiling } => tiling,
    };
    let room = |tiled: bool| if tiled { px(0.) } else { inset };
    let size = window.viewport_size();
    Bounds::from_corners(
        point(room(tiling.left), room(tiling.top)),
        point(
            size.width - room(tiling.right),
            size.height - room(tiling.bottom),
        ),
    )
}

/// `field`, working out `what`.
pub(super) fn only(mut field: CustomMaterial, what: f32) -> CustomMaterial {
    field.params[0][3] = what;
    field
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

/// The parts of a sheet nothing shows sharp through: all of it but the squares its round corners are in (a continuous
/// corner starts within twice its radius), as two rects that cross, each one px inside the sheet, whose own edge is
/// antialiased.
fn inner(sheet: Bounds<Pixels>, radius: Pixels, scale: f32) -> [Bounds<Pixels>; 2] {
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
    /// Starts what `part` lays over the field anew: its first child, laid out before the rest of it.
    pub(super) fn uncover(&self, part: In) -> impl IntoElement + use<> {
        let covers = self.covers.clone();
        canvas(
            move |_, _, _| covers.borrow_mut().parts[part as usize] = Laid::default(),
            |_, _, _, _| {},
        )
        .absolute()
        .size_0()
    }

    /// Says what shows of the field through the sheet this is laid in, view `id`'s, in the body.
    pub(super) fn covers(&self, id: EntityId, shows: Shows) -> impl IntoElement + use<> {
        let (laid, painted) = (self.covers.clone(), self.covers.clone());
        let radius = px(self.look.ui.pane.radius);
        canvas(
            move |sheet, window, _| {
                let covers = &mut *laid.borrow_mut();
                if !covers.full.contains(&id) {
                    return;
                }
                let Laid { solid, frosted, .. } = &mut covers.parts[In::Body as usize];
                let sheet = sheet.intersect(&window.content_mask().bounds);
                let parts = inner(sheet, radius, window.scale_factor());
                match shows {
                    Shows::Nothing => solid.extend(parts),
                    Shows::Blur => frosted.extend(parts),
                    Shows::Field => {}
                }
            },
            move |_, _, window, _| {
                let full = &mut painted.borrow_mut().full;
                let changed = match window.element_opacity() < 1. {
                    true => full.remove(&id),
                    false => full.insert(id),
                };
                // Laid out again as it is now: nothing else may draw its part for a long time.
                if changed {
                    window.refresh();
                }
            },
        )
        .absolute()
        .inset_0()
    }

    /// Says that what this is laid in holds glass on the field, which reads the field that far around it.
    pub(super) fn glass(&self, part: In) -> impl IntoElement + use<> {
        let (covers, reach) = (self.covers.clone(), px(self.look.milk(0.).reach()));
        canvas(
            move |glass, window, _| {
                let read = glass.dilate(reach);
                let read = pixels(read, window.scale_factor(), f32::floor, f32::ceil);
                covers.borrow_mut().parts[part as usize].read.push(read);
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0()
    }

    /// The field as this window can show it.
    pub(super) fn ground(&self, window: &Window, cx: &App) -> Ground {
        let Some(field) = self.field(cx) else {
            return Ground::Bare;
        };
        let blur = match self.wallpaper.is_picture() {
            true => self.look.ui.wallpaper.blur,
            false => 0.,
        };
        let floats = match window.window_decorations() {
            Decorations::Server => false,
            Decorations::Client { tiling } => tiling != Tiling::tiled(),
        };
        match (floats, blur > 0.) {
            (_, true) => Ground::Whole(field.reach(blur)),
            (false, false) => Ground::Around(field),
            (true, false) if self.look.ui.window.opacity < 1. => Ground::Whole(field),
            (true, false) => {
                let area = frame_area(window, cx);
                // The shader's own sum, on the same numbers: the sheet's whole device pixels.
                let [x, y, w, h] = field.params[6].map(px);
                let sheet = Bounds::new(point(x, y), size(w, h));
                let sheet = pixels(sheet, window.scale_factor(), f32::ceil, f32::floor);
                Ground::Beside {
                    field,
                    sheet: sheet + area.origin,
                }
            }
        }
    }

    /// How many steps the field has taken since the window opened, and how far it is into the next, at `fps` a second.
    pub(super) fn steps(&self, fps: f32) -> f64 {
        self.born.elapsed().as_secs_f64() * f64::from(fps)
    }

    /// The device px across which a pane's frost can't tell the field's pixels apart (its blur averages blocks this big
    /// and bigger), so the shader works out a quarter of each block and has it count for all. 1 is every pixel: where
    /// a block is too small to save anything, or a tone four times as strong would clip.
    fn tile(&self, scale: f32) -> f32 {
        const LEAST: f32 = 8.;
        let (ui, b) = (&self.look.ui, &self.look.ui.backdrop);
        let [cell_w, cell_h] = b.shader.cell;
        let ramp = RAMPS[Field::new(b.seed, &b.field).ramp];
        let ink = ramp.map(u32::count_ones).into_iter().max().unwrap_or(0) as f32;
        let glyphs = b.glyph_strength * ink / (cell_w * cell_h);
        let strongest = glyphs.max(b.dot_strength * b.shader.coverage);
        // The finest level GPUI's blur reads, as its shaders work it out.
        let tile = ((ui.frost.blur * scale).log2() - 0.9).floor().exp2();
        match tile >= LEAST && strongest * 4. <= 1. {
            true => tile,
            false => 1.,
        }
    }

    /// The field in strips around this frame's covers, all over the window or in `sheet` alone: each strip is the
    /// whole field, cut to it.
    fn strips(
        &self,
        field: CustomMaterial,
        sheet: Option<Bounds<Pixels>>,
        window: &Window,
        cx: &App,
    ) -> impl IntoElement + use<> {
        let covers = self.covers.clone();
        let (frame, scale) = (frame_area(window, cx), window.scale_factor());
        let blurred = only(field, self.tile(scale));
        canvas(
            |_, _, _| {},
            move |_, _, window, _| {
                let covers = covers.borrow();
                let all = |of: fn(&Laid) -> &Vec<Bounds<Pixels>>| -> Vec<_> {
                    covers.parts.iter().flat_map(of).copied().collect()
                };
                let read = all(|p| &p.read);
                let solid = (all(|p| &p.solid).into_iter()).flat_map(|s| around(s, &read));
                let solid: Vec<_> = solid.collect();
                // The two rects of a sheet cross: the second is cut around the first.
                let frosted = (all(|p| &p.frosted).into_iter()).fold(Vec::new(), |mut done, s| {
                    done.extend(around(s, &done));
                    done
                });
                let rest = around(sheet.unwrap_or(frame), &[solid, frosted.clone()].concat());
                // A mask grows to whole device pixels: from a quarter of one inside, it ends on the strip's own.
                let inside = px(0.25 / scale);
                for (field, strips) in [(field, rest), (blurred, frosted)] {
                    for strip in strips {
                        let mask = ContentMask::rect(strip.dilate(-inside));
                        window.with_content_mask(Some(mask), |window| {
                            window.paint_backdrop(
                                frame,
                                Corners::default(),
                                CornerShape::default(),
                                field.into(),
                            )
                        });
                    }
                }
            },
        )
        .absolute()
        .size_0()
    }

    /// The field's material, from the theme and where the body, the sheets and the pill landed; `None` while its
    /// shader is not registered.
    fn field(&self, cx: &App) -> Option<CustomMaterial> {
        let (r, light, ui) = (&self.look.roles, self.look.light, &self.look.ui);
        let b = &ui.backdrop;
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
        self.frame_shader.map(|id| {
            let top_colour = r.frame;
            let bottom = mix(r.frame, r.ground, b.bottom);
            let [t0, t1, t2, _] = rgba(top_colour);
            let [b0, b1, b2, _] = rgba(bottom);
            CustomMaterial::new(id, hsla(top_colour))
                .param(0, [t0, t1, t2, ALL])
                .param(1, [b0, b1, b2, 1. / b.size.max(1.)])
                .param(
                    2,
                    [light_vignette[0], light_vignette[1], self.time, b.drift],
                )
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
        let frame_on_show = self.film.as_ref().and_then(|f| f.on_show.clone());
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
            let parts = inner(sheet, px(16.), scale);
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
