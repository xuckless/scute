//! Seesaw's design as data: themes (nine colours), the interface (`ui.json`), commands and trust rules.
//! `Theme::roles` turns nine colours into every colour the interface uses; it is a port of seesaw's
//! `derive.ts` (the-wallpaper-project, src/seesaw) and must give the same answers (tests/roles.golden.json).

pub mod see;
pub mod store;

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// The files every install starts with. The user's copies in the config folder replace them.
pub const DEFAULT_THEMES: &str = include_str!("../../../data/themes.json");
pub const DEFAULT_UI: &str = include_str!("../../../data/ui.json");
pub const DEFAULT_COMMANDS: &str = include_str!("../../../data/commands.json");
pub const DEFAULT_TRUST: &str = include_str!("../../../data/trust.json");
pub const DEFAULT_ICONS: &str = include_str!("../../../data/icons.json");

/// A colour written as `#RRGGBB`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgb(pub [u8; 3]);

impl Rgb {
    pub fn parse(s: &str) -> Option<Self> {
        let h = s.strip_prefix('#').unwrap_or(s);
        if h.len() != 6 {
            return None;
        }
        let byte = |i: usize| u8::from_str_radix(h.get(i..i + 2)?, 16).ok();
        Some(Rgb([byte(0)?, byte(2)?, byte(4)?]))
    }
    pub fn hex(self) -> String {
        format!("#{:02x}{:02x}{:02x}", self.0[0], self.0[1], self.0[2])
    }
    pub fn u32(self) -> u32 {
        u32::from_be_bytes([0, self.0[0], self.0[1], self.0[2]])
    }
}

impl Serialize for Rgb {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.hex())
    }
}
impl<'de> Deserialize<'de> for Rgb {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Rgb::parse(&s).ok_or_else(|| serde::de::Error::custom(format!("not a #RRGGBB colour: {s}")))
    }
}

// --- colour maths, as derive.ts does it (sRGB, WCAG contrast, OKLab mixing) ---

type V3 = [f64; 3];
fn to_lin(c: f64) -> f64 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}
fn to_s(c: f64) -> f64 {
    if c <= 0.0031308 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}
fn lin(c: Rgb) -> V3 {
    c.0.map(|v| to_lin(f64::from(v) / 255.0))
}
fn from_lin(c: V3) -> Rgb {
    // Clamped to 0..=1 first, so the cast cannot overflow.
    Rgb(c.map(|v| (255.0 * to_s(v.clamp(0.0, 1.0))).round() as u8))
}
fn lum(c: Rgb) -> f64 {
    let [r, g, b] = lin(c);
    0.2126 * r + 0.7152 * g + 0.0722 * b
}
/// WCAG contrast ratio, 1 to 21.
pub fn contrast(a: Rgb, b: Rgb) -> f64 {
    let (x, y) = (lum(a), lum(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}
fn to_lab(c: Rgb) -> V3 {
    let [r, g, b] = lin(c);
    let l = (0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b).cbrt();
    let m = (0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b).cbrt();
    let s = (0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b).cbrt();
    [
        0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s,
        1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s,
        0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s,
    ]
}
fn from_lab([ll, a, b]: V3) -> Rgb {
    let l = (ll + 0.3963377774 * a + 0.2158037573 * b).powi(3);
    let m = (ll - 0.1055613458 * a - 0.0638541728 * b).powi(3);
    let s = (ll - 0.0894841775 * a - 1.291485548 * b).powi(3);
    from_lin([
        4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s,
        -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s,
        -0.0041960863 * l - 0.7034186147 * m + 1.707614701 * s,
    ])
}
/// `t` of the way from `a` to `b`, in OKLab.
pub fn mix(a: Rgb, b: Rgb, t: f64) -> Rgb {
    let (x, y) = (to_lab(a), to_lab(b));
    from_lab([0, 1, 2].map(|i| x[i] + (y[i] - x[i]) * t))
}
/// Walk `c` toward `ink` until it reads at `want`:1 on `on`. This is why a careless theme still works.
fn legible(c: Rgb, on: Rgb, ink: Rgb, want: f64) -> Rgb {
    let mut out = c;
    let mut t = 0.0;
    while t <= 1.0 && contrast(out, on) < want {
        out = mix(c, ink, t);
        t += 0.05;
    }
    out
}

/// One theme: nine colours. Everything else is derived.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Theme {
    pub name: String,
    pub ground: Rgb,
    pub ink: Rgb,
    pub accent: Rgb,
    pub red: Rgb,
    pub green: Rgb,
    pub yellow: Rgb,
    pub blue: Rgb,
    pub magenta: Rgb,
    pub cyan: Rgb,
}

/// Every colour the interface uses. All solid: nothing in the chrome is translucent.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Roles {
    pub ground: Rgb,
    pub frame: Rgb,
    pub raised: Rgb,
    pub ink: Rgb,
    pub accent: Rgb,
    /// A pane without focus.
    pub rest: Rgb,
    /// A row under the pointer, on the frame.
    pub hover: Rgb,
    pub raised_hover: Rgb,
    /// Fields and tracks, on a sheet.
    pub well: Rgb,
    pub ink2: Rgb,
    /// Ghost text and resting marks only.
    pub ink3: Rgb,
    pub line: Rgb,
    pub on_accent: Rgb,
    pub select: Rgb,
    pub red: Rgb,
    pub green: Rgb,
    pub yellow: Rgb,
    pub blue: Rgb,
    pub magenta: Rgb,
    pub cyan: Rgb,
}

const WHITE: Rgb = Rgb([255; 3]);
const BLACK: Rgb = Rgb([0; 3]);

impl Theme {
    pub fn is_light(&self) -> bool {
        lum(self.ground) > 0.3
    }

    pub fn roles(&self) -> Roles {
        let light = self.is_light();
        let pick = |l: f64, d: f64| if light { l } else { d };
        let strong = if light { BLACK } else { WHITE };
        let base = legible(self.ink, self.ground, strong, 9.0); // the surfaces step toward an ink that can be read
        let step = |n: f64| mix(self.ground, base, n);
        let frame = step(pick(0.1, 0.125));
        let raised = if light {
            mix(self.ground, WHITE, 0.7)
        } else {
            step(0.2)
        };
        let worst = if light { step(0.16) } else { raised }; // the surface quiet text has the hardest time on
        let ink = legible(base, worst, strong, 7.0);
        let accent = legible(self.accent, self.ground, ink, 4.5);
        let program = |c: Rgb| legible(c, worst, ink, 4.5);
        Roles {
            ground: self.ground,
            frame,
            raised,
            ink,
            accent,
            rest: step(0.035),
            hover: step(pick(0.16, 0.2)),
            raised_hover: step(pick(0.07, 0.28)),
            well: step(pick(0.07, 0.09)),
            ink2: legible(mix(ink, self.ground, 0.32), worst, ink, 4.6),
            ink3: legible(mix(ink, self.ground, 0.5), step(0.09), ink, 4.5),
            line: step(pick(0.16, 0.2)),
            on_accent: if contrast(self.ground, accent) > contrast(ink, accent) {
                self.ground
            } else {
                ink
            },
            select: mix(self.ground, accent, 0.26),
            red: program(self.red),
            green: program(self.green),
            yellow: program(self.yellow),
            blue: program(self.blue),
            magenta: program(self.magenta),
            cyan: program(self.cyan),
        }
    }

    /// The 16 ANSI colours programs ask for. Normal colours are the legible roles; bright ones step a fifth
    /// of the way toward the ink, so they stay in the theme's family. Black and white are the frame and the ink.
    pub fn ansi(&self) -> [Rgb; 16] {
        let r = self.roles();
        let normal = [
            r.frame, r.red, r.green, r.yellow, r.blue, r.magenta, r.cyan, r.ink2,
        ];
        let bright = normal.map(|c| mix(c, r.ink, 0.2));
        let mut out = [BLACK; 16];
        out[..8].copy_from_slice(&normal);
        out[8..].copy_from_slice(&bright);
        out[8] = r.ink3;
        out[15] = r.ink;
        out
    }
}

/// `ui.json`: type, layout, motion and keys.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Ui {
    /// The colours worn, by name in `themes.json`.
    pub theme: String,
    /// The Parallax look the chrome wears (`laptop-liquid27`, `doors11`, `donux`, ...); our colours go over it.
    pub look: String,
    #[serde(rename = "type")]
    pub kind: Type,
    pub tabs: Tabs,
    pub pane: Pane,
    pub prompt: Prompt,
    pub entry: Entry,
    pub inlay: InlayUi,
    pub motion: Motion,
    pub backdrop: Backdrop,
    pub palette: PaletteUi,
    pub splits: Splits,
    pub notify: Notify,
    pub restore: Restore,
    pub scroll: Scroll,
    pub mouse: Mouse,
    pub links: Links,
    pub find: Find,
    pub paste: Paste,
    pub pictures: Pictures,
    pub keys: BTreeMap<String, String>,
}

/// The command palette (`palette`): one field over ranked rows of actions, tabs, themes, commands and folders.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PaletteUi {
    /// Rows shown at most.
    pub rows: usize,
    /// How far down the window it hangs, as a share of the window's height.
    pub top: f32,
    /// What the empty field says.
    pub placeholder: String,
    /// How a theme's row reads; `{}` is the theme's name.
    pub theme: String,
    /// How a folder's row reads; `{}` is the folder.
    pub folder: String,
    /// Folders remembered for the palette.
    pub folders: usize,
    /// The caret's width, logical px.
    pub caret: f32,
}

/// Panes in a tab.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Splits {
    /// How much a key press grows or shrinks a pane, as a share of its run.
    pub step: f32,
    /// The smallest share of its run a pane may be dragged or keyed down to.
    pub least: f32,
    /// How wide the gap between panes is where it can be dragged, logical px.
    pub grab: f32,
}

/// What the window tells you when you aren't looking.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Notify {
    /// Desktop notifications at all.
    pub desktop: bool,
    /// A bell asks the desktop to point at the window (urgency).
    pub attention: bool,
    /// A bell makes a sound.
    pub sound: bool,
    /// A command that ran at least this many seconds tells you it finished; 0 never does.
    pub finished_after: f32,
    /// What that notification says; `{}` is the seconds it took.
    pub finished: String,
    /// What a waiting agent's notification is titled.
    pub waiting: String,
    /// What the notification's reply button says, where the desktop has one.
    pub reply: String,
    /// How many of the screen's last rows are read for an agent's numbered choices.
    pub choice_rows: usize,
}

/// What comes back on start, from the state file (not the settings).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Restore {
    /// The window's size.
    pub window: bool,
    /// The tabs, their names, folders and splits.
    pub tabs: bool,
}

/// The scrollback and how the view moves through it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Scroll {
    /// Most rows kept above the screen.
    pub scrollback: usize,
    /// Most bytes the scrollback may take; 0 leaves it to libghostty.
    pub scrollback_bytes: usize,
    /// Rows the view moves per wheel row.
    pub speed: f32,
    /// Show the scrollbar you can grab.
    pub bar: bool,
    /// How long a resize settles before the program hears of it (ms).
    pub settle: f32,
    /// How long output rests before the scrollback is squeezed to save memory (ms).
    pub idle: f32,
}

/// The mouse over the terminal.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Mouse {
    /// A finished selection goes on the clipboard too (it always goes on the primary selection).
    pub copy_on_select: bool,
    /// The middle button pastes the primary selection.
    pub middle_paste: bool,
    /// The modifier that takes the mouse back from a program that reports it (`shift`, `alt`, `ctrl`, `super`).
    pub take_back: String,
}

/// Links in the terminal: the program's own (OSC 8) and URLs or paths written as text.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Links {
    /// The modifier held to open a link with a click (`ctrl`, `alt`, `shift`, `super`, `mod`).
    pub open: String,
    /// When a link underlines under the pointer: `held` (with the modifier) or `always`.
    pub hover: String,
    /// What a URL written as text starts with.
    pub schemes: Vec<String>,
}

/// The find bar.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Find {
    /// The bar's width (px).
    pub width: f32,
    /// How strongly matches are washed in the accent colour (0..1).
    pub highlight: f32,
}

/// Pictures programs draw in the terminal (Kitty graphics).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Pictures {
    /// Most memory their images may take, MiB; 0 turns them off.
    pub memory: f32,
}

/// Pasting.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Paste {
    /// Ask before pasting text that could run commands (a newline outside bracketed paste).
    pub ask_unsafe: bool,
}

/// The frame's living background (`shaders/frame.wgsl`): a cloud field, dithered where thin and ASCII where dense.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Backdrop {
    /// Steps of time per second; 0 holds it still (as does reduce motion).
    pub fps: f32,
    /// How far the field drifts, logical px per second.
    pub drift: f32,
    /// One turn of the field, logical px.
    pub size: f32,
    /// Density where dots start, and where glyphs take over (0..1).
    pub dots: f32,
    pub glyphs: f32,
    /// How strongly dots and glyphs show over the frame (0..1).
    pub dot_strength: f32,
    pub glyph_strength: f32,
    /// The dots over the terminal's own ground, where glyphs would read as text: dots only, faint.
    pub sheet_dots: f32,
    /// How dark the traced shadows fall on the frame (0..1).
    pub shadow: f32,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Type {
    pub mono: String,
    /// Fonts tried, in order, for what `mono` lacks (prompt icons, emoji).
    #[serde(default)]
    pub mono_fallbacks: Vec<String>,
    pub text: String,
    /// The rounded voice of `text`, for what you press (tabs, buttons), as Wubble does.
    pub round: String,
    pub size: f32,
    pub row: f32,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    Left,
    Right,
    Top,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Tabs {
    pub side: Side,
    pub cols: u16,
    pub last_line: bool,
    pub answer_here: bool,
    /// Closing a tab or window while a program (not a bare shell) runs asks first.
    pub confirm_close: bool,
    /// How many closed tabs `reopenTab` can bring back.
    pub reopen: usize,
    /// What closing asks when a program runs; `{}` is the program.
    pub ask: String,
    /// The answer that closes.
    pub close: String,
    /// The answer that keeps it.
    pub keep: String,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Pane {
    pub gap: f32,
    pub radius: f32,
    pub pad: f32,
    pub header: bool,
    pub rest_dim: bool,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Prompt {
    pub place: String,
    pub caret: String,
    pub glide: f32,
    /// How long the caret shows, then hides (ms); 0 keeps it still.
    pub blink: f32,
    pub suggest: u16,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub gap: f32,
    pub sticky_command: bool,
    pub times: bool,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InlayUi {
    pub cols: u16,
    pub radius: f32,
    pub follow_film: bool,
    pub follow_cols: u16,
}
/// Durations in milliseconds; `out` and `in_out` are cubic Béziers.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Motion {
    pub open: f32,
    pub close: f32,
    #[serde(rename = "move")]
    pub moving: f32,
    pub arrive: f32,
    pub hover: f32,
    pub press: f32,
    pub stagger: f32,
    pub pulse: f32,
    pub out: [f32; 4],
    pub in_out: [f32; 4],
}

/// `commands.json`: what each command takes and which inlay draws it. Flags with a range can be dragged.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Command {
    pub does: String,
    pub takes: String,
    pub inlay: String,
    pub flags: BTreeMap<String, Flag>,
}
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Flag {
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub of: Option<Vec<String>>,
}

/// What may load without a click.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Allow {
    Show,
    Click,
    Never,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TrustRules {
    pub local_files: Allow,
    pub remote_images: Allow,
    pub web_pages: Allow,
    pub video: Allow,
    pub controls: Allow,
    pub follow_links: Allow,
    /// Programs putting text on the clipboard (OSC 52).
    pub clipboard_write: Allow,
    /// Programs reading the clipboard (OSC 52 `?`); a read right after a paste is always allowed.
    pub clipboard_read: Allow,
}
/// One host's changes to the default rules; a rule left out keeps the default.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TrustOverride {
    pub local_files: Option<Allow>,
    pub remote_images: Option<Allow>,
    pub web_pages: Option<Allow>,
    pub video: Option<Allow>,
    pub controls: Option<Allow>,
    pub follow_links: Option<Allow>,
    pub clipboard_write: Option<Allow>,
    pub clipboard_read: Option<Allow>,
}
/// `trust.json`: the defaults, then per-host overrides.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Trust {
    #[serde(flatten)]
    pub rules: TrustRules,
    pub hosts: BTreeMap<String, TrustOverride>,
}

/// `icons.json`: our icons, each an SVG fragment on a square grid of `grid` units.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Icons {
    pub grid: f32,
    pub draw: BTreeMap<String, String>,
}

/// Everything the app reads at start.
#[derive(Clone, Debug, PartialEq)]
pub struct Design {
    pub themes: Vec<Theme>,
    pub ui: Ui,
    pub commands: BTreeMap<String, Command>,
    pub trust: Trust,
    pub icons: Icons,
}

impl Design {
    pub fn defaults() -> Result<Self, serde_json::Error> {
        Self::parse(
            DEFAULT_THEMES,
            DEFAULT_UI,
            DEFAULT_COMMANDS,
            DEFAULT_TRUST,
            DEFAULT_ICONS,
        )
    }
    pub fn parse(
        themes: &str,
        ui: &str,
        commands: &str,
        trust: &str,
        icons: &str,
    ) -> Result<Self, serde_json::Error> {
        Ok(Self {
            themes: serde_json::from_str(themes)?,
            ui: serde_json::from_str(ui)?,
            commands: serde_json::from_str(commands)?,
            trust: serde_json::from_str(trust)?,
            icons: serde_json::from_str(icons)?,
        })
    }
    pub fn theme(&self, name: &str) -> Option<&Theme> {
        self.themes.iter().find(|t| t.name == name)
    }
}

impl Trust {
    /// The rules for `host`: its overrides on top of the defaults.
    pub fn rules_for(&self, host: &str) -> TrustRules {
        let d = &self.rules;
        let Some(o) = self.hosts.get(host) else {
            return d.clone();
        };
        TrustRules {
            local_files: o.local_files.unwrap_or(d.local_files),
            remote_images: o.remote_images.unwrap_or(d.remote_images),
            web_pages: o.web_pages.unwrap_or(d.web_pages),
            video: o.video.unwrap_or(d.video),
            controls: o.controls.unwrap_or(d.controls),
            follow_links: o.follow_links.unwrap_or(d.follow_links),
            clipboard_write: o.clipboard_write.unwrap_or(d.clipboard_write),
            clipboard_read: o.clipboard_read.unwrap_or(d.clipboard_read),
        }
    }
}

/// Where the app runs, for what `mod` means in a key binding.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Platform {
    Mac,
    /// Linux and Windows: plain Ctrl belongs to the program, so `mod` is Ctrl+Shift.
    Other,
}

impl Platform {
    pub fn current() -> Self {
        if cfg!(target_os = "macos") {
            Platform::Mac
        } else {
            Platform::Other
        }
    }
}

/// A key with the modifiers that must be held, nothing more and nothing less. `key` is GPUI's name for it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Chord {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub super_: bool,
    pub key: String,
}

impl Chord {
    /// `"mod+shift+b"` → the chord. `mod` is Cmd on a Mac and Ctrl+Shift elsewhere; there, `shift` beside `mod`
    /// becomes Alt, because Shift is already taken. `None` for an empty or unknown part.
    pub fn parse(spec: &str, platform: Platform) -> Option<Chord> {
        let mut parts: Vec<&str> = spec.split('+').collect();
        // A binding on the plus key itself ends in an empty part ("mod++").
        if spec.ends_with("++") {
            parts.truncate(parts.len() - 2);
            parts.push("+");
        }
        let (key, mods) = parts.split_last()?;
        if key.is_empty() {
            return None;
        }
        let has_mod = mods.contains(&"mod");
        let mut c = Chord {
            key: (*key).to_owned(),
            ..Chord::default()
        };
        for m in mods {
            match (*m, platform, has_mod) {
                ("mod", Platform::Mac, _) => c.super_ = true,
                ("mod", Platform::Other, _) => (c.ctrl, c.shift) = (true, true),
                ("shift", Platform::Other, true) => c.alt = true,
                ("shift", _, _) => c.shift = true,
                ("ctrl", _, _) => c.ctrl = true,
                ("alt", _, _) => c.alt = true,
                ("super" | "cmd", _, _) => c.super_ = true,
                _ => return None,
            }
        }
        Some(c)
    }
}

impl Ui {
    /// Every key binding as (action, chord). Bindings that don't parse are left out and named in the error list.
    pub fn chords(&self, platform: Platform) -> (Vec<(String, Chord)>, Vec<String>) {
        let mut bad = Vec::new();
        let ok = self
            .keys
            .iter()
            .filter_map(|(action, spec)| {
                let chord = Chord::parse(spec, platform);
                if chord.is_none() {
                    bad.push(format!("{action}: {spec}"));
                }
                chord.map(|c| (action.clone(), c))
            })
            .collect();
        (ok, bad)
    }
}
