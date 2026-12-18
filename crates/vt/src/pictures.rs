//! Pictures in the other protocols, iTerm2's (`OSC 1337 ; File=…`) and Sixel (`DCS … q … ST`), turned into Kitty
//! graphics commands, so libghostty places, scrolls and keeps them as it does Kitty's own.

use base64::Engine as _;

/// The most a Kitty command chunk carries (the protocol's own limit).
const CHUNK: usize = 4096;

/// Picture bounds, checked before any decode or expansion: 16M pixels is 4096×4096, already far past a
/// terminal cell's need, and keeps the RGBA + base64 transient under ~150 MB.
const MAX_PIXELS: usize = 1 << 24;
const MAX_DIM: usize = 16_384;

/// A Kitty command that shows `rgba` (`w`×`h`) at the cursor, over `cells` (columns, rows) when given, and moves
/// the cursor past it, as a picture printed in the text does.
pub fn kitty(w: u32, h: u32, rgba: &[u8], cells: (Option<u32>, Option<u32>)) -> Vec<u8> {
    let data = base64::engine::general_purpose::STANDARD.encode(rgba);
    let size = [("c", cells.0), ("r", cells.1)]
        .iter()
        .filter_map(|(k, v)| v.map(|v| format!(",{k}={v}")))
        .collect::<String>();
    let chunks: Vec<&[u8]> = data.as_bytes().chunks(CHUNK).collect();
    let mut out = Vec::with_capacity(data.len() + chunks.len() * 16 + 64);
    for (i, chunk) in chunks.iter().enumerate() {
        let more = u8::from(i + 1 < chunks.len());
        let head = if i == 0 {
            format!("a=T,f=32,s={w},v={h}{size},q=2,m={more}")
        } else {
            format!("m={more}")
        };
        out.extend_from_slice(b"\x1b_G");
        out.extend_from_slice(head.as_bytes());
        out.push(b';');
        out.extend_from_slice(chunk);
        out.extend_from_slice(b"\x1b\\");
    }
    out
}

/// iTerm2's inline file (`name=…;width=…;height=…;inline=1:<base64>`, after `File=`): the Kitty command that shows
/// it, or `None` when it isn't an inline picture we can read. Sizes in cells (`10`) are kept; `auto`, pixels and
/// percentages leave the picture its own size.
pub fn iterm(body: &[u8]) -> Option<Vec<u8>> {
    let split = body.iter().position(|&b| b == b':')?;
    let (args, data) = (
        std::str::from_utf8(&body[..split]).ok()?,
        &body[split + 1..],
    );
    let arg = |k: &str| {
        args.split(';')
            .filter_map(|kv| kv.split_once('='))
            .find(|(key, _)| *key == k)
            .map(|(_, v)| v)
    };
    if arg("inline") != Some("1") {
        return None;
    }
    let cells = |k: &str| arg(k).and_then(|v| v.parse::<u32>().ok());
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data)
        .ok()?;
    // Dimensions first: a small compressed file can declare gigapixels, and decoding it before
    // checking would materialise the whole RGBA just to reject it.
    let reader = || {
        image::ImageReader::new(std::io::Cursor::new(&bytes))
            .with_guessed_format()
            .ok()
    };
    let (dw, dh) = reader()?.into_dimensions().ok()?;
    if dw as usize > MAX_DIM || dh as usize > MAX_DIM || dw as usize * dh as usize > MAX_PIXELS {
        return None;
    }
    let rgba = reader()?.decode().ok()?.into_rgba8();
    let (w, h) = rgba.dimensions();
    Some(kitty(
        w,
        h,
        rgba.as_raw(),
        (cells("width"), cells("height")),
    ))
}

/// The VT340's 16 colours, Sixel's palette before a program sets its own (percent RGB).
const VT340: [[u8; 3]; 16] = [
    [0, 0, 0],
    [20, 20, 80],
    [80, 13, 13],
    [20, 80, 20],
    [80, 20, 80],
    [20, 80, 80],
    [80, 80, 20],
    [53, 53, 53],
    [26, 26, 26],
    [33, 33, 60],
    [60, 26, 26],
    [33, 60, 33],
    [60, 33, 60],
    [33, 60, 60],
    [60, 60, 33],
    [80, 80, 80],
];

/// A Sixel picture's data (what follows `q`) as (width, height, RGBA). Pixels never drawn stay see-through.
pub fn sixel(data: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let pct = |v: u32| (v.min(100) * 255 / 100) as u8;
    let mut palette: Vec<[u8; 3]> = VT340
        .iter()
        .map(|c| {
            [
                pct(u32::from(c[0])),
                pct(u32::from(c[1])),
                pct(u32::from(c[2])),
            ]
        })
        .chain(std::iter::repeat_n([0, 0, 0], 256 - 16))
        .collect();
    let (mut x, mut band, mut colour, mut repeat) = (0usize, 0usize, 0usize, 1usize);
    // Compact on purpose: MAX_PIXELS of them is 128 MB, not 400.
    let mut px: Vec<(u16, u16, [u8; 3])> = Vec::new();
    let (mut w, mut h) = (0usize, 0usize);
    let mut i = 0;
    // Numbers after an introducer, `;`-separated.
    let numbers = |i: &mut usize| {
        let mut out = vec![0u32];
        while let Some(&b) = data.get(*i) {
            match b {
                b'0'..=b'9' => {
                    if let Some(last) = out.last_mut() {
                        *last = last.saturating_mul(10).saturating_add(u32::from(b - b'0'));
                    }
                }
                b';' => out.push(0),
                _ => break,
            }
            *i += 1;
        }
        out
    };
    while let Some(&b) = data.get(i) {
        i += 1;
        match b {
            b'"' => {
                let n = numbers(&mut i);
                (w, h) = (
                    w.max(n.get(2).copied().unwrap_or(0) as usize),
                    h.max(n.get(3).copied().unwrap_or(0) as usize),
                );
            }
            b'#' => {
                let n = numbers(&mut i);
                colour = n[0] as usize % 256;
                if let [_, 2, r, g, bl] = n[..] {
                    palette[colour] = [pct(r), pct(g), pct(bl)];
                }
            }
            b'!' => repeat = numbers(&mut i)[0].max(1) as usize,
            b'$' => x = 0,
            b'-' => (x, band) = (0, band + 1),
            b'?'..=b'~' => {
                // `!n` repeats are untrusted: bound the result before expanding it, or one byte
                // (`!4294967295~`) allocates billions of pixels before any later size check runs.
                if x.saturating_add(repeat) > MAX_DIM || band.saturating_mul(6) + 6 > MAX_DIM {
                    return None;
                }
                let bits = b - b'?';
                // `$` rewinds x, so repeats can paint forever inside the width and height bounds: cap what is
                // painted, overdraw included.
                if px.len() + repeat * bits.count_ones() as usize > MAX_PIXELS {
                    return None;
                }
                for dx in 0..repeat {
                    for bit in 0..6 {
                        if bits & (1 << bit) != 0 {
                            px.push((
                                u16::try_from(x + dx).ok()?,
                                u16::try_from(band * 6 + bit).ok()?,
                                palette[colour],
                            ));
                        }
                    }
                }
                x += repeat;
                w = w.max(x);
                repeat = 1;
            }
            _ => {}
        }
    }
    h = h.max(px.iter().map(|p| usize::from(p.1) + 1).max().unwrap_or(0));
    // checked: a raster header alone can claim u32::MAX × u32::MAX.
    if w == 0 || h == 0 || w.checked_mul(h).is_none_or(|px| px > MAX_PIXELS) {
        return None;
    }
    let mut rgba = vec![0u8; w * h * 4];
    for (x, y, [r, g, b]) in px
        .into_iter()
        .map(|(x, y, c)| (usize::from(x), usize::from(y), c))
        .filter(|p| p.0 < w && p.1 < h)
    {
        rgba[(y * w + x) * 4..][..4].copy_from_slice(&[r, g, b, 255]);
    }
    Some((w as u32, h as u32, rgba))
}
