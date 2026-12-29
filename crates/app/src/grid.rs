//! One frame of the grid, painted: cell grounds, the selection, the cursor, the history thumb, then the text and its
//! lines. Every cell is a whole number of device pixels (`Metrics`), every glyph sits on its own cell's pixel grid
//! and on a whole-pixel baseline, so text can't drift or smear at any scale (Ghostty's renderer does the same).
//! A row is shaped as one line (GPUI caches it while the row doesn't change), then each glyph is placed by its cell.

use crate::look::{Look, hsla, vt};
use crate::metrics::Metrics;
use parallax::gpui::{
    App, Bounds, ContentMask, CornerShape, Corners, DecorationRun, Hsla, LineLayout, PathBuilder,
    Pixels, Rgba, ShapedGlyph, ShapedRun, TextAlign, TextRun, Window, fill, point, px, size,
};
use scute_vt::{CursorShape, Frame, Line, Run};

/// `ui.json` `prompt.caret` → the shape a program's block cursor is drawn as.
const CARETS: &[(&str, CursorShape)] = &[
    ("bar", CursorShape::Bar),
    ("block", CursorShape::Block),
    ("underline", CursorShape::Underline),
];

/// WCAG relative luminance.
fn luminance(c: Hsla) -> f32 {
    let c = Rgba::from(c);
    let lin = |v: f32| {
        if v <= 0.040_45 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin(c.r) + 0.7152 * lin(c.g) + 0.0722 * lin(c.b)
}

/// WCAG contrast ratio of two colours (1 to 21).
fn contrast(a: Hsla, b: Hsla) -> f32 {
    let (x, y) = (luminance(a), luminance(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

/// `fg`, moved toward black or white (whichever stands further from the ground) until it stands `min` apart from `bg`, as
/// Ghostty's `minimum-contrast`.
fn readable(fg: Hsla, bg: Hsla, min: f32) -> Hsla {
    if min <= 1. || contrast(fg, bg) >= min {
        return fg;
    }
    let end = |l| contrast(Hsla { l, ..fg }, bg);
    let toward = if end(0.) > end(1.) { 0. } else { 1. };
    let (mut lo, mut hi) = (0f32, 1f32);
    for _ in 0..12 {
        let mid = (lo + hi) / 2.;
        let l = fg.l + (toward - fg.l) * mid;
        if contrast(Hsla { l, ..fg }, bg) >= min {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    Hsla {
        l: fg.l + (toward - fg.l) * hi,
        ..fg
    }
}

/// Draw one frame. `cursor_at` is where the cursor is (gliding between cells), `None` while it blinks off;
/// `blink_on` is the blink's half (`prompt.blink`) that shows blinking text (SGR 5).
#[allow(clippy::too_many_arguments)]
pub fn paint(
    frame: &Frame,
    look: &Look,
    bounds: Bounds<Pixels>,
    m: &Metrics,
    focused: bool,
    cursor_at: Option<(f32, f32)>,
    blink_on: bool,
    span: (u64, u64, u64),
    lift: Pixels,
    window: &mut Window,
    cx: &mut App,
) {
    let started = std::time::Instant::now();
    let t = &look.ui.kind;
    // Hidden text (SGR 8), and blinking text in the blink's off half.
    let hidden = |run: &Run| run.look.invisible || (run.look.blink && !blink_on);
    let default_fg = vt(frame.fg);
    let default_bg = vt(frame.bg);
    let s = m.scale;
    let (w, h) = (m.w as f32, m.h as f32);
    // Device px → logical, from the grid's corner (itself on a device pixel).
    let ox = (f32::from(bounds.origin.x) * s).round();
    // Scrolled by pixels, the rows stand `lift` higher and the row after the screen's own (`frame.below`) shows.
    let oy = ((f32::from(bounds.origin.y) - f32::from(lift)) * s).round();
    let at = |x: f32, y: f32| point(px((ox + x) / s), px((oy + y) / s));
    let (right, bottom) = (
        f32::from(bounds.right()) * s - ox,
        f32::from(bounds.bottom()) * s - oy,
    );
    let rows = frame.rows.len();
    // A cell's box; the last column reaches the sheet's edge, and so does a full-screen program's last row (Ghostty's
    // `window-padding-color = extend`), so a program covers the sheet edge to edge while every cell stays whole pixels.
    // The shell's last row is only text that got there: a prompt's colours end with their row.
    let cells = |col: u16, cols: u16, row: usize| {
        let x0 = f32::from(col) * w;
        let y0 = row as f32 * h;
        let x1 = if col + cols >= frame.cols {
            right
        } else {
            f32::from(col + cols) * w
        };
        let y1 = match frame.alternate && row + 1 >= rows {
            true => bottom,
            false => y0 + h,
        };
        Bounds::new(at(x0, y0), size(px((x1 - x0) / s), px((y1 - y0) / s)))
    };
    let rect = |window: &mut Window, x0: f32, y0: f32, x1: f32, y1: f32, colour: Hsla| {
        window.paint_quad(fill(
            Bounds::new(at(x0, y0), size(px((x1 - x0) / s), px((y1 - y0) / s))),
            colour,
        ));
    };
    // The sheet's round corners are the terminal's too (ui.json `pane.radius`); under the pane header only the bottom two.
    let r = px(look.ui.pane.radius);
    let top = if look.ui.pane.header { px(0.) } else { r };
    // The whole sheet's shape in one colour, shown only inside `cell`: a cell at a corner is cut by the sheet's own
    // curve. Rounding the cell's own quad can't do it: a quad narrower than the radius (one cell of its own colour in
    // the corner) rounds by half its width at most, and the corner came out square.
    let ground = |window: &mut Window, cell: Bounds<Pixels>, colour: Hsla| {
        let mut sheet = fill(bounds, colour);
        sheet.corner_radii = Corners {
            top_left: top,
            top_right: top,
            bottom_left: r,
            bottom_right: r,
        };
        sheet.corner_shape = CornerShape::Continuous;
        // Only a cell that reaches into a corner needs the cut; the rest are plain boxes.
        let side = cell.left() < bounds.left() + r || cell.right() > bounds.right() - r;
        let low = cell.bottom() > bounds.bottom() - r;
        let high = cell.top() < bounds.top() + top;
        match side && (low || high) {
            true => {
                let mask = ContentMask::rect(cell);
                window.with_content_mask(Some(mask), |window| window.paint_quad(sheet));
            }
            false => window.paint_quad(fill(cell, colour)),
        }
    };
    // What a run looks like: its ink, and its ground if it has its own.
    let colours = |run: &Run| {
        let (fg, bg) = (
            run.look.fg.map(vt).unwrap_or(default_fg),
            run.look.bg.map(vt),
        );
        let (mut ink, ground) = if run.look.inverse {
            (bg.unwrap_or(default_bg), Some(fg))
        } else {
            (fg, bg)
        };
        if run.look.faint {
            ink.a *= t.faint;
        }
        (
            readable(ink, ground.unwrap_or(default_bg), t.contrast),
            ground,
        )
    };

    // The whole sheet in the terminal's own ground first (a program may change it, OSC 11), as see-through as
    // `pane.opacity` (the sheet under it is frost then, shell.rs); cells with a colour of their own stay solid.
    ground(window, bounds, default_bg.opacity(look.ui.pane.opacity));
    for (y, runs) in frame.rows.iter().enumerate() {
        for run in runs {
            if let (_, Some(bg)) = colours(run) {
                ground(window, cells(run.col, run.cols, y), bg);
            }
        }
    }
    // The selection, over the cell colours and under the text.
    for (y, cols) in frame.selected.iter().enumerate() {
        if let Some((from, to)) = cols {
            ground(
                window,
                cells(*from, to.saturating_sub(*from) + 1, y),
                hsla(look.roles.select),
            );
        }
    }

    // The cursor: its shape, where it is, and the colour the glyph under a block turns.
    let c = &look.ui.cursor;
    let cursor_colour: Hsla = frame
        .cursor_color
        .map(vt)
        .unwrap_or(hsla(look.roles.accent));
    let shape = frame.cursor.map(|cursor| match (focused, cursor.shape) {
        (false, _) => CursorShape::Hollow,
        // A program's block becomes our caret (`prompt.caret`): a thin insert, as a text editor's. A program that
        // asks for a bar or an underline gets it.
        (true, CursorShape::Block) => CARETS
            .iter()
            .find(|(name, _)| *name == look.ui.prompt.caret)
            .map_or(CursorShape::Bar, |(_, shape)| *shape),
        (true, shape) => shape,
    });
    if let (Some(shape), Some((gx, gy))) = (shape, cursor_at) {
        let (x, y) = ((gx * w).round(), (gy * h).round());
        let tall = (h * c.height.clamp(0., 1.)).round().max(1.);
        let y0 = y + ((h - tall) / 2.).floor();
        let device = |v: f32| (v * s).round().max(1.);
        let soft = px(c.radius);
        let quad = |x0: f32, y0: f32, x1: f32, y1: f32| {
            fill(
                Bounds::new(at(x0, y0), size(px((x1 - x0) / s), px((y1 - y0) / s))),
                cursor_colour,
            )
            .corner_radii(soft)
        };
        match shape {
            CursorShape::Block => {
                // A soft glow first, then the block: the cursor reads as lit, not stamped.
                window.paint_drop_shadows(
                    Bounds::new(at(x, y0), size(px(w / s), px(tall / s))),
                    soft.into(),
                    CornerShape::Continuous,
                    &[parallax::gpui::BoxShadow {
                        color: Hsla {
                            a: c.glow,
                            ..cursor_colour
                        },
                        offset: point(px(0.), px(0.)),
                        blur_radius: px(c.blur),
                        spread_radius: px(0.),
                        inset: false,
                    }],
                );
                window.paint_quad(quad(x, y0, x + w, y0 + tall));
            }
            CursorShape::Bar => window.paint_quad(quad(x, y0, x + device(c.bar), y0 + tall)),
            CursorShape::Underline => {
                window.paint_quad(quad(x, y + h - device(c.underline), x + w, y + h))
            }
            CursorShape::Hollow => window.paint_quad(
                fill(
                    Bounds::new(at(x, y), size(px(w / s), px(h / s))),
                    parallax::gpui::transparent_black(),
                )
                .corner_radii(soft)
                .border_widths(px(c.hollow.round().max(1.) / s))
                .border_color(cursor_colour),
            ),
        }
    }
    // The cell whose glyph turns: a focused block, once the glide has landed on it.
    let inked = frame
        .cursor
        .filter(|_| shape == Some(CursorShape::Block))
        .filter(|cur| cursor_at == Some((f32::from(cur.col), f32::from(cur.row))));
    let ink_under = if frame.cursor_color.is_some() {
        default_bg
    } else {
        hsla(look.roles.on_accent)
    };

    // The history thumb, only while you are looking back.
    let (offset, shown, total) = span;
    if total > shown && offset + shown < total {
        let tall = f32::from(bounds.size.height);
        let len = (tall * shown as f32 / total as f32).max(24.);
        let top = (tall - len) * offset as f32 / (total - shown) as f32;
        let tw = px(3.);
        window.paint_quad(
            fill(
                Bounds::new(
                    point(bounds.right() - tw - px(2.), bounds.top() + px(top)),
                    size(tw, px(len)),
                ),
                Hsla {
                    a: 0.28,
                    ..hsla(look.roles.ink)
                },
            )
            .corner_radii(tw / 2.),
        );
    }

    // The text, a row at a time, and the lines over, under and through it.
    let sz = px(m.size);
    let stroke = m.stroke as f32;
    // The four faces, made once a frame: plain, italic, bold, bold italic.
    let fonts =
        [(false, false), (false, true), (true, false), (true, true)].map(|(b, i)| look.mono(b, i));
    let mut text = String::new();
    // Where each cell's text starts in the row's text: (byte, column, columns, run).
    let mut marks: Vec<(usize, u16, u16, usize)> = Vec::new();
    for (y, runs) in frame.rows.iter().enumerate() {
        let y0 = y as f32 * h;
        text.clear();
        marks.clear();
        let mut shaped: Vec<TextRun> = Vec::with_capacity(runs.len());
        let inks: Vec<Hsla> = runs.iter().map(|run| colours(run).0).collect();
        for (i, run) in runs.iter().enumerate() {
            let start = text.len();
            if !run.whole {
                for (n, (b, _)) in run.text.char_indices().enumerate() {
                    marks.push((start + b, run.col + n as u16, 1, i));
                }
            } else {
                marks.push((start, run.col, run.cols, i));
            }
            text.push_str(&run.text);
            shaped.push(TextRun {
                len: run.text.len(),
                font: fonts[usize::from(run.look.bold) * 2 + usize::from(run.look.italic)].clone(),
                color: inks[i],
                background_color: None,
                underline: None,
                strikethrough: None,
            });
            if hidden(run) {
                continue;
            }
            let x0 = f32::from(run.col) * w;
            let x1 = f32::from(run.col + run.cols) * w;
            let under = run.look.underline_color.map(vt).unwrap_or(inks[i]);
            let u = (m.underline as f32).min(h - stroke);
            match run.look.underline {
                Line::None => {}
                Line::Single => rect(window, x0, y0 + u, x1, y0 + u + stroke, under),
                Line::Double => {
                    let u = u.min(h - 3. * stroke);
                    rect(window, x0, y0 + u, x1, y0 + u + stroke, under);
                    let u2 = u + 2. * stroke;
                    rect(window, x0, y0 + u2, x1, y0 + u2 + stroke, under);
                }
                Line::Dotted | Line::Dashed => {
                    // Per cell: two dots a quarter cell long, or one dash over the middle 60 %.
                    let parts: &[(f32, f32)] = if run.look.underline == Line::Dotted {
                        &[(0.125, 0.375), (0.625, 0.875)]
                    } else {
                        &[(0.2, 0.8)]
                    };
                    for col in 0..run.cols {
                        let cx0 = x0 + f32::from(col) * w;
                        for (a, b) in parts {
                            let (a, b) = (cx0 + (a * w).round(), cx0 + (b * w).round());
                            rect(window, a, y0 + u, b, y0 + u + stroke, under);
                        }
                    }
                }
                Line::Curly => {
                    // One wave per cell, so it runs on unbroken across cells and runs.
                    let amp = (stroke * 1.5).max(h / 16.);
                    let mid = (y0 + u + amp / 2.).min(y0 + h - amp - stroke / 2.);
                    let mut path = PathBuilder::stroke(px(stroke / s));
                    path.move_to(at(x0, mid));
                    let q = w / 4.;
                    for col in 0..run.cols {
                        let a = x0 + f32::from(col) * w;
                        path.cubic_bezier_to(
                            at(a + 2. * q, mid),
                            at(a + q * 0.55, mid - amp),
                            at(a + q * 1.45, mid - amp),
                        );
                        path.cubic_bezier_to(
                            at(a + w, mid),
                            at(a + q * 2.55, mid + amp),
                            at(a + q * 3.45, mid + amp),
                        );
                    }
                    match path.build() {
                        Ok(p) => window.paint_path(p, under),
                        Err(e) => log::warn!("curly: {e:?}"),
                    }
                }
            }
            if run.look.strike {
                let k = y0 + m.strike as f32;
                rect(window, x0, k, x1, k + stroke, inks[i]);
            }
            if run.look.overline {
                rect(window, x0, y0, x1, y0 + stroke, inks[i]);
            }
        }
        // Our own glyphs (box drawing, blocks, Powerline...) by cell, whatever the fonts have.
        for &(start, col, _, r) in &marks {
            let ch = text[start..].chars().next().unwrap_or(' ');
            let under_cursor = inked.is_some_and(|cur| usize::from(cur.row) == y && cur.col == col);
            let ink = if under_cursor { ink_under } else { inks[r] };
            if !hidden(&runs[r]) {
                crate::sprites::draw(ch, at(f32::from(col) * w, y0), m, ink, window);
            }
        }
        if text.trim().is_empty() {
            continue;
        }
        let shaped = window
            .text_system()
            .layout_line(text.as_str(), sz, &shaped, None);
        // The shaped glyphs, each moved to its own cell (whole device pixels), without the spaces and our sprites;
        // the baseline is the row's (`Metrics`), so GPUI paints them where we say, a run at a time.
        let place = |glyph: &ShapedGlyph, font_id| {
            let i = marks.partition_point(|mark| mark.0 <= glyph.index);
            let &(start, col, cols, r) = marks.get(i.checked_sub(1)?)?;
            let ch = text[start..].chars().next()?;
            if hidden(&runs[r]) || ch == ' ' || crate::sprites::ours(ch) || glyph.is_emoji {
                return None;
            }
            // A glyph narrower or wider than its cells (a wide character, an emoji) sits centred in them.
            let pad = if cols == 1 {
                m.pad as f32
            } else {
                let advance = window
                    .text_system()
                    .advance(font_id, sz, ch)
                    .map_or(w * f32::from(cols), |a| f32::from(a.width) * s);
                ((w * f32::from(cols) - advance) / 2.).round()
            };
            Some(ShapedGlyph {
                position: point(px((f32::from(col) * w + pad) / s), glyph.position.y),
                ..glyph.clone()
            })
        };
        let placed = LineLayout {
            font_size: sz,
            width: px(f32::from(frame.cols) * w / s),
            ascent: px(m.baseline as f32 / s),
            descent: px((h - m.baseline as f32) / s),
            runs: shaped
                .runs
                .iter()
                .map(|run| ShapedRun {
                    font_id: run.font_id,
                    glyphs: run
                        .glyphs
                        .iter()
                        .filter_map(|g| place(g, run.font_id))
                        .collect(),
                })
                .collect(),
            len: text.len(),
        };
        // Each cell's ink, the cursor's cell in the colour under a block.
        let mut decorations: Vec<DecorationRun> = Vec::with_capacity(runs.len() + 2);
        for (n, &(start, col, cols, r)) in marks.iter().enumerate() {
            let end = marks.get(n + 1).map_or(text.len(), |next| next.0);
            let under_cursor = inked.is_some_and(|cur| {
                usize::from(cur.row) == y && cur.col >= col && cur.col < col + cols
            });
            let color = if under_cursor { ink_under } else { inks[r] };
            match decorations.last_mut() {
                Some(last) if last.color == color => last.len += (end - start) as u32,
                _ => decorations.push(DecorationRun {
                    len: (end - start) as u32,
                    color,
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                }),
            }
        }
        if let Err(e) = placed.paint(
            at(0., y0),
            px(h / s),
            TextAlign::Left,
            None,
            &decorations,
            window,
            cx,
        ) {
            log::warn!("row {y}: {e:?}");
        }
        // Emoji, fitted into their cells (Ghostty's constraint): no wider than the cells, no taller than the row,
        // centred both ways, on whole device pixels.
        for run in &shaped.runs {
            for glyph in run.glyphs.iter().filter(|g| g.is_emoji) {
                let i = marks.partition_point(|mark| mark.0 <= glyph.index);
                let Some(&(start, col, cols, r)) = i.checked_sub(1).and_then(|i| marks.get(i))
                else {
                    continue;
                };
                let Some(ch) = text[start..].chars().next() else {
                    continue;
                };
                if hidden(&runs[r]) {
                    continue;
                }
                let text_system = window.text_system();
                let advance = text_system
                    .advance(run.font_id, sz, ch)
                    .map_or(w, |a| f32::from(a.width) * s);
                let tall = f32::from(
                    text_system.ascent(run.font_id, sz)
                        + text_system.descent(run.font_id, sz).abs(),
                ) * s;
                let room = w * f32::from(cols);
                let fit = (room / advance).min(h / tall).min(1.);
                let size = px(m.size * fit);
                let ascent = f32::from(text_system.ascent(run.font_id, size)) * s;
                let x = f32::from(col) * w + ((room - advance * fit) / 2.).round();
                let y = y0 + ((h - tall * fit) / 2.).round() + ascent.round();
                if let Err(e) = window.paint_emoji(at(x, y), run.font_id, glyph.id, size) {
                    log::warn!("emoji: {e:?}");
                }
            }
        }
    }
    log::debug!(
        "grid: {}x{} painted in {:?}",
        frame.cols,
        rows,
        started.elapsed()
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use parallax::gpui::rgb;

    #[test]
    fn minimum_contrast_lifts_only_what_is_too_faint() {
        let (bg, grey) = (Hsla::from(rgb(0x101010)), Hsla::from(rgb(0x202020)));
        assert_eq!(readable(grey, bg, 1.), grey);
        for min in [3., 4.5, 7.] {
            let lifted = readable(grey, bg, min);
            assert!(contrast(lifted, bg) >= min - 0.01, "{min}");
            assert!(contrast(lifted, bg) < min + 0.5, "{min}");
        }
        let white = Hsla::from(rgb(0xffffff));
        assert_eq!(readable(white, bg, 4.5), white);
        // On a mid grey only black can reach the ratio, though the grey is darker than half.
        let mid = Hsla::from(rgb(0xaaaaaa));
        assert!(contrast(readable(white, mid, 4.5), mid) >= 4.49);
    }
}
