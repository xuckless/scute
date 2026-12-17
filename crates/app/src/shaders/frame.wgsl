// material prelude 1
// Seesaw's frame: a slow cloud field (domain-warped fractal noise) drawn two ways. Where it is thin it is an ordered
// dither (Bayer 8 x 8); where it is dense it turns into ASCII, a ramp of 5 x 6 pixel glyphs. Every dot and glyph pixel
// is a whole block of device pixels and the field is sampled once per block, so nothing is smeared at any scale; the
// field moves in whole steps of time, so it ticks like a display instead of blurring.
//
// params
//   0  top colour, a x origin     1  bottom colour, a y origin (where this element sits in the window, logical px, so
//                                    the frame and the sheet show one field)
//   2  x light, y vignette, z 1 / zoom (field cycles per logical px), w unit (device px per block)
//   3  dot tone rgb, a strength            4  glyph tone rgb, a strength (0: dots only)
//   5  x time steps per second, y drift (logical px per second), z field threshold, w ascii threshold
//   6  the calm rect (x, y, w, h, logical px): the field fades under it so labels there stay quiet
//   7  rgb accent, a accent strength at the densest glyphs

const GLYPHS = array<u32, 10>(0u, 4194304u, 4194432u, 14336u, 459200u, 145536u, 4897444u, 11512810u, 20288345u,
    520838702u);
const CELL = vec2<f32>(6.0, 8.0);
// Blocks per glyph pixel: a glyph is 10 x 12 device px at 1x, big enough to read as a character, still whole pixels.
const GLYPH_PIXEL = 2.0;

fn hash(p: vec2<f32>) -> f32 {
    let q = fract(p * vec2<f32>(0.1031, 0.1030));
    let r = q + dot(q, q.yx + 33.33);
    return fract((r.x + r.y) * r.x);
}

fn noise(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    let a = hash(i);
    let b = hash(i + vec2<f32>(1.0, 0.0));
    let c = hash(i + vec2<f32>(0.0, 1.0));
    let d = hash(i + vec2<f32>(1.0, 1.0));
    return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}

fn fbm(p0: vec2<f32>) -> f32 {
    var p = p0;
    var sum = 0.0;
    var amp = 0.5;
    // Each octave turned a little so the grid of the noise never lines up with the pixel grid.
    let turn = mat2x2<f32>(0.8, 0.6, -0.6, 0.8);
    for (var i = 0; i < 5; i++) {
        sum += amp * noise(p);
        p = turn * p * 2.03 + vec2<f32>(17.1, 9.2);
        amp *= 0.5;
    }
    return sum;
}

// The cloud at a logical point: fbm of fbm of fbm (Inigo Quilez's domain warping), drifting with time.
fn cloud(at: vec2<f32>, zoom: f32, t: f32, drift: f32) -> f32 {
    let p = at * zoom + vec2<f32>(t * drift * zoom, t * drift * zoom * 0.35);
    let q = vec2<f32>(fbm(p + vec2<f32>(0.0, t * 0.02)), fbm(p + vec2<f32>(5.2, 1.3)));
    let r = vec2<f32>(fbm(p + 3.5 * q + vec2<f32>(1.7, 9.2)), fbm(p + 3.5 * q + vec2<f32>(8.3, 2.8) - t * 0.015));
    return fbm(p + 3.0 * r);
}

// Bayer's ordered-dither threshold for a block, in (0, 1).
fn bayer(b: vec2<u32>) -> f32 {
    var v = 0u;
    for (var k = 0u; k < 3u; k++) {
        let x = (b.x >> k) & 1u;
        let y = (b.y >> k) & 1u;
        v |= ((x ^ y) * 2u + y) << (2u * (2u - k));
    }
    return (f32(v) + 0.5) / 64.0;
}

fn material(i: MaterialInput) -> vec4<f32> {
    let unit = max(i.params[2].w, 1.0);
    // Blocks of `unit` device pixels, measured in blocks; a block's centre in logical px.
    let origin = vec2<f32>(i.params[0].a, i.params[1].a);
    let block = floor((i.local + origin) * i.scale / unit);
    let to_logical = unit / i.scale;
    let t = floor(i.time * i.params[5].x) / max(i.params[5].x, 1.0);
    let zoom = i.params[2].z;
    let drift = i.params[5].y;

    // Ground: the two frame colours top to bottom, lit from above, darker at the corners.
    let uv = i.local / i.size;
    var colour = mix(i.params[0].rgb, i.params[1].rgb, uv.y);
    colour += i.params[2].x * (1.0 - uv.y) * (1.0 - 0.6 * uv.x);
    let centred = uv * 2.0 - 1.0;
    colour *= 1.0 - i.params[2].y * smoothstep(0.5, 1.6, dot(centred, centred));

    // Calm under the rect (the tab list): the field fades over a soft edge.
    let calm_rect = i.params[6];
    let half = calm_rect.zw * 0.5;
    let inside = sd_rounded_rect(i.local + origin - calm_rect.xy - half, half, 12.0);
    let calm = mix(0.75, 1.0, smoothstep(-24.0, 24.0, inside));

    // ASCII where the field is dense, one glyph per cell, read at the cell's centre.
    let glyph_block = floor(block / GLYPH_PIXEL);
    let cell = floor(glyph_block / CELL);
    let in_cell = glyph_block - cell * CELL;
    let cell_density = calm * cloud((cell + 0.5) * CELL * GLYPH_PIXEL * to_logical, zoom, t, drift);
    let ascii_from = i.params[5].w;
    let ascii = i.params[4].a > 0.0 && cell_density > ascii_from;
    if (ascii && in_cell.x < 5.0 && in_cell.y < 6.0) {
        let level = clamp((cell_density - ascii_from) / (1.0 - ascii_from) * 1.6, 0.0, 1.0);
        let glyph = GLYPHS[u32(clamp(1.0 + level * 9.0, 1.0, 9.0))];
        let bit = u32(in_cell.y) * 5u + (4u - u32(in_cell.x));
        if (((glyph >> bit) & 1u) == 1u) {
            let tone = mix(i.params[4].rgb, i.params[7].rgb, i.params[7].a * level * level);
            colour = mix(colour, tone, i.params[4].a * (0.55 + 0.45 * level));
        }
        return vec4<f32>(colour, 1.0);
    }
    if (ascii) {
        return vec4<f32>(colour, 1.0);
    }

    // An ordered dither where it is thin: a dot when the density beats the block's Bayer threshold.
    let density = calm * cloud((block + 0.5) * to_logical, zoom, t, drift);
    let dots_from = i.params[5].z;
    let coverage = clamp((density - dots_from) / max(ascii_from - dots_from, 0.001), 0.0, 1.0) * 0.5;
    if (coverage > bayer(vec2<u32>(block) & vec2<u32>(7u))) {
        colour = mix(colour, i.params[3].rgb, i.params[3].a);
    }
    return vec4<f32>(colour, 1.0);
}
