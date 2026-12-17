// material prelude 1
// Seesaw's frame: a slow cloud field (domain-warped fractal noise) drawn two ways. Where it is thin it is an ordered
// dither (Bayer 8 x 8); where it is dense it turns into ASCII, a ramp of 5 x 6 pixel glyphs. Every dot and glyph pixel
// is a whole block of device pixels and the field is sampled once per block, so nothing is smeared at any scale; the
// field moves in whole steps of time, so it ticks like a display instead of blurring.
//
// On the frame it also casts the shadows of what floats over it, by tracing rays: from each point of the frame toward
// a soft light above (an area light, sampled), and over the sky (ambient occlusion, cosine-weighted). A ray is
// blocked where it passes through a floating shape at that shape's height. Nothing is a blurred box: the penumbra
// widens with height and the contact darkens where a shape is close, as it does under real light.
//
// params
//   0  top colour, a unit (device px per block)        1  bottom colour, a 1 / field size (cycles per logical px)
//   2  x light, y vignette, z time steps per second, w drift (logical px per second)
//   3  dot tone rgb, a strength                         4  glyph tone rgb, a strength (0: dots only, the sheet)
//   5  x dots from, y glyphs from (field density), z the sheet's corner radius, w shadow strength
//   6  frame: the sheet (x, y, w, h, logical px, in this element)     sheet: x, y where this element sits in the frame
//   7  frame: the tab pill (x, y, w, h)                                 sheet: unused

// The constants (the glyph ramp, the cell, the light, the field's shape) are written above this file from
// `ui.json` `backdrop` (look.rs `frame_shader`): GLYPHS, CELL, GLYPH_PIXEL, SHEET_HEIGHT, PILL_HEIGHT, PILL_RADIUS,
// PILL_STOPS, LIGHT, LIGHT_SPREAD, KEY_RAYS, SKY_RAYS, SHARES (key, sky), GLYPH_TONE (floor, gain over level),
// GLYPH_GAIN, COVERAGE, LATTICE, TURN, LACUNARITY, SHIFT, WARP, DRIFT, SHEET_CLEAR (1: no shade under a see-through
// sheet), OPACITY (the frame's own, for a see-through window); and `fn ground` with FIELD: the frame's own colours
// and 1, or the wallpaper under the frame (blurred, greyed, dimmed toward them) and how strongly the field shows on it.

fn hash(p: vec2<f32>) -> f32 {
    let q = fract(p * LATTICE.xy);
    let r = q + dot(q, q.yx + LATTICE.z);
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
    let turn = mat2x2<f32>(TURN.x, TURN.y, -TURN.y, TURN.x);
    for (var i = 0; i < 5; i++) {
        sum += amp * noise(p);
        p = turn * p * LACUNARITY + SHIFT;
        amp *= 0.5;
    }
    return sum;
}

// The cloud at a logical point: fbm of fbm of fbm (Inigo Quilez's domain warping), drifting with time.
fn cloud(at: vec2<f32>, zoom: f32, t: f32, drift: f32) -> f32 {
    let p = at * zoom + vec2<f32>(t * drift * zoom * DRIFT.x, t * drift * zoom * DRIFT.y);
    let q = vec2<f32>(fbm(p + vec2<f32>(0.0, t * 0.02)), fbm(p + vec2<f32>(5.2, 1.3)));
    let r = vec2<f32>(fbm(p + WARP.x * q + vec2<f32>(1.7, 9.2)), fbm(p + WARP.x * q + vec2<f32>(8.3, 2.8) - t * 0.015));
    return fbm(p + WARP.y * r);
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

// How much of a ray from `p` along `dir` (z up) a rounded rect at `height` stops: 0 to 1, with the rect's edge
// antialiased over one px where the ray crosses its plane.
fn blocked(p: vec2<f32>, dir: vec3<f32>, rect: vec4<f32>, radius: f32, height: f32) -> f32 {
    let q = p + dir.xy / max(dir.z, 0.05) * height;
    let half = rect.zw * 0.5;
    let d = sd_rounded_rect(q - rect.xy - half, half, min(radius, min(half.x, half.y)));
    return clamp(0.5 - d, 0.0, 1.0);
}

// The light that reaches `p` past both shapes: the key light (rays spread over its disc, a golden-angle spiral) and
// the sky (cosine-weighted rays over the hemisphere). 1 is fully lit.
fn lit(p: vec2<f32>, sheet: vec4<f32>, sheet_radius: f32, pill: vec4<f32>) -> vec2<f32> {
    let key_dir = normalize(LIGHT);
    let side = normalize(cross(key_dir, vec3<f32>(0.0, 0.0, 1.0)) + vec3<f32>(1e-4, 0.0, 0.0));
    let up = cross(side, key_dir);
    var key = 0.0;
    for (var i = 0; i < KEY_RAYS; i++) {
        let f = f32(i) + 0.5;
        let r = sqrt(f / f32(KEY_RAYS)) * LIGHT_SPREAD;
        let a = f * 2.3999632;
        let dir = normalize(key_dir + side * (r * cos(a)) + up * (r * sin(a)));
        let stop = max(blocked(p, dir, sheet, sheet_radius, SHEET_HEIGHT),
            PILL_STOPS * blocked(p, dir, pill, PILL_RADIUS, PILL_HEIGHT));
        key += 1.0 - stop;
    }
    var sky = 0.0;
    for (var i = 0; i < SKY_RAYS; i++) {
        let f = f32(i) + 0.5;
        let u = f / f32(SKY_RAYS);
        let a = f * 2.3999632;
        let s = sqrt(u);
        let dir = vec3<f32>(s * cos(a), s * sin(a), sqrt(1.0 - u));
        let stop = max(blocked(p, dir, sheet, sheet_radius, SHEET_HEIGHT),
            PILL_STOPS * blocked(p, dir, pill, PILL_RADIUS, PILL_HEIGHT));
        sky += 1.0 - stop;
    }
    return vec2<f32>(key / f32(KEY_RAYS), sky / f32(SKY_RAYS));
}

fn material(i: MaterialInput) -> vec4<f32> {
    let unit = max(i.params[0].a, 1.0);
    let frame = i.params[4].a > 0.0;
    let origin = select(i.params[6].xy, vec2<f32>(0.0), frame);
    let at = i.local + origin;
    // Blocks of `unit` device pixels, counted from the window's corner.
    let block = floor(at * i.scale / unit);
    let to_logical = unit / i.scale;
    let fps = i.params[2].z;
    let t = floor(i.time * fps) / max(fps, 1.0);
    let zoom = i.params[1].a;
    let drift = i.params[2].w;
    let sheet = i.params[6];

    // Ground: the two frame colours top to bottom, lit from above, darker at the corners.
    let uv = i.local / i.size;
    var colour = mix(i.params[0].rgb, i.params[1].rgb, uv.y);
    colour += i.params[2].x * (1.0 - uv.y) * (1.0 - 0.6 * uv.x);
    let centred = uv * 2.0 - 1.0;
    colour *= 1.0 - i.params[2].y * smoothstep(0.5, 1.6, dot(centred, centred));
    if (frame) {
        colour = ground(i.local, colour);
    }

    // ASCII where the field is dense, one glyph per cell, read at the cell's centre.
    let glyph_block = floor(block / GLYPH_PIXEL);
    let cell = floor(glyph_block / CELL);
    let in_cell = glyph_block - cell * CELL;
    let cell_density = cloud((cell + 0.5) * CELL * GLYPH_PIXEL * to_logical, zoom, t, drift);
    let dots_from = i.params[5].x;
    let ascii_from = i.params[5].y;
    let ascii = frame && cell_density > ascii_from;
    if (ascii) {
        if (in_cell.x < 5.0 && in_cell.y < 6.0) {
            let level = clamp((cell_density - ascii_from) / (1.0 - ascii_from) * GLYPH_GAIN, 0.0, 1.0);
            let glyph = GLYPHS[u32(clamp(1.0 + level * 9.0, 1.0, 9.0))];
            let bit = u32(in_cell.y) * 5u + (4u - u32(in_cell.x));
            if (((glyph >> bit) & 1u) == 1u) {
                colour = mix(colour, i.params[4].rgb, FIELD * i.params[4].a * (GLYPH_TONE.x + GLYPH_TONE.y * level));
            }
        }
    } else {
        // An ordered dither where it is thin: a dot when the density beats the block's Bayer threshold.
        let density = cloud((block + 0.5) * to_logical, zoom, t, drift);
        let coverage = clamp((density - dots_from) / max(ascii_from - dots_from, 0.001), 0.0, 1.0) * COVERAGE;
        if (coverage > bayer(vec2<u32>(block) & vec2<u32>(7u))) {
            colour = mix(colour, i.params[3].rgb, select(1.0, FIELD, frame) * i.params[3].a);
        }
    }

    if (frame) {
        let light = lit(i.local, sheet, i.params[5].z, i.params[7]);
        // Mostly the key light: the sky's occlusion alone darkens every narrow gap into a stripe.
        let shade = 1.0 - i.params[5].w * (1.0 - (SHARES.x * light.x + SHARES.y * light.y));
        // Under a see-through sheet the field shows as it is: the sheet's shadow falls only beside it.
        let half = sheet.zw * 0.5;
        let under = SHEET_CLEAR * step(sd_rounded_rect(i.local - sheet.xy - half, half, i.params[5].z), 0.0);
        colour *= mix(shade, 1.0, under);
    }
    // The colour is worked out in float and shown in 8 bits a channel: a smooth ramp there steps into bands. An
    // ordered dither of half a step per device pixel spreads each step over its neighbours, so no band shows.
    let pixel = vec2<u32>(floor(i.local * i.scale)) & vec2<u32>(7u);
    colour += (bayer(pixel) - 0.5) / 255.0;
    return vec4<f32>(colour, OPACITY);
}
