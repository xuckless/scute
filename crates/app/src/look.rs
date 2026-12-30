//! Our design data as the things that draw it: colour roles as GPUI colours, and the Parallax look named in
//! `ui.json` (its shadows, glass, radii and motion) with our roles laid over its colour tokens, so its widgets and
//! ours wear one theme.

use parallax::gpui::{
    App, BackdropMaterial, Font, FontFallbacks, FontFeatureTag, FontFeatures, FontStyle,
    FontWeight, Global, Hsla, Keystroke, LineCap, LineJoin, Pixels, Size, Styled as _, Window,
    WindowAppearance, font, px, rgb,
};
use parallax::motion::curves::Cubic;
use parallax::motion::{ReduceMotion, Timing, Transition};
use parallax::platform::behaviour::current_behaviour;
use parallax::widgets::text_field::TextFieldPart;
use parallax::widgets::theme::{Appearance, Theme};
use parallax::widgets::{
    Material, ScrollbarPart, SelectPart, ShadowRecipe, ShadowTokens, State, StyleSheet,
    ThemeStyles, TogglePart,
};
use scute_config::{Chord, Design, Field, FitUi, Icons, Moves, Pace, RAMPS, Rgb, Roles, Ui, mix};
use std::time::Duration;

/// The bundled mono face first, then the usual fallbacks (Parallax's `mono_families` is a static list).
const MONO: &[&str] = &["Geist Mono", "Symbols Nerd Font Mono", "DejaVu Sans Mono"];

pub fn hsla(c: Rgb) -> Hsla {
    rgb(c.u32()).into()
}
pub fn vt(c: scute_vt::Rgb) -> Hsla {
    rgb(u32::from_be_bytes([0, c.0, c.1, c.2])).into()
}
pub fn to_vt(c: Rgb) -> scute_vt::Rgb {
    scute_vt::Rgb(c.0[0], c.0[1], c.0[2])
}

/// The screen Parallax's theme, one for the whole app, was last sized for (`Look::apply`).
pub struct Worn(pub Screen);
impl Global for Worn {}

/// The screen a window is on, as far as the chrome's size goes: its density and its width. One value, so a move to
/// another monitor or an OS zoom is one comparison (`Scute::render`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Screen {
    /// Device pixels per logical pixel.
    pub scale: f32,
    /// The display's width, logical px; `None` while no display is known.
    pub width: Option<f32>,
    /// The system asks for less motion.
    pub still: bool,
}

impl Screen {
    /// No display known: the chrome as designed, one device pixel per px (the colours alone, a window not yet open).
    pub const PLAIN: Screen = Screen {
        scale: 1.,
        width: None,
        still: false,
    };

    /// The screen `window` is on now.
    pub fn of(window: &Window, cx: &App) -> Screen {
        Screen {
            scale: window.scale_factor(),
            width: window.display(cx).map(|d| f32::from(d.bounds().size.width)),
            still: cx.reduce_motion(),
        }
    }
}

/// How much bigger or smaller the chrome is drawn on a screen `screen_width` logical px wide (`ui.json` `fit`): the
/// widest step the width reaches, held between `least` and `most`. A width no step reaches (none known, below every
/// step) is drawn as designed; whatever the data, the answer is a finite number above 0.
pub fn fit(screen_width: f32, ui: &FitUi) -> f32 {
    let step = ui
        .steps
        .iter()
        .filter(|[at, _]| screen_width >= *at)
        .max_by(|a, b| a[0].total_cmp(&b[0]))
        .map_or(1., |[_, k]| *k);
    Some(step.max(ui.least).min(ui.most))
        .filter(|k| k.is_finite() && *k > 0.)
        .unwrap_or(1.)
}

/// `v` logical px drawn `k` times bigger, on whole device pixels at `scale`, and never under one device pixel, so no
/// size the design gives vanishes. A density that is no number, or not above 0, counts as 1.
pub fn snap(v: f32, k: f32, scale: f32) -> f32 {
    let s = Some(scale)
        .filter(|s| s.is_finite() && *s > 0.)
        .unwrap_or(1.);
    (v * k * s).round().max(1.) / s
}

/// Every size of the chrome `ui.json` gives in logical px: each grows with the grid (`sized`). Sizes in grid units grow
/// with the grid itself and are not rows. Left out on purpose: the terminal's own sizes (type, cursor, inlays), which
/// follow the person's text and its zoom; the window's size, which is a size on the screen; macOS's traffic lights,
/// which the system draws; the background's field and the wallpaper. A new px size of the chrome is a row here: the
/// test `every_number_is_sized_or_kept` names one that is neither.
const SIZES: &[fn(&mut Ui) -> &mut f32] = &[
    |u| &mut u.pane.gap,
    |u| &mut u.pane.radius,
    |u| &mut u.pane.button_gap,
    |u| &mut u.tabs.dot,
    |u| &mut u.bar.height,
    |u| &mut u.bar.inset,
    |u| &mut u.menu.line_width,
    |u| &mut u.menu.smaller,
    |u| &mut u.frost.blur,
    |u| &mut u.find.width,
    |u| &mut u.palette.caret,
    |u| &mut u.scroll.grab,
    |u| &mut u.shadow.blur[0],
    |u| &mut u.shadow.blur[1],
    |u| &mut u.shadow.blur[2],
];

/// The design's chrome for one screen.
pub struct Sizing {
    /// The design with the grid on whole device pixels and every px size (`SIZES`) grown with it.
    pub ui: Ui,
    /// How much the grid grew: the fit, after the grid's snap to device pixels.
    pub grow: f32,
    /// The chrome's text size, logical px, on whole device pixels.
    pub text: f32,
}

/// The chrome of `ui` sized for `screen`: the screen's fit, the grid one whole number of device pixels (so every edge
/// on it lands on a pixel edge at any density), the px sizes grown as the grid did, the text snapped on its own.
pub fn sized(ui: &Ui, screen: Screen) -> Sizing {
    let k = fit(screen.width.unwrap_or(f32::NAN), &ui.fit);
    let mut out = ui.clone();
    out.grid = snap(ui.grid, k, screen.scale);
    // A grid the store would refuse (0, no number) can't say how it grew: the fit stands in.
    let grow = Some(out.grid / ui.grid)
        .filter(|g| g.is_finite() && *g > 0.)
        .unwrap_or(k);
    for size in SIZES {
        *size(&mut out) *= grow;
    }
    Sizing {
        ui: out,
        grow,
        text: snap(ui.kind.chrome, k, screen.scale),
    }
}

/// How much room a window gives the chrome across: below `fit.tight` grid units tight, above `fit.wide` wide.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Room {
    Tight,
    Regular,
    Wide,
}

/// Which way a window lies: a square one lies as landscape.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lie {
    Landscape,
    Portrait,
}

/// The room and the lie of a window `window` logical px big on a grid `grid` px. A size that is no number is regular
/// and landscape.
pub fn room(window: Size<f32>, grid: f32, ui: &FitUi) -> (Room, Lie) {
    let across = window.width / grid;
    let room = match (across < ui.tight, across > ui.wide) {
        (true, _) => Room::Tight,
        (false, true) => Room::Wide,
        (false, false) => Room::Regular,
    };
    let lie = match window.height > window.width {
        true => Lie::Portrait,
        false => Lie::Landscape,
    };
    (room, lie)
}

/// What one theme looks like, ready to paint, sized for the screen it is on.
#[derive(Clone)]
pub struct Look {
    pub roles: Roles,
    pub light: bool,
    pub ansi: [Rgb; 16],
    /// The design with the chrome's sizes for `screen` (`sized`); the terminal's own sizes as the person set them.
    /// Its times are as worn: scaled by the motion mode and speed (`Motion::worn`).
    pub ui: Ui,
    /// How the window moves in the mode in force.
    pub moves: Moves,
    pub icons: Icons,
    /// The screen it is sized for: the icons and every size are drawn for its density and width.
    pub screen: Screen,
    /// How much the chrome grew for the screen (`Sizing::grow`).
    pub grow: f32,
    /// The chrome's text size, logical px (`Sizing::text`); the terminal's is `ui.kind.size`.
    pub text: f32,
}

impl Look {
    /// The design in the theme it names; the first theme when there is none by that name, and a black one when there
    /// are none at all (the store refuses that, so it is never seen).
    pub fn new(design: &Design, screen: Screen) -> Look {
        let floor = scute_config::Theme::default();
        let t = design
            .theme(&design.ui.theme)
            .or(design.themes.first())
            .unwrap_or(&floor);
        let Sizing { mut ui, grow, text } = sized(&design.ui, screen);
        // `auto` is the system's own command key.
        if ui.links.open == "auto" {
            ui.links.open = if cfg!(target_os = "macos") {
                "super".into()
            } else {
                "ctrl".into()
            };
        }
        // The one place every time of the interface is read through: menus, sheets, popups and the cursor's glide all
        // follow the motion mode and speed.
        let (motion, moves) = ui.motion.worn(screen.still);
        ui.prompt.glide *= motion.moving / ui.motion.moving.max(1.);
        ui.motion = motion;
        // Which Option key is down is not told apart, so an older `left` or `right` means both.
        if matches!(ui.keyboard.option_as_alt.as_str(), "left" | "right") {
            ui.keyboard.option_as_alt = "both".into();
        }
        Look {
            roles: t.roles(&design.ui.derive),
            light: t.is_light(&design.ui.derive),
            ansi: t.ansi(&design.ui.derive),
            ui,
            moves,
            icons: design.icons.clone(),
            screen,
            grow,
            text,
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

    /// `n` steps of the grid every size of the chrome sits on (`ui.json` `grid`, logical px): 4 is a whole 5 device px
    /// at 1.25x.
    pub fn g(&self, n: f32) -> Pixels {
        px(n * self.ui.grid)
    }

    /// `n` logical px of the chrome, grown with the grid and on whole device pixels.
    pub fn px(&self, n: f32) -> Pixels {
        px(snap(n, self.grow, self.screen.scale))
    }

    /// One icon unit: a whole number of device pixels, about a px of the chrome (icons.json's rule).
    pub fn unit(&self) -> Pixels {
        px(snap(1., self.grow, self.screen.scale))
    }

    /// The chrome's text, and the smaller text of headings and keys (`menu.smaller` under it).
    pub fn text(&self) -> Pixels {
        px(self.text)
    }
    pub fn small(&self) -> Pixels {
        px(self.text - self.ui.menu.smaller)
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

    /// What is chosen, or pressed to act, on a page of the settings (`wash.raised`).
    pub fn raised(&self) -> Hsla {
        let [light, dark] = self.ui.wash.raised;
        hsla(self.roles.ink).opacity(if self.light { light } else { dark })
    }

    /// A card's colour: `lift` of the way from the page to what is raised.
    pub fn card(&self) -> Rgb {
        let [light, dark] = self.ui.settings.page.lift;
        let lift = if self.light { light } else { dark };
        mix(self.roles.ground, self.roles.raised, f64::from(lift))
    }

    /// A button's ground, `wash` on a card: solid, so that the shadow it casts shows only around it.
    pub fn solid(&self, wash: Hsla) -> Hsla {
        hsla(self.card()).blend(wash)
    }

    /// The ground of what holds a value: a wash, so that it shows on a page, a card and frost alike.
    pub fn well(&self) -> Hsla {
        self.wash(self.ui.wash.well)
    }

    /// The ground of what is pressed to act: the accent, thinly, so that it never reads as a value.
    pub fn act(&self) -> Hsla {
        hsla(self.roles.accent).opacity(self.ui.wash.act)
    }

    fn appearance(&self) -> WindowAppearance {
        match self.light {
            true => WindowAppearance::Light,
            false => WindowAppearance::Dark,
        }
    }

    /// Flat frosted glass in the theme's own colour: what a panel over the field is made of.
    pub fn stained(&self) -> BackdropMaterial {
        let ui = &self.ui.settings.welcome;
        let ground = hsla(self.roles.ground);
        let mut glass = BackdropMaterial::frosted_stained_glass(self.appearance(), ground);
        (glass.density, glass.body) = (ui.stain, ui.body);
        // Where there is no glass, or it goes for a while on a slow GPU: the colour the glass comes to.
        glass.fallback(hsla(mix(
            self.roles.ground,
            self.roles.ink,
            f64::from(ui.flat),
        )))
    }

    /// Flat milky frost (the owner's Glassy "Milk"): no bezel, no bending, no rim, no dispersion, no shadow in
    /// the glass (what floats wears the theme's). `amount` is how milky. Where there is no glass, or it goes for a while on a slow
    /// GPU, the colour the frost comes to over the field stands in, so nothing jumps.
    pub fn milk(&self, amount: f32) -> BackdropMaterial {
        let (r, f) = (&self.roles, &self.ui.frost);
        let tint = mix(r.raised_hover, r.ink, f.tint);
        BackdropMaterial::frosted(f.blur)
            .bezel(f.bezel)
            .ior(f.ior)
            .dispersion(f.dispersion)
            .shine(f.shine)
            .edge(f.edge)
            .shadow(f.shadow)
            .tint(hsla(tint))
            .milk(amount)
            .fallback(hsla(mix(
                mix(r.ground, r.ink, f.field),
                tint,
                f64::from(amount),
            )))
    }

    /// The shadows of what floats, Parallax's own recipe in our strengths: an edge, a tight band and a short fade.
    /// `sm` is a card's, a button's, a tab's or a sheet's, `md` a menu's, `lg` a panel's over all.
    pub fn shadows(&self) -> ShadowTokens {
        let u = &self.ui.shadow;
        let side = |[l, d]: [f32; 2]| if self.light { l } else { d };
        let mut recipe = ShadowRecipe::neutral(match self.light {
            true => Appearance::Light,
            false => Appearance::Dark,
        });
        recipe.ring = recipe.ring.alpha(side(u.ring));
        recipe.contact = recipe.contact.alpha(side(u.contact));
        recipe.taper = recipe.taper.alpha(side(u.taper));
        recipe.taper_sigma = u.blur;
        ShadowTokens::from_recipe(&recipe)
    }

    /// The frame's shader (`shaders/frame.wgsl`) with its constants written from `ui.json` `backdrop`: the field
    /// the seed grows (`Field`), the shader's fixed numbers, and how see-through the window is.
    /// `picture`: a wallpaper lies under the frame (`wallpaper.rs`), read through `backdrop`.
    pub fn frame_shader(&self, picture: bool) -> String {
        let (b, w) = (&self.ui.backdrop, &self.ui.wallpaper);
        let (s, f) = (&b.shader, Field::new(b.seed, &b.field));
        // WGSL has no word for infinity or NaN: a number that isn't finite is written as 0 so the shader still builds.
        let num = |x: f32| format!("{:?}", if x.is_finite() { x } else { 0. });
        let v2 = |[x, y]: [f32; 2]| format!("vec2<f32>({}, {})", num(x), num(y));
        let glyphs = RAMPS
            .get(f.ramp)
            .or(RAMPS.first())
            .map(|ramp| ramp.map(|g| format!("{g}u")).join(", "))
            .unwrap_or_default();
        let v3 = |[x, y, z]: [f32; 3]| format!("vec3<f32>({}, {}, {})", num(x), num(y), num(z));
        let consts = [
            ("GLYPHS", format!("array<u32, 10>({glyphs})")),
            ("CELL", v2(s.cell)),
            ("GLYPH_PIXEL", num(s.glyph_pixel)),
            ("GLYPH_GAIN", num(s.glyph_gain)),
            ("GLYPH_TONE", v2(s.glyph_tone)),
            ("COVERAGE", num(s.coverage)),
            ("LATTICE", v3(f.lattice)),
            ("TURN", v2(f.turn)),
            ("LACUNARITY", num(f.lacunarity)),
            ("SHIFT", v2(f.shift)),
            ("WARP", v2(f.warp)),
            ("DRIFT", v2(f.drift)),
            ("OPACITY", num(self.ui.window.opacity.clamp(0., 1.))),
        ];
        // The frame's ground: its own colours, or the picture under it. Only a shader that calls `backdrop` makes the
        // renderer capture what is behind, so the plain one doesn't name it.
        let ground = match picture {
            false => "fn ground(at: vec2<f32>, plain: vec3<f32>) -> vec3<f32> { return plain; }\nconst FIELD = 1.0;\n".into(),
            true => format!(
                "fn ground(at: vec2<f32>, plain: vec3<f32>) -> vec3<f32> {{\n    let c = backdrop(at, {});\n    \
                 let grey = vec3<f32>(dot(c, vec3<f32>(0.2126, 0.7152, 0.0722)));\n    \
                 return mix(mix(grey, c, {}), plain, {});\n}}\nconst FIELD = {};\n",
                num(w.blur.max(0.)),
                num(w.saturation.max(0.)),
                num(w.dim.clamp(0., 1.)),
                num(w.field.clamp(0., 1.)),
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
        c.input = hsla(r.line);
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
        // Parallax's glass: what is held or slides is a lens, what opens over the rest is frosted.
        let page = self.appearance();
        theme.material.glass.lens = Some(Material::Backdrop(BackdropMaterial::lens(page)));
        theme.material.menu = Material::Backdrop(BackdropMaterial::frosted_glass(page));
        // A mode chosen by hand stands against the system's wish; Off holds everything that moves by itself.
        theme.motion.reduce_motion = match m.mode {
            Pace::System => theme.motion.reduce_motion,
            Pace::Off => ReduceMotion::Always,
            Pace::Calm | Pace::Lively => ReduceMotion::Never,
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
        theme.size.list_max_height = self.g(self.ui.menu.list);
        let ui = &self.ui.settings;
        for toggle in &mut theme.size.toggles {
            toggle.switch_width = self.g(ui.switch.width);
            toggle.switch_height = self.g(ui.switch.height);
            toggle.switch_inset = self.g(ui.switch.inset);
        }
        // A round knob at rest, on, under the pointer and held: the look's own is as wide as its track.
        let knob = Some(Size::new(self.g(ui.switch.knob), self.g(ui.switch.knob)));
        let thumb = &mut theme.parts.switch_thumb;
        (thumb.off, thumb.on, thumb.hover, thumb.pressed) = (knob, knob, knob, knob);
        theme.shadow = self.shadows();
        self.dress(&mut theme.styles);
        theme.text.font_family = Some(self.ui.kind.text.clone().into());
        theme.text.mono_families = MONO;
        // A terminal wants its rows: a slimmer bar than GNOME's 46 px header.
        theme.layout.scaffold.title_bar_height = px(self.ui.bar.height);
        // The bar's inset is the body's (shell.rs, `window.inset` and the tab's own), so the bar's controls and the
        // tabs share one column.
        theme.layout.scaffold.title_bar_padding = px(self.ui.bar.inset);
        // macOS draws its traffic lights at its own size: centred in our bar as sized for this screen.
        theme.layout.scaffold.traffic_light_inset =
            crate::chrome::lights_room(&self.ui.window.lights, &self.ui.bar);
        // Our icons: one grid unit is a whole number of device pixels and the stroke is one unit, so every edge
        // lands on a pixel edge (icons.json). Parallax reads a 24 grid: the numbers in each drawing scale to it.
        let to24 = 24. / self.icons.grid;
        let icons = &mut theme.parts.icons;
        icons.style.size = self.unit() * self.icons.grid;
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
        cx.set_global(Worn(self.screen));
    }

    /// Parallax's controls in our colours: a value lies in a well, what is chosen has a tick and no weight of its own.
    fn dress(&self, styles: &mut ThemeStyles) {
        let (r, text) = (&self.roles, self.text());
        let (well, over) = (self.well(), self.wash(self.ui.menu.hover));
        let none = Hsla::transparent_black();
        styles.select = StyleSheet::default()
            .part(SelectPart::Trigger, |s| {
                s.bg(well).border_color(none).text_size(text)
            })
            .part(SelectPart::Option, |s| s.text_size(text))
            .part_state(SelectPart::Option, State::Checked, |s| s.bg(none))
            .part_state(SelectPart::Option, State::Hovered, |s| s.bg(over));
        styles.combobox = styles.select.clone();
        styles.text_field = StyleSheet::default().part(TextFieldPart::Field, |s| {
            s.bg(well).border_color(none).text_size(text)
        });
        // A list that goes on is cut off at its end: that says so.
        styles.scrollbar = StyleSheet::default()
            .part(ScrollbarPart::Track, |s| s.opacity(0.))
            .part(ScrollbarPart::Thumb, |s| s.opacity(0.));
        // Off is a full grey track, plain to see on any card (3:1 at least), its knob the page's own colour.
        let (rest, on) = (hsla(r.ground), hsla(r.on_accent));
        let track = hsla(r.ink).opacity(self.ui.settings.switch.rest);
        let worn = hsla(r.accent);
        let knob = self.g(self.ui.settings.switch.knob);
        styles.switch = StyleSheet::default()
            .part(TogglePart::Indicator, |s| s.bg(track).border_color(none))
            .part_state(TogglePart::Indicator, State::Checked, |s| s.bg(worn))
            // One size, held or not: Parallax's held knob grows past its track.
            .part(TogglePart::Thumb, |s| s.bg(rest).size(knob).m_0())
            .part_state(TogglePart::Thumb, State::Checked, |s| s.bg(on));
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

/// A transition that is no transition: the value is drawn where it is set, this frame.
pub fn now() -> Transition {
    Transition::from(Timing::new(Duration::ZERO, Cubic::new(0., 0., 1., 1.)))
}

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

/// A key press as a chord, to hold against the bindings. Every shortcut is matched through this.
pub fn pressed(k: &Keystroke) -> Chord {
    let m = &k.modifiers;
    Chord {
        ctrl: m.control,
        shift: m.shift,
        alt: m.alt,
        super_: m.platform,
        key: k.key.clone(),
    }
    .by_key()
}

#[cfg(test)]
mod tests {
    use super::*;
    use parallax::gpui::size;
    use serde_json::Value;

    fn design() -> Design {
        Design::defaults().expect("the shipped design parses")
    }

    #[test]
    fn the_fit_and_its_snap_for_every_screen() {
        let ui = design().ui;
        // (screen width, density, fit, grid in device px, chrome text in device px): every width a step turns at or
        // that people own, at every common density. The grid is 4 and the text 13 as designed.
        let table = [
            (800., 1., 0.75, 3., 10.),
            (800., 1.25, 0.75, 4., 12.),
            (800., 1.5, 0.75, 5., 15.),
            (800., 2., 0.75, 6., 20.),
            (1099., 1., 0.75, 3., 10.),
            (1099., 1.25, 0.75, 4., 12.),
            (1099., 1.5, 0.75, 5., 15.),
            (1099., 2., 0.75, 6., 20.),
            (1100., 1., 0.875, 4., 11.),
            (1100., 1.25, 0.875, 4., 14.),
            (1100., 1.5, 0.875, 5., 17.),
            (1100., 2., 0.875, 7., 23.),
            (1366., 1., 0.875, 4., 11.),
            (1366., 1.25, 0.875, 4., 14.),
            (1366., 1.5, 0.875, 5., 17.),
            (1366., 2., 0.875, 7., 23.),
            (1920., 1., 1., 4., 13.),
            (1920., 1.25, 1., 5., 16.),
            (1920., 1.5, 1., 6., 20.),
            (1920., 2., 1., 8., 26.),
            (2560., 1., 1.125, 5., 15.),
            (2560., 1.25, 1.125, 6., 18.),
            (2560., 1.5, 1.125, 7., 22.),
            (2560., 2., 1.125, 9., 29.),
            (3840., 1., 1.125, 5., 15.),
            (3840., 1.25, 1.125, 6., 18.),
            (3840., 1.5, 1.125, 7., 22.),
            (3840., 2., 1.125, 9., 29.),
            // Widths that are no screen: below every step, none known, endless.
            (0., 1., 0.75, 3., 10.),
            (-1., 1., 1., 4., 13.),
            (f32::NAN, 1., 1., 4., 13.),
            (f32::INFINITY, 1., 1.125, 5., 15.),
            (f32::NEG_INFINITY, 1., 1., 4., 13.),
            // Densities that are no density count as 1.
            (1920., 0., 1., 4., 13.),
            (1920., -2., 1., 4., 13.),
            (1920., f32::NAN, 1., 4., 13.),
            (1920., f32::INFINITY, 1., 4., 13.),
        ];
        for (width, scale, want_fit, grid, text) in table {
            let k = fit(width, &ui.fit);
            assert_eq!(k, want_fit, "fit at {width} px");
            let s = if scale.is_finite() && scale > 0. {
                scale
            } else {
                1.
            };
            let sizing = sized(
                &ui,
                Screen {
                    scale,
                    width: Some(width),
                    still: false,
                },
            );
            for (what, got, want) in [("grid", sizing.ui.grid, grid), ("text", sizing.text, text)] {
                assert!(
                    got.is_finite() && got > 0.,
                    "{what} at {width} px, {scale}x: {got}"
                );
                assert!(
                    (got * s - want).abs() < 1e-3,
                    "{what} at {width} px, {scale}x: {} device px",
                    got * s
                );
            }
        }
    }

    #[test]
    fn a_fit_from_bad_data_is_still_a_size() {
        let fits = |steps: Vec<[f32; 2]>, least: f32, most: f32| FitUi {
            steps,
            least,
            most,
            tight: 150.,
            wide: 420.,
        };
        // (what, the data, the fit at 1920 px)
        let table = [
            ("no steps", fits(vec![], 0.6, 1.5), 1.),
            ("a step of 0", fits(vec![[0., 0.]], 0.6, 1.5), 0.6),
            ("a step below 0", fits(vec![[0., -2.]], 0.6, 1.5), 0.6),
            (
                "a step that is no number",
                fits(vec![[0., f32::NAN]], 0.6, 1.5),
                0.6,
            ),
            ("a step past the most", fits(vec![[0., 9.]], 0.6, 1.5), 1.5),
            (
                "steps out of order",
                fits(vec![[1400., 1.], [0., 0.75]], 0.6, 1.5),
                1.,
            ),
            ("least over most", fits(vec![[0., 1.]], 2., 1.), 1.),
            ("bounds of 0", fits(vec![[0., 1.]], 0., 0.), 1.),
            (
                "bounds that are no number",
                fits(vec![[0., 1.25]], f32::NAN, f32::NAN),
                1.25,
            ),
            (
                "an endless step",
                fits(vec![[0., f32::INFINITY]], f32::NAN, f32::NAN),
                1.,
            ),
        ];
        for (what, ui, want) in table {
            assert_eq!(fit(1920., &ui), want, "{what}");
        }
    }

    #[test]
    fn room_and_lie_at_every_edge() {
        let ui = design().ui.fit;
        // (window width, height, grid, room, lie): tight below 150 units, wide above 420; on a 4 px grid that is
        // 600 px and 1680 px.
        let table = [
            (599., 400., 4., Room::Tight, Lie::Landscape),
            (600., 400., 4., Room::Regular, Lie::Landscape),
            (1180., 760., 4., Room::Regular, Lie::Landscape),
            (1680., 900., 4., Room::Regular, Lie::Landscape),
            (1681., 900., 4., Room::Wide, Lie::Landscape),
            (449., 400., 3., Room::Tight, Lie::Landscape),
            (450., 400., 3., Room::Regular, Lie::Landscape),
            (1261., 900., 3., Room::Wide, Lie::Landscape),
            (500., 900., 4., Room::Tight, Lie::Portrait),
            (800., 1200., 4., Room::Regular, Lie::Portrait),
            (1800., 2400., 4., Room::Wide, Lie::Portrait),
            (700., 700., 4., Room::Regular, Lie::Landscape),
            (700., 701., 4., Room::Regular, Lie::Portrait),
            (0., 0., 4., Room::Tight, Lie::Landscape),
            (f32::NAN, f32::NAN, 4., Room::Regular, Lie::Landscape),
            (800., 600., 0., Room::Wide, Lie::Landscape),
            (800., 600., f32::NAN, Room::Regular, Lie::Landscape),
        ];
        for (w, h, grid, want_room, want_lie) in table {
            assert_eq!(
                room(size(w, h), grid, &ui),
                (want_room, want_lie),
                "{w} x {h} on {grid}"
            );
        }
    }

    /// Every number in `ui.json` as a path, an array's items as `*`, with its value.
    fn numbers(v: &Value, path: String, out: &mut Vec<(String, f64)>) {
        let at = |k: &str| match path.is_empty() {
            true => k.to_owned(),
            false => format!("{path}.{k}"),
        };
        match v {
            Value::Number(n) => out.push((path, n.as_f64().unwrap_or(f64::NAN))),
            Value::Array(a) => a.iter().for_each(|x| numbers(x, at("*"), out)),
            Value::Object(m) => m.iter().for_each(|(k, x)| numbers(x, at(k), out)),
            Value::Null | Value::Bool(_) | Value::String(_) => {}
        }
    }

    /// The numbers `sized` grows: the grid, and every row of `SIZES`.
    const GROWS: &[&str] = &[
        "grid",
        "pane.gap",
        "pane.radius",
        "pane.buttonGap",
        "tabs.dot",
        "bar.height",
        "bar.inset",
        "menu.lineWidth",
        "menu.smaller",
        "frost.blur",
        "find.width",
        "palette.caret",
        "scroll.grab",
        "shadow.blur.*",
    ];

    /// Every other number, and why it keeps its size.
    const KEPT: &[&str] = &[
        // Grid units: they grow with the grid itself.
        "toast.width",
        "toast.margin",
        // A time.
        "toast.ms",
        // Snapped to device pixels on its own (`Sizing::text`).
        "type.chrome",
        "tabs.height",
        "tabs.sideHeight",
        "tabs.maxWidth",
        "tabs.pad.*",
        "tabs.sidePad.*",
        "tabs.gap",
        "tabs.radius",
        "tabs.tile",
        "tabs.tileRadius",
        "tabs.close",
        "tabs.strip",
        "tabs.stripGap",
        "tabs.more",
        "tabs.rail",
        "tabs.railMin",
        "tabs.railMax",
        "tabs.railEdge",
        "tabs.railGap",
        "tabs.minWidth",
        "tabs.minWidthTight",
        "tabs.dragFrom",
        "tabs.dropInset",
        "tabs.tearOffAt",
        "pane.headerHeight",
        "pane.title",
        "pane.headerGap",
        "pane.headerPad.*",
        "pane.button",
        "pane.buttonRadius",
        "window.inset",
        "window.least.*",
        "window.caption.width",
        "window.caption.hover",
        "window.caption.press",
        "window.caption.quiet",
        "window.caption.closePress",
        "bar.gap",
        "bar.button",
        "bar.radius",
        "bar.drop",
        "menu.row",
        "menu.head",
        "menu.padX",
        "menu.gap",
        "menu.radius",
        "menu.lineAround.*",
        "menu.icon",
        "menu.end",
        "menu.width.*",
        "menu.pad",
        "menu.corner",
        "menu.margin",
        "menu.list",
        "menu.field",
        "controls.sizes.*.*",
        "controls.gap",
        "controls.icon",
        "controls.touch",
        "controls.overlay",
        "controls.radius.*",
        "programs.markSize",
        "permission.size.*",
        "permission.icon",
        "permission.gap",
        "permission.lookMs",
        "permission.waitMs",
        "settings.welcome.most",
        "settings.welcome.least",
        "settings.welcome.words",
        "settings.welcome.margin",
        "settings.welcome.radius",
        "settings.welcome.pad",
        "settings.welcome.side",
        "settings.welcome.bar",
        "settings.welcome.mark",
        "settings.welcome.title",
        "settings.welcome.line",
        "settings.welcome.gutter",
        "settings.welcome.held",
        "settings.welcome.themes",
        "settings.welcome.practice",
        "settings.welcome.gap",
        "settings.welcome.rise",
        "settings.ring",
        "settings.code",
        "settings.line",
        "settings.row.height",
        "settings.row.pad",
        "settings.row.gap",
        "settings.row.radius",
        "settings.row.name",
        "settings.row.nameTight",
        "settings.row.nameLong",
        "settings.welcomeRow.height",
        "settings.welcomeRow.pad",
        "settings.welcomeRow.gap",
        "settings.welcomeRow.radius",
        "settings.welcomeRow.name",
        "settings.welcomeRow.nameTight",
        "settings.welcomeRow.nameLong",
        "settings.rail.width",
        "settings.rail.pad.*",
        "settings.rail.row",
        "settings.rail.inset",
        "settings.rail.radius",
        "settings.rail.gap",
        "settings.rail.head.*",
        "settings.page.pad.*",
        "settings.page.title",
        "settings.page.titleRow",
        "settings.page.titleGap",
        "settings.page.card",
        "settings.page.cardPad",
        "settings.page.cardGap",
        "settings.page.cardRadius",
        "settings.page.more",
        "settings.page.slide",
        "settings.page.mark",
        "settings.page.about",
        "settings.page.version",
        "settings.page.overdraw",
        "settings.slider.width",
        "settings.slider.least",
        "settings.slider.height",
        "settings.slider.groove",
        "settings.slider.tick.*",
        "settings.slider.tickAt",
        "settings.slider.knob",
        "settings.number.width",
        "settings.number.height",
        "settings.number.button",
        "settings.number.radius",
        "settings.switch.width",
        "settings.switch.height",
        "settings.switch.knob",
        "settings.switch.inset",
        "settings.segment.height",
        "settings.segment.pad",
        "settings.segment.inset",
        "settings.segment.radius.*",
        "settings.well.pad",
        "settings.well.gap",
        "settings.well.most",
        "settings.button.height",
        "settings.button.pad",
        "settings.button.gap",
        "settings.button.radius",
        "settings.themes.least",
        "settings.themes.most",
        "settings.themes.gap",
        "settings.themes.pad",
        "settings.themes.radius",
        "settings.themes.picture",
        "settings.themes.pictureRadius",
        "settings.themes.picturePad.*",
        "settings.themes.text",
        "settings.themes.line",
        "settings.themes.name",
        "settings.themes.nameInset",
        "settings.themes.colour",
        "settings.ask.width",
        "settings.ask.pad",
        "settings.ask.radius",
        "settings.ask.gap",
        "wallpaper.shelf",
        "fit.tight",
        "fit.wide",
        // The terminal's own: they follow the person's text and its zoom.
        "type.size",
        "type.row",
        "type.weight",
        "type.bold",
        "type.letter",
        "type.baseline",
        "type.faint",
        "type.contrast",
        "type.stroke",
        "cursor.bar",
        "cursor.underline",
        "cursor.height",
        "cursor.radius",
        "cursor.hollow",
        "cursor.glow",
        "cursor.blur",
        "inlay.cols",
        "inlay.radius",
        "inlay.followCols",
        "inlay.followGap",
        "inlay.bar",
        "inlay.tick",
        "inlay.downloadMs",
        "inlay.maxRows",
        "inlay.maxBytes",
        "inlay.waveBars",
        "inlay.volume",
        "inlay.frost",
        "inlay.edge",
        "inlay.edgeWidth",
        "inlay.cacheBytes",
        "inlay.gap",
        "inlay.pad",
        "inlay.scrub",
        "inlay.unplayed",
        "inlay.hover",
        "inlay.buttonRadius",
        "inlay.grade",
        "inlay.skip",
        "inlay.skipLess",
        "inlay.volumeStep",
        "inlay.keysRest",
        "inlay.zoomStep",
        "inlay.zoomMost",
        "inlay.panStep",
        "scroll.scrollback",
        "scroll.scrollbackBytes",
        "scroll.speed",
        "pictures.memory",
        // Sizes on the screen, and what the system draws.
        "window.width",
        "window.height",
        "window.lights.size",
        "window.lights.gap",
        "window.lights.after",
        // The background's field and the wallpaper: a picture, not chrome.
        "backdrop.seed",
        "backdrop.fps",
        "backdrop.drift",
        "backdrop.size",
        "backdrop.dots",
        "backdrop.glyphs",
        "backdrop.dotStrength",
        "backdrop.glyphStrength",
        "backdrop.sheetDots",
        "backdrop.glow.*",
        "backdrop.vignette.*",
        "backdrop.bottom",
        "backdrop.dotTone",
        "backdrop.shader.cell.*",
        "backdrop.shader.glyphPixel",
        "backdrop.shader.glyphGain",
        "backdrop.shader.glyphTone.*",
        "backdrop.shader.coverage",
        "wallpaper.position.*",
        "wallpaper.blur",
        "wallpaper.dim",
        "wallpaper.saturation",
        "wallpaper.field",
        "wallpaper.most",
        "wallpaper.thumb",
        "wallpaper.quality",
        "wallpaper.fps",
        "wallpaper.filmMost",
        // Shares, washes, opacities and colours.
        "tabs.milk",
        "tabs.hover",
        "tabs.press",
        "tabs.pill",
        "tabs.quiet",
        "tabs.closeHover",
        "tabs.lift",
        "tabs.dropTint",
        "pane.zoom",
        "pane.dim",
        "pane.fold",
        "pane.opacity",
        "pane.frost",
        "pane.buttonHover",
        "window.opacity",
        "bar.milk",
        "bar.lit",
        "bar.hover",
        "bar.press",
        "menu.hover",
        "menu.press",
        "menu.line",
        "menu.milk",
        "frost.bezel",
        "frost.ior",
        "frost.dispersion",
        "frost.shine",
        "frost.edge",
        "frost.shadow",
        "frost.tint",
        "frost.field",
        "shadow.ring.*",
        "shadow.contact.*",
        "shadow.taper.*",
        "wash.light",
        "wash.highlight",
        "wash.highlightLight",
        "wash.raised.*",
        "wash.well",
        "wash.act",
        "menu.most",
        "settings.row.hover",
        "settings.welcomeRow.hover",
        "settings.welcome.share",
        "settings.page.lift.*",
        "settings.welcome.stain",
        "settings.welcome.body",
        "settings.welcome.flat",
        "settings.switch.rest",
        "settings.slider.hover",
        "settings.slider.press",
        "settings.button.press",
        "settings.ask.from",
        "find.highlight",
        "palette.top",
        "splits.step",
        "splits.least",
        "inlay.share",
        "programs.tileContrast",
        "derive.lightAt",
        "derive.walk",
        "derive.read",
        "derive.ink",
        "derive.accent",
        "derive.program",
        "derive.ink2",
        "derive.ink3",
        "derive.frame.*",
        "derive.raisedLight",
        "derive.raised",
        "derive.worstLight",
        "derive.rest",
        "derive.hover.*",
        "derive.raisedHover.*",
        "derive.well.*",
        "derive.ink2Mix",
        "derive.ink3Mix",
        "derive.ink3On",
        "derive.line.*",
        "derive.select",
        "derive.bright",
        // Times.
        "prompt.glide",
        "prompt.blink",
        "motion.open",
        "motion.close",
        "motion.move",
        "motion.arrive",
        "motion.hover",
        "motion.press",
        "motion.stagger",
        "motion.pulse",
        "motion.out.*",
        "motion.inOut.*",
        "motion.speed",
        "rex.backoffMs.*",
        "rex.resizeBatchMs",
        "rex.pingMs",
        "rex.silenceMs",
        "rex.connectMs",
        "rex.reachMs",
        "scroll.settle",
        "scroll.idle",
        "mouse.click",
        "mouse.autoscroll",
        "programs.lookMs",
        "pane.headerSettleMs",
        "restore.every",
        "notify.finishedAfter",
        "settings.number.repeatMs.*",
        // Counts.
        "settings.segment.most",
        "settings.segment.letters",
        "settings.page.long",
        "tabs.joinMs",
        "tabs.joinMiddle",
        "tabs.keepClosed",
        "tabs.reopen",
        "bar.stripAt",
        "palette.rows",
        "palette.folders",
        "notify.choiceRows",
        "rex.attempts",
        // The fit itself.
        "fit.steps.*.*",
        "fit.least",
        "fit.most",
    ];

    #[test]
    fn every_number_is_sized_or_kept() {
        // Every number 3, so a size that grows shows (it becomes 9) and no default of 0 hides one.
        fn three(v: &mut Value) {
            match v {
                Value::Number(n) => *n = 3.into(),
                Value::Array(a) => a.iter_mut().for_each(three),
                Value::Object(m) => m.values_mut().for_each(three),
                Value::Null | Value::Bool(_) | Value::String(_) => {}
            }
        }
        let mut json = serde_json::to_value(design().ui).expect("the design writes");
        three(&mut json);
        let ui: Ui = serde_json::from_value(json).expect("and reads back");
        // A 3 px screen reaches every step (each 3 times), so the grid snaps to 9 and everything listed grows 3 times.
        let sizing = sized(
            &ui,
            Screen {
                scale: 1.,
                width: Some(3.),
                still: false,
            },
        );
        assert_eq!((sizing.grow, sizing.text), (3., 9.));
        let mut seen = Vec::new();
        numbers(
            &serde_json::to_value(&sizing.ui).expect("writes"),
            String::new(),
            &mut seen,
        );
        for (path, v) in &seen {
            let (grows, kept) = (
                GROWS.contains(&path.as_str()),
                // Each mode's numbers are times and shares of a size, never a px size of the chrome.
                KEPT.contains(&path.as_str()) || path.starts_with("motion.paces."),
            );
            assert!(
                grows != kept,
                "{path}: list it once, in SIZES and GROWS if it is a px size of the chrome, else KEPT"
            );
            assert_eq!(*v, if grows { 9. } else { 3. }, "{path}");
        }
        for listed in GROWS.iter().chain(KEPT) {
            assert!(
                seen.iter().any(|(p, _)| p == listed),
                "{listed} is listed but not in ui.json"
            );
        }
    }
}
