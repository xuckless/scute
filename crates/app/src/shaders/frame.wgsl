// material prelude 1
// Scute's frame: a slow cloud field (domain-warped fractal noise) drawn two ways. Where it is thin it is an ordered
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
//   0  top colour, a what to work out (below)          1  bottom colour, a 1 / field size (cycles per logical px)
//   2  x light, y vignette, z the field's time (seconds, in whole steps), w drift (logical px per second)
//   3  dot tone rgb, a strength                         4  glyph tone rgb, a strength
//   5  x dots from, y glyphs from (field density), z the sheet's corner radius, w shadow strength
//   6  the sheet (x, y, w, h, logical px, in this element)
//   7  the tab pill (x, y, w, h)
//
// What to work out (frame.rs): 0 every pixel; below 0 nothing in the sheet, which is painted in strips of its own;
// above 0 what lies under a pane's frost, whose blur averages blocks of this many device px: a quarter of each block,
// as the mean of its cell and four times as strong (1: every pixel, as strong as it is).

// The constants (the glyph ramp, the cell, the light, the field's shape) are written above this file from
// `ui.json` `backdrop` (look.rs `frame_shader`): GLYPHS, CELL, GLYPH_PIXEL, SHEET_HEIGHT, PILL_HEIGHT, PILL_RADIUS,
// PILL_STOPS, RAYS (RAY_COUNT of them, toward the light and over the sky: how far each goes sideways per px of height,
// and its share of the light), REACH (the furthest of them), GLYPH_TONE (floor, gain over level),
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

// The distance from `p` to a rounded rect's edge, less than 0 inside.
fn from_edge(p: vec2<f32>, rect: vec4<f32>, radius: f32) -> f32 {
    let half = rect.zw * 0.5;
    return sd_rounded_rect(p - rect.xy - half, half, radius);
}

// How much of a ray from `p` going `ray` sideways per px of height a rounded rect at `height` stops: 0 to 1, with the
// rect's edge antialiased over one px where the ray crosses its plane.
fn blocked(p: vec2<f32>, ray: vec2<f32>, rect: vec4<f32>, radius: f32, height: f32) -> f32 {
    return clamp(0.5 - from_edge(p + ray * height, rect, radius), 0.0, 1.0);
}

// The light that reaches `p` past both shapes, by the rays toward the light and over the sky. 1 is fully lit.
fn lit(p: vec2<f32>, sheet: vec4<f32>, sheet_radius: f32, pill: vec4<f32>) -> f32 {
    let off_sheet = from_edge(p, sheet, sheet_radius);
    // Under a see-through sheet the field shows as it is: the sheet's shadow falls only beside it.
    if (SHEET_CLEAR == 1.0 && off_sheet <= 0.0) {
        return 1.0;
    }
    // Deep under the sheet every ray ends on it, and far from both shapes none does: nothing to trace.
    if (off_sheet < -0.5 - REACH * SHEET_HEIGHT) {
        return 0.0;
    }
    let pill_near = from_edge(p, pill, PILL_RADIUS) <= 0.5 + REACH * PILL_HEIGHT;
    if (off_sheet > 0.5 + REACH * SHEET_HEIGHT && !pill_near) {
        return 1.0;
    }
    var light = 0.0;
    for (var i = 0; i < RAY_COUNT; i++) {
        let ray = RAYS[i];
        var stop = blocked(p, ray.xy, sheet, sheet_radius, SHEET_HEIGHT);
        if (pill_near) {
            stop = max(stop, PILL_STOPS * blocked(p, ray.xy, pill, PILL_RADIUS, PILL_HEIGHT));
        }
        light += ray.z * (1.0 - stop);
    }
    return light;
}

// How far up the ramp a cell this dense is, 0 to 1, and which glyph that is.
fn level_of(density: f32, ascii_from: f32) -> f32 {
    return clamp((density - ascii_from) / (1.0 - ascii_from) * GLYPH_GAIN, 0.0, 1.0);
}

fn glyph_of(level: f32) -> u32 {
    return GLYPHS[u32(clamp(1.0 + level * 9.0, 1.0, 9.0))];
}

// How much of the frame dots cover where the field is this dense.
fn coverage_of(density: f32, dots_from: f32, ascii_from: f32) -> f32 {
    return clamp((density - dots_from) / max(ascii_from - dots_from, 0.001), 0.0, 1.0) * COVERAGE;
}

// The field and the shadows on `ground`, at `block` (`to_logical` px wide), working out `what`.
fn field(i: MaterialInput, ground: vec3<f32>, block: vec2<f32>, to_logical: f32, what: f32) -> vec3<f32> {
    let t = i.params[2].z;
    let zoom = i.params[1].a;
    let drift = i.params[2].w;
    let dots = i.params[3];
    let glyphs = i.params[4];
    let dots_from = i.params[5].x;
    let ascii_from = i.params[5].y;
    var colour = ground;

    // ASCII where the field is dense, one glyph per cell, read at the cell's centre.
    let glyph_block = floor(block / GLYPH_PIXEL);
    let cell = floor(glyph_block / CELL);
    let in_cell = glyph_block - cell * CELL;
    let cell_density = cloud((cell + 0.5) * CELL * GLYPH_PIXEL * to_logical, zoom, t, drift);
    let dense = cell_density > ascii_from;
    let level = level_of(cell_density, ascii_from);
    let glyph = glyph_of(level);
    let glyph_tone = FIELD * glyphs.a * (GLYPH_TONE.x + GLYPH_TONE.y * level);

    // Under a pane's frost no dot is told from the next: the cell's mean tone.
    if (what > 0.0) {
        let counts = select(1.0, 4.0, what > 1.0);
        if (dense) {
            return mix(colour, glyphs.rgb, glyph_tone * counts * f32(countOneBits(glyph)) / (CELL.x * CELL.y));
        }
        return mix(colour, dots.rgb, FIELD * dots.a * counts * coverage_of(cell_density, dots_from, ascii_from));
    }

    if (dense) {
        if (in_cell.x < 5.0 && in_cell.y < 6.0) {
            let bit = u32(in_cell.y) * 5u + (4u - u32(in_cell.x));
            if (((glyph >> bit) & 1u) == 1u) {
                colour = mix(colour, glyphs.rgb, glyph_tone);
            }
        }
    } else {
        // An ordered dither where it is thin: a dot when the density beats the block's Bayer threshold.
        let density = cloud((block + 0.5) * to_logical, zoom, t, drift);
        if (coverage_of(density, dots_from, ascii_from) > bayer(vec2<u32>(block) & vec2<u32>(7u))) {
            colour = mix(colour, dots.rgb, FIELD * dots.a);
        }
    }
    // Mostly the key light: the sky's occlusion alone darkens every narrow gap into a stripe.
    return colour * (1.0 - i.params[5].w * (1.0 - lit(i.local, i.params[6], i.params[5].z, i.params[7])));
}

fn material(i: MaterialInput) -> vec4<f32> {
    let what = i.params[0].a;
    let sheet = i.params[6];
    let pixel = floor(i.local * i.scale);
    let first = ceil(sheet.xy * i.scale);
    let end = floor((sheet.xy + sheet.zw) * i.scale);
    if (what < 0.0 && all(pixel >= first) && all(pixel < end)) {
        return vec4<f32>(0.0);
    }
    // The field is drawn in blocks of this many device pixels, counted from the window's corner.
    let unit = max(floor(i.scale + 0.5), 1.0);

    // Ground: the two frame colours top to bottom, lit from above, darker at the corners.
    let uv = i.local / i.size;
    var colour = mix(i.params[0].rgb, i.params[1].rgb, uv.y);
    colour += i.params[2].x * (1.0 - uv.y) * (1.0 - 0.6 * uv.x);
    let centred = uv * 2.0 - 1.0;
    colour *= 1.0 - i.params[2].y * smoothstep(0.5, 1.6, dot(centred, centred));
    colour = ground(i.local, colour);

    // Under frost, a quarter of each block of `what` pixels stands for all of it.
    let in_block = pixel - floor(pixel / max(what, 1.0)) * what;
    if (what <= 1.0 || all(in_block < vec2<f32>(what * 0.5))) {
        colour = field(i, colour, floor(pixel / unit), unit / i.scale, what);
    }
    // The colour is worked out in float and shown in 8 bits a channel: a smooth ramp there steps into bands. An
    // ordered dither of half a step per device pixel spreads each step over its neighbours, so no band shows.
    colour += (bayer(vec2<u32>(pixel) & vec2<u32>(7u)) - 0.5) / 255.0;
    return vec4<f32>(colour, OPACITY);
}
