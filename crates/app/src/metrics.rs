//! A cell, in whole device pixels: one size shared by layout (`fit`), the pointer, inlays and painting, so they can't
//! disagree. Ported in spirit from Ghostty's `src/font/Metrics.zig` (MIT, Mitchell Hashimoto and Ghostty
//! contributors; see NOTICE): the baseline centres the face in the row, lines sit on whole pixels.

use scute_config::Type;

/// What the font says, in logical px at the size drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Face {
    pub advance: f32,
    pub ascent: f32,
    /// Below the baseline, positive.
    pub descent: f32,
    pub x_height: f32,
}

/// A cell and the lines in it, in device px from the cell's top-left corner.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Metrics {
    /// Device px per logical px.
    pub scale: f32,
    /// The font size, logical px.
    pub size: f32,
    pub w: u32,
    pub h: u32,
    /// From the cell's top to the baseline.
    pub baseline: i32,
    /// Underline, strike and box-drawing light line thickness.
    pub stroke: u32,
    /// The top of the underline, and of the strike.
    pub underline: i32,
    pub strike: i32,
    /// How far a glyph sits in from its cell's left edge: half of what the cell has over the advance.
    pub pad: i32,
}

impl Metrics {
    /// The cell for this face and type at `zoom`, on a screen of `scale` device px per logical px.
    pub fn new(face: Face, t: &Type, zoom: f32, scale: f32) -> Metrics {
        let d = |v: f32| v * scale;
        let w = d(face.advance + t.letter * zoom).round().max(1.) as u32;
        let h = d(t.row * zoom).round().max(1.) as u32;
        let (ascent, descent) = (d(face.ascent), d(face.descent));
        // Ghostty's rule: the face's own height centred in the row, its baseline on a whole pixel.
        let from_bottom = ((h as f32 - (ascent + descent)) / 2. + descent).round();
        let baseline = h as i32 - from_bottom as i32 + d(t.baseline * zoom).round() as i32;
        // Without the font's own thickness, Ghostty's estimate: 15 % of the x height.
        let stroke = if t.stroke > 0. {
            t.stroke.round()
        } else {
            (0.15 * d(face.x_height)).round()
        }
        .max(1.) as u32;
        let s = stroke as f32;
        Metrics {
            scale,
            size: t.size * zoom,
            pad: ((w as f32 - d(face.advance)) / 2.).round() as i32,
            w,
            h,
            baseline,
            stroke,
            // One thickness below the baseline; the strike centred on the x height.
            underline: (baseline as f32 + s).round().min(h as f32 - s) as i32,
            strike: (baseline as f32 - (d(face.x_height) + s) / 2.).round() as i32,
        }
    }

    /// A cell's size in logical px.
    pub fn cell(&self) -> (f32, f32) {
        (self.w as f32 / self.scale, self.h as f32 / self.scale)
    }

    /// How many whole cells fit in `width` × `height` logical px (at least 2 × 1).
    pub fn fit(&self, width: f32, height: f32) -> (u16, u16) {
        let (w, h) = self.cell();
        (
            (width / w).floor().max(2.) as u16,
            (height / h).floor().max(1.) as u16,
        )
    }

    /// The cell under a point, in logical px from the grid's corner, kept inside `grid`.
    pub fn at(&self, x: f32, y: f32, grid: (u16, u16)) -> (u16, u16) {
        let (w, h) = self.cell();
        let clamp = |v: f32, n: u16| (v.max(0.).floor() as u16).min(n.saturating_sub(1));
        (clamp(x / w, grid.0), clamp(y / h, grid.1))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kind(row: f32) -> Type {
        Type {
            mono: String::new(),
            mono_fallbacks: Vec::new(),
            text: String::new(),
            round: String::new(),
            chrome: 13.,
            size: 13.,
            row,
            weight: 400.,
            bold: 700.,
            letter: 0.,
            baseline: 0.,
            ligatures: false,
            features: Vec::new(),
            faint: 0.6,
            contrast: 1.,
            stroke: 0.,
        }
    }

    /// Geist Mono at 13 px: advance 7.8, ascent 12.35, descent 3.64, x height 6.82 (approximately).
    const GEIST: Face = Face {
        advance: 7.8,
        ascent: 12.35,
        descent: 3.64,
        x_height: 6.82,
    };

    #[test]
    fn cells_are_whole_device_pixels_at_every_scale() {
        // (scale, cell w, cell h, baseline) in device px.
        for (scale, w, h, base) in [
            (1., 8, 20, 14),
            (1.25, 10, 25, 18),
            (1.5, 12, 30, 22),
            (2., 16, 40, 29),
        ] {
            let m = Metrics::new(GEIST, &kind(20.), 1., scale);
            assert_eq!((m.scale, m.w, m.h, m.baseline), (scale, w, h, base));
            assert!(m.underline + m.stroke as i32 <= m.h as i32);
            assert!(m.strike < m.baseline);
        }
    }

    #[test]
    fn fit_and_pointer_agree() {
        let m = Metrics::new(GEIST, &kind(20.), 1., 1.25);
        let grid = m.fit(805., 403.);
        assert_eq!(grid, (100, 20));
        let (w, h) = m.cell();
        assert_eq!(m.at(w * 99.5, h * 3.5, grid), (99, 3));
        // Past the last whole cell (the leftover strip) still finds the last cell.
        assert_eq!(m.at(804., 402., grid), (99, 19));
        assert_eq!(m.at(-3., -3., grid), (0, 0));
    }

    #[test]
    fn letter_spacing_and_baseline_offset_stay_whole() {
        let mut t = kind(20.);
        (t.letter, t.baseline, t.stroke) = (0.5, 1., 2.);
        let m = Metrics::new(GEIST, &t, 1., 1.25);
        assert_eq!((m.w, m.baseline, m.stroke), (10, 19, 2));
    }
}
