//! Pictures programs draw with the Kitty graphics protocol: libghostty keeps the images and works out where each
//! placement goes; we draw them over the grid at their cells, cropped as asked, and play their animations.

use parallax::gpui::{
    AnyElement, Image, ImageFormat, IntoElement, ObjectFit, Pixels, Styled, StyledImage, img, px,
};
use seesaw_vt::{Picture, Term};
use std::collections::HashMap;
use std::sync::Arc;

/// Images made for drawing, by (image, its generation, the part shown). A new generation (an animation frame,
/// new pixels) makes a new one; ones no longer on screen are dropped at each draw.
pub type Cache = HashMap<(u32, u64, (u32, u32, u32, u32)), Arc<Image>>;

/// The pictures on screen, over cells of `cell` (as drawn). `cache` keeps what was made for earlier frames.
pub fn draw(
    term: &mut Term,
    cache: &mut Cache,
    (cell_w, cell_h): (Pixels, Pixels),
) -> Vec<AnyElement> {
    let pictures = term.pictures().unwrap_or_default();
    // Placements are in the terminal's pixels (the cell size it was given); the grid may draw cells larger.
    let (cols, rows) = term.size();
    let g = term.ghostty();
    let unit = |px: Option<u32>, n: u16, drawn: Pixels| {
        let cell = px.unwrap_or(0) as f32 / f32::from(n.max(1));
        if cell > 0. {
            f32::from(drawn) / cell
        } else {
            1.
        }
    };
    let (sx, sy) = (
        unit(g.width_px().ok(), cols, cell_w),
        unit(g.height_px().ok(), rows, cell_h),
    );
    let mut kept = Cache::new();
    let out = pictures
        .iter()
        .filter_map(|p: &Picture| {
            let key = (p.id, p.generation, p.crop);
            let image = match cache.remove(&key) {
                Some(i) => i,
                None => {
                    let (w, h, rgba) = term.picture_rgba(p.id, p.crop)?;
                    Arc::new(Image::from_bytes(ImageFormat::Bmp, bmp(w, h, &rgba)))
                }
            };
            kept.insert(key, image.clone());
            let x = p.col as f32 * f32::from(cell_w) + p.offset.0 as f32 * sx;
            let y = p.row as f32 * f32::from(cell_h) + p.offset.1 as f32 * sy;
            Some(
                img(image)
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(p.size.0 as f32 * sx))
                    .h(px(p.size.1 as f32 * sy))
                    .object_fit(ObjectFit::Fill)
                    .into_any_element(),
            )
        })
        .collect();
    *cache = kept;
    out
}

/// RGBA rows as a BMP (version 4 header, top-down, channel masks in RGBA byte order, alpha kept): the simplest
/// image GPUI decodes without a copy per pixel.
fn bmp(w: u32, h: u32, rgba: &[u8]) -> Vec<u8> {
    const HEAD: u32 = 14 + 108;
    let size = HEAD + rgba.len() as u32;
    let mut out = Vec::with_capacity(size as usize);
    let le = |out: &mut Vec<u8>, v: u32| out.extend_from_slice(&v.to_le_bytes());
    out.extend_from_slice(b"BM");
    le(&mut out, size);
    le(&mut out, 0);
    le(&mut out, HEAD);
    le(&mut out, 108);
    le(&mut out, w);
    out.extend_from_slice(&(-(h as i32)).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    le(&mut out, 3); // BI_BITFIELDS
    le(&mut out, rgba.len() as u32);
    for v in [
        2835,
        2835,
        0,
        0,
        0xFF,
        0xFF00,
        0xFF_0000,
        0xFF00_0000,
        0x7352_4742,
    ] {
        le(&mut out, v);
    }
    out.extend_from_slice(&[0; 48]); // colour space end points and gamma, unused with sRGB
    out.extend_from_slice(rgba);
    out
}
