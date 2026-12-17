//! Our design data as the things that draw it: colour roles as GPUI colours, and the Parallax look named in
//! `ui.json` (its shadows, glass, radii and motion) with our roles laid over its colour tokens, so its widgets and
//! ours wear one theme.

use parallax::gpui::{App, Font, FontFallbacks, FontStyle, FontWeight, Hsla, font, rgb};
use parallax::platform::behaviour::current_behaviour;
use parallax::widgets::theme::{Appearance, Theme};
use seesaw_config::{Design, Rgb, Roles, Ui};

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
}

impl Look {
    pub fn new(design: &Design, theme: usize) -> Look {
        let t = &design.themes[theme.min(design.themes.len().saturating_sub(1))];
        Look {
            roles: t.roles(),
            light: t.is_light(),
            ansi: t.ansi(),
            ui: design.ui.clone(),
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
        c.border = hsla(r.line);
        c.input = hsla(r.well);
        c.ring = hsla(r.accent);
        c.selection = hsla(r.select);
        theme.text.font_family = Some(self.ui.kind.text.clone().into());
        theme.set(cx);
    }
}
