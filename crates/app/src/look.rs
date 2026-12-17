//! Our design data as the things that draw it: colour roles as GPUI colours, and the Parallax look named in
//! `ui.json` (its shadows, glass, radii and motion) with our roles laid over its colour tokens, so its widgets and
//! ours wear one theme.

use parallax::gpui::{
    App, Font, FontFallbacks, FontStyle, FontWeight, Hsla, LineCap, LineJoin, font, px, rgb,
};
use parallax::motion::curves::Cubic;
use parallax::motion::{Timing, Transition};
use parallax::platform::behaviour::current_behaviour;
use parallax::widgets::theme::{Appearance, Theme};
use seesaw_config::{Chord, Design, Icons, Rgb, Roles, Ui};
use std::time::Duration;

/// The bundled mono face first, then the usual fallbacks (Parallax's `mono_families` is a static list).
const MONO: &[&str] = &[
    "GeistMono Nerd Font Mono",
    "Symbols Nerd Font Mono",
    "DejaVu Sans Mono",
];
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
    pub fn new(design: &Design, theme: usize, scale: f32) -> Look {
        let t = &design.themes[theme.min(design.themes.len().saturating_sub(1))];
        Look {
            roles: t.roles(),
            light: t.is_light(),
            ansi: t.ansi(),
            ui: design.ui.clone(),
            icons: design.icons.clone(),
            scale,
        }
    }

    pub fn mono(&self, weight: FontWeight, style: FontStyle) -> Font {
        Font {
            fallbacks: Some(FontFallbacks::from_fonts(
                self.ui.kind.mono_fallbacks.clone(),
            )),
            weight,
            style,
            ..font(self.ui.kind.mono.clone())
        }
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
        c.accent = hsla(r.hover);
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
        .chain([chord.key.to_uppercase()])
        .collect()
}
