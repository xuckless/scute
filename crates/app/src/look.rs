//! Our design data as the things that draw it: colour roles as GPUI colours, and the Parallax look named in
//! `ui.json` (its shadows, glass, radii and motion) with our roles laid over its colour tokens, so its widgets and
//! ours wear one theme.

use parallax::gpui::{
    App, BackdropMaterial, Font, FontFallbacks, FontFeatureTag, FontFeatures, FontStyle,
    FontWeight, Hsla, LineCap, LineJoin, font, px, rgb,
};
use parallax::motion::curves::Cubic;
use parallax::motion::{Timing, Transition};
use parallax::platform::behaviour::current_behaviour;
use parallax::widgets::theme::{Appearance, Theme};
use seesaw_config::{Chord, Design, Icons, Rgb, Roles, Ui, mix};
use std::time::Duration;

/// The bundled mono face first, then the usual fallbacks (Parallax's `mono_families` is a static list).
const MONO: &[&str] = &["Geist Mono", "Symbols Nerd Font Mono", "DejaVu Sans Mono"];
const BAR_HEIGHT: f32 = 40.;
const BAR_INSET: f32 = 12.;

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
            roles: t.roles(),
            light: t.is_light(),
            ansi: t.ansi(),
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

    /// Flat milky frost (the owner's Glassy "Milk"): no bezel, no bending, no rim, no dispersion, no shadow of its
    /// own (the frame traces shadows). `amount` is how milky.
    pub fn milk(&self, amount: f32) -> BackdropMaterial {
        let r = &self.roles;
        BackdropMaterial::frosted(24.)
            .bezel(0.)
            .ior(1.)
            .dispersion(0.)
            .shine(0.)
            .edge(0.)
            .shadow(0.)
            .tint(hsla(mix(r.raised_hover, r.ink, 0.1)))
            .milk(amount)
            .fallback(hsla(r.raised))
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
        c.accent = hsla(r.ink).opacity(if self.light { 0.12 } else { 0.08 });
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
        // What Parallax still draws for us (the window controls) is sized for a pointer on our 4 px grid.
        let grid = |n: f32| px(4. * n);
        for (metrics, (h, pad)) in
            theme
                .size
                .controls
                .iter_mut()
                .zip([(6., 1.5), (7., 2.), (8., 3.)])
        {
            (metrics.height, metrics.padding_x) = (grid(h), grid(pad));
            (metrics.gap, metrics.icon_size) = (grid(2.), grid(4.));
        }
        theme.size.min_touch_target = grid(7.);
        theme.size.overlay_offset = grid(1.);
        theme.radius.sm = grid(2.);
        theme.radius.md = grid(2.5);
        theme.radius.lg = grid(3.);
        theme.text.font_family = Some(self.ui.kind.text.clone().into());
        theme.text.mono_families = MONO;
        // A terminal wants its rows: a slimmer bar than GNOME's 46 px header.
        theme.layout.scaffold.title_bar_height = px(BAR_HEIGHT);
        // The bar's inset is the body's (shell.rs `g(3.)`), so the bar's controls and the tabs share one column.
        theme.layout.scaffold.title_bar_padding = px(BAR_INSET);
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

/// The keycaps for an action's binding, as `ui.json` names it; none when it has no binding.
pub fn caps(chords: &[(String, Chord)], action: &str) -> Vec<String> {
    let Some((_, chord)) = chords.iter().find(|(n, _)| n == action) else {
        return Vec::new();
    };
    CAPS.iter()
        .filter(|(on, _)| on(chord))
        .map(|(_, cap)| (*cap).to_owned())
        // A key's name as written on its cap: a letter as one capital, a word in sentence case ("Tab", "Enter").
        .chain([chord.key[..1].to_uppercase() + &chord.key[1..]])
        .collect()
}
