//! One frame of the grid, painted: cell grounds, the selection, the cursor, the history thumb, then the text.

use crate::look::{Look, hsla, vt};
use parallax::gpui::{
    App, Bounds, CornerShape, Corners, FontStyle, FontWeight, Hsla, PathBuilder, Pixels, Point,
    Size, StrikethroughStyle, TextAlign, TextRun, UnderlineStyle, Window, fill, point, px, size,
};
use seesaw_vt::{CursorShape, Frame};

/// `ui.json` `prompt.caret` → the shape a program's block cursor is drawn as.
const CARETS: &[(&str, CursorShape)] = &[
    ("bar", CursorShape::Bar),
    ("block", CursorShape::Block),
    ("underline", CursorShape::Underline),
];

/// How a Powerline glyph fills its cell. Drawn by us, not the font, so it fills the cell edge to edge and meets the
/// segment beside it (a font's glyph is shrunk to fit and leaves a stub).
enum Sprite {
    /// A filled polygon, in fractions of the cell.
    Fill(&'static [(f32, f32)]),
    /// A one-pixel line through these points.
    Line(&'static [(f32, f32)]),
    /// A half disc bulging right (or left), filled or as a line: radius the smaller of the width and half the height.
    Round { right: bool, filled: bool },
}

/// Ported from Ghostty's `src/font/sprite/draw/powerline.zig` (MIT, Mitchell Hashimoto and Ghostty contributors; see
/// NOTICE): the geometric Powerline and Powerline Extra glyphs. Add a row to draw another.
const SPRITES: &[(char, Sprite)] = &[
    ('\u{E0B0}', Sprite::Fill(&[(0., 0.), (1., 0.5), (0., 1.)])),
    ('\u{E0B1}', Sprite::Line(&[(0., 0.), (1., 0.5), (0., 1.)])),
    ('\u{E0B2}', Sprite::Fill(&[(1., 0.), (0., 0.5), (1., 1.)])),
    ('\u{E0B3}', Sprite::Line(&[(1., 0.), (0., 0.5), (1., 1.)])),
    (
        '\u{E0B4}',
        Sprite::Round {
            right: true,
            filled: true,
        },
    ),
    (
        '\u{E0B5}',
        Sprite::Round {
            right: true,
            filled: false,
        },
    ),
    (
        '\u{E0B6}',
        Sprite::Round {
            right: false,
            filled: true,
        },
    ),
    (
        '\u{E0B7}',
        Sprite::Round {
            right: false,
            filled: false,
        },
    ),
    ('\u{E0B8}', Sprite::Fill(&[(0., 0.), (1., 1.), (0., 1.)])),
    ('\u{E0B9}', Sprite::Line(&[(0., 0.), (1., 1.)])),
    ('\u{E0BA}', Sprite::Fill(&[(1., 0.), (1., 1.), (0., 1.)])),
    ('\u{E0BB}', Sprite::Line(&[(1., 0.), (0., 1.)])),
    ('\u{E0BC}', Sprite::Fill(&[(0., 0.), (1., 0.), (0., 1.)])),
    ('\u{E0BD}', Sprite::Line(&[(1., 0.), (0., 1.)])),
    ('\u{E0BE}', Sprite::Fill(&[(0., 0.), (1., 0.), (1., 1.)])),
    ('\u{E0BF}', Sprite::Line(&[(0., 0.), (1., 1.)])),
];

/// Draws `ch` in the cell at `o` when it is one of ours; false when the font should.
fn sprite(
    ch: char,
    o: Point<Pixels>,
    cell: Size<Pixels>,
    colour: Hsla,
    window: &mut Window,
) -> bool {
    let Some((_, shape)) = SPRITES.iter().find(|(c, _)| *c == ch) else {
        return false;
    };
    let (w, h) = (f32::from(cell.width), f32::from(cell.height));
    let at = |(x, y): (f32, f32)| point(o.x + px(x * w), o.y + px(y * h));
    let line = px(1. / window.scale_factor()).max(px(1.));
    let mut path = match shape {
        Sprite::Fill(_) | Sprite::Round { filled: true, .. } => PathBuilder::fill(),
        Sprite::Line(_) | Sprite::Round { filled: false, .. } => PathBuilder::stroke(line),
    };
    match shape {
        Sprite::Fill(points) => {
            path.add_polygon(&points.iter().map(|p| at(*p)).collect::<Vec<_>>(), true)
        }
        Sprite::Line(points) => {
            path.add_polygon(&points.iter().map(|p| at(*p)).collect::<Vec<_>>(), false)
        }
        Sprite::Round { right, filled } => {
            // Two quarter arcs joined by a straight side, as Ghostty draws it, mirrored for the left-facing ones.
            let r = w.min(h / 2.);
            let k = (std::f32::consts::SQRT_2 - 1.) * 4. / 3.;
            let x = |v: f32| if *right { v } else { w - v };
            let p = |a: f32, b: f32| point(o.x + px(x(a)), o.y + px(b));
            path.move_to(p(0., 0.));
            path.cubic_bezier_to(p(r, r), p(r * k, 0.), p(r, r - r * k));
            path.line_to(p(r, h - r));
            path.cubic_bezier_to(p(0., h), p(r, h - r + r * k), p(r * k, h));
            if *filled {
                path.close();
            }
        }
    }
    match path.build() {
        Ok(path) => window.paint_path(path, colour),
        Err(e) => log::warn!("sprite {ch:?}: {e:?}"),
    }
    true
}

/// Draw one frame: backgrounds, the selection, the cursor, then text. Every character sits at its own cell, so text
/// can't drift off the grid (Ghostty places glyphs the same way).
#[allow(clippy::too_many_arguments)]
pub fn paint(
    frame: &Frame,
    look: &Look,
    bounds: Bounds<Pixels>,
    font_size: Pixels,
    focused: bool,
    cursor_at: Option<(f32, f32)>,
    span: (u64, u64, u64),
    lift: Pixels,
    window: &mut Window,
    cx: &mut App,
) {
    let default_fg = vt(frame.fg);
    let scale = window.scale_factor();
    let origin = point(
        px((f32::from(bounds.origin.x) * scale).round() / scale),
        px(((f32::from(bounds.origin.y) - f32::from(lift)) * scale).round() / scale),
    );
    // The grid covers the sheet edge to edge: each cell takes its share of it (fit stretched the grid to match).
    // Scrolled by pixels, the rows stand `lift` higher and the row after the screen's own (`frame.below`) shows.
    let rows = (frame.rows.len() - usize::from(frame.below)).max(1);
    let cell_w = (bounds.right() - origin.x) / f32::from(frame.cols.max(1));
    let line = (bounds.bottom() - origin.y - lift) / rows as f32;
    // The sheet's round corners are the terminal's too (ui.json `pane.radius`); under the pane header only the bottom two.
    let r = px(look.ui.pane.radius);
    let top = if look.ui.pane.header { px(0.) } else { r };
    let round = |cell: Bounds<Pixels>, colour: Hsla| {
        let edge = |a: Pixels, b: Pixels| (a - b).abs() < px(0.5);
        let (left, right) = (
            edge(cell.left(), bounds.left()),
            edge(cell.right(), bounds.right()),
        );
        let (up, down) = (
            edge(cell.top(), bounds.top()),
            edge(cell.bottom(), bounds.bottom()),
        );
        let pick = |on: bool, radius: Pixels| if on { radius } else { px(0.) };
        let mut q = fill(cell, colour);
        q.corner_radii = Corners {
            top_left: pick(left && up, top),
            top_right: pick(right && up, top),
            bottom_left: pick(left && down, r),
            bottom_right: pick(right && down, r),
        };
        q.corner_shape = CornerShape::Continuous;
        q
    };
    // The whole sheet in the terminal's own ground first (a program may change it, OSC 11), as see-through as
    // `pane.opacity` (the sheet under it is frost then, shell.rs); cells with a colour of their own stay solid.
    window.paint_quad(round(bounds, vt(frame.bg).opacity(look.ui.pane.opacity)));
    let at = |col: u16, row: usize| {
        point(
            origin.x + cell_w * f32::from(col),
            origin.y + line * row as f32,
        )
    };
    for (y, runs) in frame.rows.iter().enumerate() {
        for run in runs {
            // Inverse paints the text colour behind the cell.
            let bg = if run.look.inverse {
                Some(run.look.fg.map(vt).unwrap_or(default_fg))
            } else {
                run.look.bg.map(vt)
            };
            if let Some(bg) = bg {
                let cell = Bounds::new(at(run.col, y), size(cell_w * f32::from(run.cols), line));
                window.paint_quad(round(cell, bg));
            }
        }
    }
    // The selection, over the cell colours and under the text.
    for (y, cols) in frame.selected.iter().enumerate() {
        if let Some((from, to)) = cols {
            window.paint_quad(fill(
                Bounds::new(
                    at(*from, y),
                    size(cell_w * f32::from(to.saturating_sub(*from) + 1), line),
                ),
                hsla(look.roles.select),
            ));
        }
    }
    let snap = |v: f32| px((v * scale).round() / scale);
    if let (Some(c), Some((gx, gy))) = (frame.cursor, cursor_at) {
        let colour: Hsla = frame
            .cursor_color
            .map(vt)
            .unwrap_or(hsla(look.roles.accent));
        let o = point(
            snap(f32::from(origin.x) + gx * f32::from(cell_w)),
            snap(f32::from(origin.y) + gy * f32::from(line)),
        );
        let hair = px(1. / scale);
        let bar = px((2. * scale).round() / scale);
        let soft = px(2.);
        // A program's block becomes our caret (`prompt.caret`): a thin insert, as a text editor's. A program that
        // asks for a bar or an underline gets it.
        let shape = match (focused, c.shape) {
            (false, _) => CursorShape::Hollow,
            (true, CursorShape::Block) => CARETS
                .iter()
                .find(|(name, _)| *name == look.ui.prompt.caret)
                .map_or(CursorShape::Bar, |(_, shape)| *shape),
            (true, shape) => shape,
        };
        let quad = |b: Bounds<Pixels>| fill(b, colour).corner_radii(soft);
        match shape {
            CursorShape::Block => {
                // A soft glow first, then the block: the cursor reads as lit, not stamped.
                window.paint_drop_shadows(
                    Bounds::new(o, size(cell_w, line)),
                    soft.into(),
                    parallax::gpui::CornerShape::Continuous,
                    &[parallax::gpui::BoxShadow {
                        color: Hsla { a: 0.35, ..colour },
                        offset: point(px(0.), px(0.)),
                        blur_radius: px(10.),
                        spread_radius: px(0.),
                        inset: false,
                    }],
                );
                window.paint_quad(quad(Bounds::new(o, size(cell_w, line))));
            }
            CursorShape::Bar => window.paint_quad(quad(Bounds::new(o, size(bar, line)))),
            CursorShape::Underline => window.paint_quad(quad(Bounds::new(
                point(o.x, o.y + line - bar),
                size(cell_w, bar),
            ))),
            CursorShape::Hollow => window.paint_quad(
                fill(
                    Bounds::new(o, size(cell_w, line)),
                    parallax::gpui::transparent_black(),
                )
                .corner_radii(soft)
                .border_widths(hair)
                .border_color(colour),
            ),
        }
    }
    // The history thumb, only while you are looking back.
    let (offset, shown, total) = span;
    if total > shown && offset + shown < total {
        let h = f32::from(bounds.size.height);
        let len = (h * shown as f32 / total as f32).max(24.);
        let top = (h - len) * offset as f32 / (total - shown) as f32;
        let w = px(3.);
        window.paint_quad(
            fill(
                Bounds::new(
                    point(bounds.right() - w - px(2.), bounds.top() + px(top)),
                    size(w, px(len)),
                ),
                Hsla {
                    a: 0.28,
                    ..hsla(look.roles.ink)
                },
            )
            .corner_radii(w / 2.),
        );
    }
    for (y, runs) in frame.rows.iter().enumerate() {
        for run in runs {
            if run.look.invisible || run.text.trim().is_empty() {
                continue;
            }
            let mut fg = run.look.fg.map(vt).unwrap_or(default_fg);
            if run.look.inverse {
                fg = run.look.bg.map(vt).unwrap_or(vt(frame.bg));
            }
            if run.look.faint {
                fg.a *= 0.6;
            }
            let on_cursor = frame
                .cursor
                .filter(|c| focused && c.shape == CursorShape::Block && usize::from(c.row) == y)
                // Ink flips to the cursor's colour only once the glide has landed on this cell.
                .filter(|c| {
                    cursor_at.is_some_and(|(x, cy)| x == f32::from(c.col) && cy == f32::from(c.row))
                });
            let font = look.mono(
                if run.look.bold {
                    FontWeight::BOLD
                } else {
                    FontWeight::NORMAL
                },
                if run.look.italic {
                    FontStyle::Italic
                } else {
                    FontStyle::Normal
                },
            );
            let style = |text: &str, colour: Hsla| TextRun {
                len: text.len(),
                font: font.clone(),
                color: colour,
                background_color: None,
                underline: run.look.underline.then_some(UnderlineStyle {
                    thickness: px(1.),
                    color: Some(colour),
                    wavy: false,
                }),
                strikethrough: run.look.strike.then_some(StrikethroughStyle {
                    thickness: px(1.),
                    color: Some(colour),
                }),
            };
            // One piece per cell, at the cell's own column: a run of one-character cells splits by character; a cell
            // holding a cluster (a combining mark, an emoji sequence) is a run of its own and stays whole.
            let pieces: Vec<(u16, String)> = if run.text.chars().count() == usize::from(run.cols) {
                run.text
                    .chars()
                    .enumerate()
                    .filter(|(_, ch)| *ch != ' ' || run.look.underline || run.look.strike)
                    .map(|(i, ch)| (run.col + i as u16, ch.to_string()))
                    .collect()
            } else {
                vec![(run.col, run.text.clone())]
            };
            for (col, text) in pieces {
                let under_cursor =
                    on_cursor.filter(|c| c.col >= col && c.col < col + text.chars().count() as u16);
                let colour = if under_cursor.is_some() && text.chars().count() == 1 {
                    hsla(look.roles.on_accent)
                } else {
                    fg
                };
                let mut chars = text.chars();
                if let (Some(ch), None) = (chars.next(), chars.next())
                    && sprite(ch, at(col, y), size(cell_w, line), colour, window)
                {
                    continue;
                }
                let shaped = window.text_system().shape_line(
                    text.clone().into(),
                    font_size,
                    &[style(&text, colour)],
                    None,
                );
                if let Err(e) = shaped.paint(at(col, y), line, TextAlign::Left, None, window, cx) {
                    log::warn!("paint: {e:?}");
                }
            }
        }
    }
}
