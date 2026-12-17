//! Our design data as the things that draw it: colour roles as GPUI colours, and the Parallax look named in
//! `ui.json` (its shadows, glass, radii and motion) with our roles laid over its colour tokens, so its widgets and
//! ours wear one theme.

use parallax::gpui::{
    App, BackdropMaterial, Font, FontFallbacks, FontFeatureTag, FontFeatures, FontStyle,
    FontWeight, Hsla, LineCap, LineJoin, Pixels, font, px, rgb,
};
use parallax::motion::curves::Cubic;
use parallax::motion::{Timing, Transition};
use parallax::platform::behaviour::current_behaviour;
use parallax::widgets::theme::{Appearance, Theme};
use seesaw_config::{Chord, Design, Field, Icons, RAMPS, Rgb, Roles, Ui, mix};
use std::time::Duration;

/// The bundled mono face first, then the usual fallbacks (Parallax's `mono_families` is a static list).
const MONO: &[&str] = &["Geist Mono", "Symbols Nerd Font Mono", "DejaVu Sans Mono"];

pub fn hsla(c: Rgb) -> Hsla {
    rgb(c.u32()).into()
}
pub fn vt(c: seesaw_vt::Rgb) -> Hsla {
    rgb(u32::from_be_bytes([0, c.0, c.1, c.2])).into()
}
pub fn to_vt(c: Rgb) -> seesaw_vt::Rgb {
    seesaw_vt::Rgb(c.0[0], c.0[1], c.0[2])
}

/// What one theme looks like, ready to paint.
#[derive(Clone)]
pub struct Look {
    pub roles: Roles,
    pub light: bool,
    pub ansi: [Rgb; 16],
    pub ui: Ui,
    pub icons: Icons,
    /// The window's device pixels per logical pixel: the icons are sized for it.
    pub scale: f32,
}

impl Look {
    /// The design in the theme it names; the first theme when there is none by that name.
    pub fn new(design: &Design, scale: f32) -> Look {
        let t = design.theme(&design.ui.theme).unwrap_or(&design.themes[0]);
        Look {
            roles: t.roles(&design.ui.derive),
            light: t.is_light(&design.ui.derive),
            ansi: t.ansi(&design.ui.derive),
            ui: design.ui.clone(),
            icons: design.icons.clone(),
            scale,
        }
    }

    /// The grid's face, bold or italic, at `type` `weight`/`bold`, with its features (`type.features`; ligatures
    /// off unless `type.ligatures`).
    pub fn mono(&self, bold: bool, italic: bool) -> Font {
        let t = &self.ui.kind;
        let switch = |on: bool| u32::from(on);
        let features = ["calt", "liga"]
            .into_iter()
            .map(|tag| (tag.to_owned(), switch(t.ligatures)))
            .chain(t.features.iter().map(|f| match f.split_once('=') {
                Some((tag, v)) => (tag.trim().to_owned(), v.trim().parse().unwrap_or(1)),
                None => (f.trim().to_owned(), 1),
            }))
            .filter_map(|(tag, v)| Some((tag.parse::<FontFeatureTag>().ok()?, v)));
        Font {
            fallbacks: Some(FontFallbacks::from_fonts(t.mono_fallbacks.clone())),
            weight: FontWeight(if bold { t.bold } else { t.weight }),
            style: if italic {
                FontStyle::Italic
            } else {
                FontStyle::Normal
            },
            features: FontFeatures::new(features),
            ..font(t.mono.clone())
        }
    }

    /// `n` steps of the grid every size of the chrome sits on (`ui.json` `grid`).
    pub fn g(&self, n: f32) -> Pixels {
        px(n * self.ui.grid)
    }

    /// A wash of ink `a` strong (a highlight on frost or the field); stronger on a light theme (`wash.light`).
    pub fn wash(&self, a: f32) -> Hsla {
        let a = if self.light {
            a * self.ui.wash.light
        } else {
            a
        };
        Hsla {
            a,
            ..hsla(self.roles.ink)
        }
    }

    /// Flat milky frost (the owner's Glassy "Milk"): no bezel, no bending, no rim, no dispersion, no shadow of its
    /// own (the frame traces shadows). `amount` is how milky.
    pub fn milk(&self, amount: f32) -> BackdropMaterial {
        let (r, f) = (&self.roles, &self.ui.frost);
        BackdropMaterial::frosted(f.blur)
            .bezel(f.bezel)
            .ior(f.ior)
            .dispersion(f.dispersion)
            .shine(f.shine)
            .edge(f.edge)
            .shadow(f.shadow)
            .tint(hsla(mix(r.raised_hover, r.ink, f.tint)))
            .milk(amount)
            .fallback(hsla(r.raised))
    }

    /// The frame's shader (`shaders/frame.wgsl`) with its constants written from `ui.json` `backdrop`: the field
    /// the seed grows (`Field`), the shader's fixed numbers, and how see-through the sheet and the window are.
    /// `picture`: a wallpaper lies under the frame (`wallpaper.rs`), read through `backdrop`.
    pub fn frame_shader(&self, picture: bool) -> String {
        let (b, w) = (&self.ui.backdrop, &self.ui.wallpaper);
        let (s, f) = (&b.shader, Field::new(b.seed, &b.field));
        let v2 = |[x, y]: [f32; 2]| format!("vec2<f32>({x:?}, {y:?})");
        let glyphs = RAMPS[f.ramp].map(|g| format!("{g}u")).join(", ");
        let [lx, ly, lz] = s.light;
        let [ax, ay, az] = f.lattice;
        let consts = [
            ("GLYPHS", format!("array<u32, 10>({glyphs})")),
            ("CELL", v2(s.cell)),
            ("GLYPH_PIXEL", format!("{:?}", s.glyph_pixel)),
            ("SHEET_HEIGHT", format!("{:?}", s.sheet_height)),
            ("PILL_HEIGHT", format!("{:?}", s.pill_height)),
            ("PILL_RADIUS", format!("{:?}", s.pill_radius)),
            ("PILL_STOPS", format!("{:?}", s.pill_stops)),
            ("LIGHT", format!("vec3<f32>({lx:?}, {ly:?}, {lz:?})")),
            ("LIGHT_SPREAD", format!("{:?}", s.spread)),
            ("KEY_RAYS", s.key_rays.max(1).to_string()),
            ("SKY_RAYS", s.sky_rays.max(1).to_string()),
            ("SHARES", v2(s.shares)),
            ("GLYPH_GAIN", format!("{:?}", s.glyph_gain)),
            ("GLYPH_TONE", v2(s.glyph_tone)),
            ("COVERAGE", format!("{:?}", s.coverage)),
            ("LATTICE", format!("vec3<f32>({ax:?}, {ay:?}, {az:?})")),
            ("TURN", v2(f.turn)),
            ("LACUNARITY", format!("{:?}", f.lacunarity)),
            ("SHIFT", v2(f.shift)),
            ("WARP", v2(f.warp)),
            ("DRIFT", v2(f.drift)),
            (
                "SHEET_CLEAR",
                format!("{:?}", f32::from(u8::from(self.ui.pane.opacity < 1.))),
            ),
            (
                "OPACITY",
                format!("{:?}", self.ui.window.opacity.clamp(0., 1.)),
            ),
        ];
        // The frame's ground: its own colours, or the picture under it. Only a shader that calls `backdrop` makes the
        // renderer capture what is behind, so the plain one doesn't name it.
        let ground = match picture {
            false => "fn ground(at: vec2<f32>, plain: vec3<f32>) -> vec3<f32> { return plain; }\nconst FIELD = 1.0;\n".into(),
            true => format!(
                "fn ground(at: vec2<f32>, plain: vec3<f32>) -> vec3<f32> {{\n    let c = backdrop(at, {:?});\n    \
                 let grey = vec3<f32>(dot(c, vec3<f32>(0.2126, 0.7152, 0.0722)));\n    \
                 return mix(mix(grey, c, {:?}), plain, {:?});\n}}\nconst FIELD = {:?};\n",
                w.blur.max(0.),
                w.saturation.max(0.),
                w.dim.clamp(0., 1.),
                w.field.clamp(0., 1.),
            ),
        };
        let source = include_str!("shaders/frame.wgsl");
        // The prelude marker stays the first line; the constants go right under it.
        let (prelude, rest) = source.split_once('\n').unwrap_or((source, ""));
        let lines: String = consts
            .iter()
            .map(|(name, value)| format!("const {name} = {value};\n"))
            .collect();
        format!("{prelude}\n{lines}{ground}{rest}")
    }

    /// Parallax's own theme, with our roles in its colour tokens.
    pub fn apply(&self, cx: &mut App) {
        let Ok(behaviour) = current_behaviour() else {
            return;
        };
        let appearance = if self.light {
            Appearance::Light
        } else {
            Appearance::Dark
        };
        let look = parallax_looks::Look::from_name(&self.ui.look).unwrap_or_else(|| {
            log::warn!("no Parallax look named {}; using neutral", self.ui.look);
            parallax_looks::Look::Neutral
        });
        let mut theme: Theme = look.theme(appearance, &behaviour);
        let r = &self.roles;
        let c = &mut theme.colors;
        c.background = hsla(r.frame);
        c.foreground = hsla(r.ink);
        c.surface = hsla(r.raised);
        c.surface_foreground = hsla(r.ink);
        c.primary = hsla(r.accent);
        c.primary_foreground = hsla(r.on_accent);
        c.primary_hover = hsla(r.accent);
        c.primary_active = hsla(r.accent);
        c.secondary = hsla(r.raised);
        c.secondary_foreground = hsla(r.ink);
        c.secondary_hover = hsla(r.raised_hover);
        c.secondary_active = hsla(r.hover);
        c.muted = hsla(r.well);
        c.muted_foreground = hsla(r.ink2);
        // Highlights are a wash of ink, not a tile: they sit on frost and on the field alike.
        let w = &self.ui.wash;
        c.accent = hsla(r.ink).opacity(if self.light {
            w.highlight_light
        } else {
            w.highlight
        });
        c.accent_foreground = hsla(r.ink);
        c.danger = hsla(r.red);
        // No drawn borders from the look: Parallax's title bar draws its seam in this token, and our surfaces draw
        // their own one-device-pixel hairlines where an edge is needed.
        c.border = Hsla::transparent_black();
        c.input = hsla(r.well);
        c.ring = hsla(r.accent);
        c.selection = hsla(r.select);
        // Crisp motion: our durations on our ease-out (ui.json `motion`), no springs that wander past the mark.
        let m = &self.ui.motion;
        let [a, b, c, d] = m.out;
        let crisp = |ms: f32| {
            Transition::from(Timing::new(
                Duration::from_millis(ms as u64),
                Cubic::new(a, b, c, d),
            ))
        };
        theme.motion.hover = crisp(m.hover);
        theme.motion.toggle = crisp(m.hover);
        theme.motion.fast_spatial = crisp(m.moving);
        theme.motion.indicator = crisp(m.moving);
        theme.motion.open = crisp(m.open);
        theme.motion.close = crisp(m.close);
        // What Parallax still draws for us (the window controls) is sized for a pointer on our grid.
        let k = &self.ui.controls;
        for (metrics, [h, pad]) in theme.size.controls.iter_mut().zip(k.sizes) {
            (metrics.height, metrics.padding_x) = (self.g(h), self.g(pad));
            (metrics.gap, metrics.icon_size) = (self.g(k.gap), self.g(k.icon));
        }
        theme.size.min_touch_target = self.g(k.touch);
        theme.size.overlay_offset = self.g(k.overlay);
        theme.radius.sm = self.g(k.radius[0]);
        theme.radius.md = self.g(k.radius[1]);
        theme.radius.lg = self.g(k.radius[2]);
        theme.text.font_family = Some(self.ui.kind.text.clone().into());
        theme.text.mono_families = MONO;
        // A terminal wants its rows: a slimmer bar than GNOME's 46 px header.
        theme.layout.scaffold.title_bar_height = px(self.ui.bar.height);
        // The bar's inset is the body's (shell.rs, `window.inset` and the tab's own), so the bar's controls and the
        // tabs share one column.
        theme.layout.scaffold.title_bar_padding = px(self.ui.bar.inset);
        // Our icons: one grid unit is a whole number of device pixels and the stroke is one unit, so every edge
        // lands on a pixel edge (icons.json). Parallax reads a 24 grid: the numbers in each drawing scale to it.
        let unit = self.scale.round().max(1.);
        let to24 = 24. / self.icons.grid;
        let icons = &mut theme.parts.icons;
        icons.style.size = px(self.icons.grid * unit / self.scale);
        icons.style.stroke = to24;
        icons.style.cap = LineCap::Butt;
        icons.style.join = LineJoin::Miter;
        for (name, draw) in &self.icons.draw {
            let mut svg = String::from("<svg viewBox='0 0 24 24'>");
            let (mut quoted, mut number) = (false, String::new());
            for c in draw.chars().chain([' ']) {
                if quoted && (c.is_ascii_digit() || c == '.') {
                    number.push(c);
                    continue;
                }
                if !number.is_empty() {
                    let n: f32 = number.parse().unwrap_or(0.);
                    svg.push_str(&format!("{}", n * to24));
                    number.clear();
                }
                quoted ^= c == '\'' || c == '"';
                svg.push(c);
            }
            svg.push_str("</svg>");
            match icons.set.clone().with_svg(name.clone(), &svg) {
                Ok(set) => icons.set = set,
                Err(e) => log::warn!("icon {name}: {e:?}"),
            }
        }
        theme.set(cx);
    }
}

/// How each modifier of a chord is written on a keycap, in order.
const CAPS: &[(fn(&Chord) -> bool, &str)] = &[
    (|c| c.ctrl, "Ctrl"),
    (|c| c.alt, "Alt"),
    (|c| c.shift, "⇧"),
    (|c| c.super_, "⌘"),
];

/// Keys whose cap reads as words of their own; any other key is its name with a capital.
const KEY_WORDS: &[(&str, &str)] = &[
    ("pageup", "Page up"),
    ("pagedown", "Page down"),
    ("backspace", "Backspace"),
    ("escape", "Esc"),
];

/// The keycaps for one chord: its modifiers in order, then the key.
pub fn keycaps(chord: &Chord) -> Vec<String> {
    if let Some((_, word)) = KEY_WORDS.iter().find(|(k, _)| *k == chord.key) {
        let mods = CAPS.iter().filter(|(on, _)| on(chord));
        return mods
            .map(|(_, cap)| (*cap).to_owned())
            .chain([(*word).to_owned()])
            .collect();
    }
    let mut key = chord.key.chars();
    CAPS.iter()
        .filter(|(on, _)| on(chord))
        .map(|(_, cap)| (*cap).to_owned())
        // A key's name as written on its cap: a letter as one capital, a word in sentence case ("Tab", "Enter").
        .chain(
            key.next()
                .map(|first| first.to_uppercase().chain(key).collect()),
        )
        .collect()
}

/// The keycaps for an action's first binding, as `ui.json` names it; none when it has no binding.
pub fn caps(chords: &[(String, Chord)], action: &str) -> Vec<String> {
    chords
        .iter()
        .find(|(n, _)| n == action)
        .map(|(_, chord)| keycaps(chord))
        .unwrap_or_default()
}
