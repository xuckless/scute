//! Glyphs we draw ourselves instead of the font, on whole device pixels, so they fill the cell edge to edge and meet
//! the cells beside them with no seam at any scale: box drawing, blocks, shades, quadrants, sextants, braille,
//! Powerline and Powerline Extra, and the corner triangles. Ported from Ghostty's `src/font/sprite/draw/*.zig` (MIT,
//! Mitchell Hashimoto and Ghostty contributors; see NOTICE): the same glyph set and line rules, as tables.

use crate::metrics::Metrics;
use parallax::gpui::{Hsla, PathBuilder, Pixels, Point, Window, fill, point, px, size};

/// U+2500..U+257F as arms: up, right, down, left; `l` light, `h` heavy, `d` double, `.` none (made from the
/// characters' Unicode names). Dashes, arcs and diagonals are `....` and drawn by `SPECIAL`.
const LINES: &str = concat!(
    ".l.l.h.hl.l.h.h..................................ll..hl..lh..hh.",
    "..ll..lh..hl..hhll..lh..hl..hh..l..ll..hh..lh..hlll.lhl.hll.llh.",
    "hlh.hhl.lhh.hhh.l.lll.lhh.lll.hlh.hlh.lhl.hhh.hh.lll.llh.hll.hlh",
    ".lhl.lhh.hhl.hhhll.lll.hlh.llh.hhl.lhl.hhh.lhh.hlllllllhlhlllhlh",
    "hlllllhlhlhlhllhhhllllhhlhhlhhlhlhhhhlhhhhhlhhhh................",
    ".d.dd.d..dl..ld..dd...ld..dl..ddld..dl..dd..l..dd..ld..dldl.dld.",
    "ddd.l.ldd.dld.dd.dld.ldl.dddld.ddl.ldd.dldlddldldddd............",
    "...................ll....l....l....hh....h....h..h.ll.h..l.hh.l.",
);

/// U+2580..U+2595 as a rectangle in eighths of the cell (x0, y0, x1, y1) and its opacity (the shades).
const BLOCKS: [(u8, u8, u8, u8, f32); 22] = [
    (0, 0, 8, 4, 1.),
    (0, 7, 8, 8, 1.),
    (0, 6, 8, 8, 1.),
    (0, 5, 8, 8, 1.),
    (0, 4, 8, 8, 1.),
    (0, 3, 8, 8, 1.),
    (0, 2, 8, 8, 1.),
    (0, 1, 8, 8, 1.),
    (0, 0, 8, 8, 1.),
    (0, 0, 7, 8, 1.),
    (0, 0, 6, 8, 1.),
    (0, 0, 5, 8, 1.),
    (0, 0, 4, 8, 1.),
    (0, 0, 3, 8, 1.),
    (0, 0, 2, 8, 1.),
    (0, 0, 1, 8, 1.),
    (4, 0, 8, 8, 1.),
    (0, 0, 8, 8, 0.25),
    (0, 0, 8, 8, 0.5),
    (0, 0, 8, 8, 0.75),
    (0, 0, 8, 1, 1.),
    (7, 0, 8, 8, 1.),
];

/// U+2596..U+259F: which quarters are filled (1 top left, 2 top right, 4 bottom left, 8 bottom right).
const QUADRANTS: [u8; 10] = [4, 8, 1, 13, 9, 7, 11, 2, 6, 14];

/// The Powerline and Powerline Extra separators, and the corner triangles: polygons in fractions of the cell.
const POLYGONS: &[(char, &[(f32, f32)], bool)] = &[
    ('\u{E0B0}', &[(0., 0.), (1., 0.5), (0., 1.)], true),
    ('\u{E0B1}', &[(0., 0.), (1., 0.5), (0., 1.)], false),
    ('\u{E0B2}', &[(1., 0.), (0., 0.5), (1., 1.)], true),
    ('\u{E0B3}', &[(1., 0.), (0., 0.5), (1., 1.)], false),
    ('\u{E0B8}', &[(0., 0.), (1., 1.), (0., 1.)], true),
    ('\u{E0B9}', &[(0., 0.), (1., 1.)], false),
    ('\u{E0BA}', &[(1., 0.), (1., 1.), (0., 1.)], true),
    ('\u{E0BB}', &[(1., 0.), (0., 1.)], false),
    ('\u{E0BC}', &[(0., 0.), (1., 0.), (0., 1.)], true),
    ('\u{E0BD}', &[(1., 0.), (0., 1.)], false),
    ('\u{E0BE}', &[(0., 0.), (1., 0.), (1., 1.)], true),
    ('\u{E0BF}', &[(0., 0.), (1., 1.)], false),
    ('\u{25E2}', &[(1., 0.), (1., 1.), (0., 1.)], true),
    ('\u{25E3}', &[(0., 0.), (1., 1.), (0., 1.)], true),
    ('\u{25E4}', &[(0., 0.), (1., 0.), (0., 1.)], true),
    ('\u{25E5}', &[(0., 0.), (1., 0.), (1., 1.)], true),
    ('\u{2571}', &[(1., 0.), (0., 1.)], false),
    ('\u{2572}', &[(0., 0.), (1., 1.)], false),
];

/// What one of our glyphs is.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Sprite {
    /// Arms from the centre to the edges, weights 0 none, 1 light, 2 heavy, 3 double: up, right, down, left.
    Lines([u8; 4]),
    /// `n` dashes, heavy or light, across or down.
    Dash {
        n: i32,
        heavy: bool,
        down: bool,
    },
    /// A rounded corner joining the two arms (x, y): +1 right or down, -1 left or up.
    Arc(i32, i32),
    Polygon(&'static [(f32, f32)], bool),
    /// ╳: both diagonals.
    Cross,
    /// A rectangle in eighths with an opacity.
    Block(u8, u8, u8, u8, f32),
    /// A `cols` × `rows` grid of parts, `mask` the filled ones (row by row from the top left).
    Parts {
        cols: u8,
        rows: u8,
        mask: u8,
    },
    /// Braille's eight dots.
    Braille(u8),
    /// A Powerline half disc, facing right or left, filled or as a line.
    Round {
        right: bool,
        filled: bool,
    },
}

/// The sprite for `ch`, if we draw it.
fn sprite(ch: char) -> Option<Sprite> {
    let c = ch as u32;
    // Most cells are text: out before any table is looked at.
    if !matches!(c, 0x2500..=0x28FF | 0xE0B0..=0xE0BF | 0x1FB00..=0x1FB3B) {
        return None;
    }
    let weight = |b: u8| match b {
        b'l' => 1,
        b'h' => 2,
        b'd' => 3,
        _ => 0,
    };
    // Dashes: (code, dashes, heavy, down).
    const DASHES: [(u32, i32, bool, bool); 12] = [
        (0x2504, 3, false, false),
        (0x2505, 3, true, false),
        (0x2506, 3, false, true),
        (0x2507, 3, true, true),
        (0x2508, 4, false, false),
        (0x2509, 4, true, false),
        (0x250A, 4, false, true),
        (0x250B, 4, true, true),
        (0x254C, 2, false, false),
        (0x254D, 2, true, false),
        (0x254E, 2, false, true),
        (0x254F, 2, true, true),
    ];
    const ARCS: [(u32, i32, i32); 4] = [
        (0x256D, 1, 1),
        (0x256E, -1, 1),
        (0x256F, -1, -1),
        (0x2570, 1, -1),
    ];
    const ROUNDS: [(u32, bool, bool); 4] = [
        (0xE0B4, true, true),
        (0xE0B5, true, false),
        (0xE0B6, false, true),
        (0xE0B7, false, false),
    ];
    if let Some((_, n, heavy, down)) = DASHES.iter().find(|d| d.0 == c) {
        return Some(Sprite::Dash {
            n: *n,
            heavy: *heavy,
            down: *down,
        });
    }
    if let Some((_, x, y)) = ARCS.iter().find(|a| a.0 == c) {
        return Some(Sprite::Arc(*x, *y));
    }
    if let Some((_, right, filled)) = ROUNDS.iter().find(|r| r.0 == c) {
        return Some(Sprite::Round {
            right: *right,
            filled: *filled,
        });
    }
    if let Some((_, points, filled)) = POLYGONS.iter().find(|p| p.0 == ch) {
        return Some(Sprite::Polygon(points, *filled));
    }
    match c {
        0x2573 => Some(Sprite::Cross),
        0x2500..=0x257F => {
            let i = (c as usize - 0x2500) * 4;
            let arms = LINES.as_bytes().get(i..i + 4)?;
            let arms = [
                weight(arms[0]),
                weight(arms[1]),
                weight(arms[2]),
                weight(arms[3]),
            ];
            (arms != [0; 4]).then_some(Sprite::Lines(arms))
        }
        0x2580..=0x2595 => {
            let (x0, y0, x1, y1, a) = BLOCKS[c as usize - 0x2580];
            Some(Sprite::Block(x0, y0, x1, y1, a))
        }
        0x2596..=0x259F => {
            let q = QUADRANTS[c as usize - 0x2596];
            Some(Sprite::Parts {
                cols: 2,
                rows: 2,
                mask: q,
            })
        }
        // Sextants count up through every pattern but the two halves (▌ ▐) and the empty and full ones.
        0x1FB00..=0x1FB3B => {
            let mut m = (c - 0x1FB00 + 1) as u8;
            m += u8::from(m >= 21);
            m += u8::from(m >= 42);
            Some(Sprite::Parts {
                cols: 2,
                rows: 3,
                mask: m,
            })
        }
        0x2800..=0x28FF => Some(Sprite::Braille((c - 0x2800) as u8)),
        _ => None,
    }
}

/// Whether we draw `ch` ourselves.
pub fn ours(ch: char) -> bool {
    sprite(ch).is_some()
}

/// One axis of a box-drawing glyph: rectangles (from, to along; from, to across), in device px, for the arms
/// `along` (before, after the centre) against the arms `across` (each side). `n` is the cell along, `m` across.
fn arms(along: [u8; 2], across: [u8; 2], n: i32, m: i32, t: i32) -> Vec<[i32; 4]> {
    let k = |w: u8| [0, t, 2 * t, 3 * t][usize::from(w)];
    let line = |w: u8, len: i32| (len - k(w)) / 2;
    let (lo, hi) = across
        .iter()
        .filter(|w| **w > 0)
        .map(|w| (line(*w, n), line(*w, n) + k(*w)))
        .reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)))
        .unwrap_or((line(1, n), line(1, n) + t));
    let double = line(3, n);
    // Where an arm stops against the lines across: (before ends, after starts).
    let inner = (double + t, double + 2 * t);
    let outer = (double + 3 * t, double);
    let through = (hi, lo);
    let mut out = Vec::new();
    for (i, w) in along.iter().enumerate().filter(|(_, w)| **w > 0) {
        let other = along[1 - i];
        let span = |(end, start): (i32, i32)| if i == 0 { (0, end) } else { (start, n) };
        if *w == 3 {
            for (j, side) in across.iter().enumerate() {
                let stop = if *side == 3 {
                    inner
                } else if across[1 - j] == 3 {
                    outer
                } else {
                    through
                };
                let (a0, a1) = span(stop);
                let c0 = line(3, m) + 2 * t * j as i32;
                out.push([a0, a1, c0, c0 + t]);
            }
        } else {
            let stop = if across == [3, 3] && other == 0 {
                inner
            } else if across.contains(&3) && across.contains(&0) {
                outer
            } else {
                through
            };
            let (a0, a1) = span(stop);
            out.push([a0, a1, line(*w, m), line(*w, m) + k(*w)]);
        }
    }
    out
}

/// Draws `ch` in the cell whose top-left corner is `o` (on a device pixel) when it is one of ours; false when the
/// font should.
pub fn draw(ch: char, o: Point<Pixels>, m: &Metrics, colour: Hsla, window: &mut Window) -> bool {
    let Some(shape) = sprite(ch) else {
        return false;
    };
    let (w, h, t) = (m.w as i32, m.h as i32, m.stroke as i32);
    let s = m.scale;
    let at = |x: f32, y: f32| point(o.x + px(x / s), o.y + px(y / s));
    let rect = |window: &mut Window, x0: i32, y0: i32, x1: i32, y1: i32, colour: Hsla| {
        if x1 > x0 && y1 > y0 {
            window.paint_quad(fill(
                parallax::gpui::Bounds::new(
                    at(x0 as f32, y0 as f32),
                    size(px((x1 - x0) as f32 / s), px((y1 - y0) as f32 / s)),
                ),
                colour,
            ));
        }
    };
    let eighth = |v: u8, len: i32| (f32::from(v) * len as f32 / 8.).round() as i32;
    let stroke = |window: &mut Window, path: PathBuilder| match path.build() {
        Ok(path) => window.paint_path(path, colour),
        Err(e) => log::warn!("sprite {ch:?}: {e:?}"),
    };
    let line_width = px(t as f32 / s);
    match shape {
        Sprite::Lines([up, right, down, left]) => {
            for [x0, x1, y0, y1] in arms([left, right], [up, down], w, h, t) {
                rect(window, x0, y0, x1, y1, colour);
            }
            for [y0, y1, x0, x1] in arms([up, down], [left, right], h, w, t) {
                rect(window, x0, y0, x1, y1, colour);
            }
        }
        Sprite::Dash { n, heavy, down } => {
            let k = if heavy { 2 * t } else { t };
            let len = if down { h } else { w };
            let gap = ((len as f32 / n as f32) * 0.4).round().max(1.) as i32;
            for i in 0..n {
                // Half a gap at each end, so dashes keep their rhythm across cells.
                let a0 = i * len / n + gap / 2;
                let a1 = (i + 1) * len / n - (gap - gap / 2);
                if down {
                    rect(window, (w - k) / 2, a0, (w - k) / 2 + k, a1, colour);
                } else {
                    rect(window, a0, (h - k) / 2, a1, (h - k) / 2 + k, colour);
                }
            }
        }
        Sprite::Arc(sx, sy) => {
            // From the edge an arm points at, through a quarter circle, to the other arm's edge.
            let (cx, cy) = (
                ((w - t) / 2) as f32 + t as f32 / 2.,
                ((h - t) / 2) as f32 + t as f32 / 2.,
            );
            let r = (w.min(h) as f32 / 2.).min(cx.min(cy));
            let kappa = (std::f32::consts::SQRT_2 - 1.) * 4. / 3.;
            let (dx, dy) = (sx as f32, sy as f32);
            let edge_x = if sx > 0 { w as f32 } else { 0. };
            let edge_y = if sy > 0 { h as f32 } else { 0. };
            let mut path = PathBuilder::stroke(line_width);
            path.move_to(at(edge_x, cy));
            path.line_to(at(cx + dx * r, cy));
            path.cubic_bezier_to(
                at(cx, cy + dy * r),
                at(cx + dx * r * (1. - kappa), cy),
                at(cx, cy + dy * r * (1. - kappa)),
            );
            path.line_to(at(cx, edge_y));
            stroke(window, path);
        }
        Sprite::Polygon(points, filled) => {
            let mut path = if filled {
                PathBuilder::fill()
            } else {
                PathBuilder::stroke(line_width)
            };
            let points: Vec<_> = points
                .iter()
                .map(|(x, y)| at(x * w as f32, y * h as f32))
                .collect();
            path.add_polygon(&points, filled);
            stroke(window, path);
        }
        Sprite::Cross => {
            for (a, b) in [((0., 0.), (1., 1.)), ((1., 0.), (0., 1.))] {
                let mut path = PathBuilder::stroke(line_width);
                path.add_polygon(
                    &[
                        at(a.0 * w as f32, a.1 * h as f32),
                        at(b.0 * w as f32, b.1 * h as f32),
                    ],
                    false,
                );
                stroke(window, path);
            }
        }
        Sprite::Block(x0, y0, x1, y1, a) => rect(
            window,
            eighth(x0, w),
            eighth(y0, h),
            eighth(x1, w),
            eighth(y1, h),
            Hsla {
                a: colour.a * a,
                ..colour
            },
        ),
        Sprite::Parts { cols, rows, mask } => {
            let edge =
                |i: u8, n: u8, len: i32| (f32::from(i) * len as f32 / f32::from(n)).round() as i32;
            for part in (0..cols * rows).filter(|p| mask & (1 << p) != 0) {
                let (c, r) = (part % cols, part / cols);
                rect(
                    window,
                    edge(c, cols, w),
                    edge(r, rows, h),
                    edge(c + 1, cols, w),
                    edge(r + 1, rows, h),
                    colour,
                );
            }
        }
        Sprite::Braille(bits) => {
            // Dots 1-3 and 7 down the left, 4-6 and 8 down the right.
            const DOTS: [(i32, i32); 8] = [
                (0, 0),
                (0, 1),
                (0, 2),
                (1, 0),
                (1, 1),
                (1, 2),
                (0, 3),
                (1, 3),
            ];
            let d = (w / 4).max(1);
            for (i, (c, r)) in DOTS
                .iter()
                .enumerate()
                .filter(|(i, _)| bits & (1 << i) != 0)
            {
                let _ = i;
                let x = (w * (2 * c + 1)) / 4 - d / 2;
                let y = (h * (2 * r + 1)) / 8 - d / 2;
                rect(window, x, y, x + d, y + d, colour);
            }
        }
        Sprite::Round { right, filled } => {
            // Two quarter arcs joined by a straight side, as Ghostty draws it, mirrored for the left-facing ones.
            let (wf, hf) = (w as f32, h as f32);
            let r = wf.min(hf / 2.);
            let k = (std::f32::consts::SQRT_2 - 1.) * 4. / 3.;
            let x = |v: f32| if right { v } else { wf - v };
            let p = |a: f32, b: f32| at(x(a), b);
            let mut path = if filled {
                PathBuilder::fill()
            } else {
                PathBuilder::stroke(line_width)
            };
            path.move_to(p(0., 0.));
            path.cubic_bezier_to(p(r, r), p(r * k, 0.), p(r, r - r * k));
            path.line_to(p(r, hf - r));
            path.cubic_bezier_to(p(0., hf), p(r, hf - r + r * k), p(r * k, hf));
            if filled {
                path.close();
            }
            stroke(window, path);
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glyphs_map_to_their_shapes() {
        for (ch, want) in [
            ('─', Some(Sprite::Lines([0, 1, 0, 1]))),
            ('┌', Some(Sprite::Lines([0, 1, 1, 0]))),
            ('╋', Some(Sprite::Lines([2, 2, 2, 2]))),
            ('╔', Some(Sprite::Lines([0, 3, 3, 0]))),
            ('╪', Some(Sprite::Lines([1, 3, 1, 3]))),
            ('╿', Some(Sprite::Lines([2, 0, 1, 0]))),
            ('╭', Some(Sprite::Arc(1, 1))),
            ('▌', Some(Sprite::Block(0, 0, 4, 8, 1.))),
            (
                '▟',
                Some(Sprite::Parts {
                    cols: 2,
                    rows: 2,
                    mask: 14,
                }),
            ),
            (
                '\u{1FB00}',
                Some(Sprite::Parts {
                    cols: 2,
                    rows: 3,
                    mask: 1,
                }),
            ),
            (
                '\u{1FB3B}',
                Some(Sprite::Parts {
                    cols: 2,
                    rows: 3,
                    mask: 62,
                }),
            ),
            (
                '\u{1FB14}',
                Some(Sprite::Parts {
                    cols: 2,
                    rows: 3,
                    mask: 22,
                }),
            ),
            ('a', None),
        ] {
            assert_eq!(sprite(ch), want, "{ch}");
        }
        // Every box-drawing character is ours.
        assert!((0x2500..=0x257F).all(|c| char::from_u32(c).is_some_and(ours)));
    }

    #[test]
    fn lines_meet_at_the_centre_and_the_edges() {
        // ┼ light in a 10 × 25 cell, 1 px lines: arms cover the cell edge to edge, through the same pixel column.
        let across = arms([1, 1], [1, 1], 10, 25, 1);
        assert_eq!(across, vec![[0, 5, 12, 13], [4, 10, 12, 13]]);
        // ╔: the outer stroke runs to the far vertical, the inner one stops at the near one.
        let corner = arms([0, 3], [0, 3], 10, 25, 1);
        assert_eq!(corner, vec![[3, 10, 11, 12], [5, 10, 13, 14]]);
    }
}
