//! Scute's design as data: themes (nine colours), the interface (`ui.json`), commands and trust rules.
//! `Theme::roles` turns nine colours into every colour the interface uses; it is a port of scute's
//! `derive.ts` (the-wallpaper-project, src/seesaw) and must give the same answers (tests/roles.golden.json).

mod helper;
mod motion;
pub mod scee;
pub mod store;
pub mod walk;
pub use helper::helper;
pub use motion::*;

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// The files every install starts with. The user's copies in the config folder replace them.
pub const DEFAULT_THEMES: &str = include_str!("../../../data/themes.json");
pub const DEFAULT_UI: &str = include_str!("../../../data/ui.json");
pub const DEFAULT_COMMANDS: &str = include_str!("../../../data/commands.json");
pub const DEFAULT_TRUST: &str = include_str!("../../../data/trust.json");
pub const DEFAULT_ICONS: &str = include_str!("../../../data/icons.json");
pub const DEFAULT_SHELL: &str = include_str!("../../../data/shell.json");

/// A colour written as `#RRGGBB`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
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
/// `c` walked toward `ink` until it reaches contrast `want` on `on`.
pub fn legible(c: Rgb, on: Rgb, ink: Rgb, want: f64, walk: f64) -> Rgb {
    let mut out = c;
    let mut t = 0.0;
    while t <= 1.0 && contrast(out, on) < want {
        out = mix(c, ink, t);
        if t >= 1.0 {
            break;
        }
        // Land exactly on ink: a walk that does not divide 1 must still reach the endpoint.
        t = (t + walk.max(0.001)).min(1.0);
    }
    out
}

/// One theme: nine colours. Everything else is derived. The default (all black) is only a floor for a design that
/// somehow holds no theme; the store refuses one.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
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
    pub fn is_light(&self, d: &Derive) -> bool {
        lum(self.ground) > d.light_at
    }

    pub fn roles(&self, d: &Derive) -> Roles {
        let light = self.is_light(d);
        let pick = |[l, dk]: [f64; 2]| if light { l } else { dk };
        let strong = if light { BLACK } else { WHITE };
        let legible = |c, on, ink, want| legible(c, on, ink, want, d.walk);
        let base = legible(self.ink, self.ground, strong, d.read); // the surfaces step toward an ink that can be read
        let step = |n: f64| mix(self.ground, base, n);
        let frame = step(pick(d.frame));
        let raised = if light {
            mix(self.ground, WHITE, d.raised_light)
        } else {
            step(d.raised)
        };
        let worst = if light { step(d.worst_light) } else { raised }; // the surface quiet text has the hardest time on
        let ink = legible(base, worst, strong, d.ink);
        let accent = legible(self.accent, self.ground, ink, d.accent);
        let program = |c: Rgb| legible(c, worst, ink, d.program);
        Roles {
            ground: self.ground,
            frame,
            raised,
            ink,
            accent,
            rest: step(d.rest),
            hover: step(pick(d.hover)),
            raised_hover: step(pick(d.raised_hover)),
            well: step(pick(d.well)),
            ink2: legible(mix(ink, self.ground, d.ink2_mix), worst, ink, d.ink2),
            ink3: legible(
                mix(ink, self.ground, d.ink3_mix),
                step(d.ink3_on),
                ink,
                d.ink3,
            ),
            line: step(pick(d.line)),
            on_accent: if contrast(self.ground, accent) > contrast(ink, accent) {
                self.ground
            } else {
                ink
            },
            select: mix(self.ground, accent, d.select),
            red: program(self.red),
            green: program(self.green),
            yellow: program(self.yellow),
            blue: program(self.blue),
            magenta: program(self.magenta),
            cyan: program(self.cyan),
        }
    }

    /// The 16 ANSI colours programs ask for. Normal colours are the legible roles; bright ones step `d.bright` of
    /// the way toward the ink, so they stay in the theme's family. Black and white are the frame and the ink.
    pub fn ansi(&self, d: &Derive) -> [Rgb; 16] {
        let r = self.roles(d);
        let normal = [
            r.frame, r.red, r.green, r.yellow, r.blue, r.magenta, r.cyan, r.ink2,
        ];
        let bright = normal.map(|c| mix(c, r.ink, d.bright));
        let mut out = [BLACK; 16];
        out[..8].copy_from_slice(&normal);
        out[8..].copy_from_slice(&bright);
        out[8] = r.ink3;
        out[15] = r.ink;
        out
    }
}

/// The colour roles by their names in the data (`raisedHover`, `accent`, ...).
const ROLE_NAMES: &[(&str, fn(&Roles) -> Rgb)] = &[
    ("ground", |r| r.ground),
    ("frame", |r| r.frame),
    ("raised", |r| r.raised),
    ("ink", |r| r.ink),
    ("accent", |r| r.accent),
    ("rest", |r| r.rest),
    ("hover", |r| r.hover),
    ("raisedHover", |r| r.raised_hover),
    ("well", |r| r.well),
    ("ink2", |r| r.ink2),
    ("ink3", |r| r.ink3),
    ("line", |r| r.line),
    ("onAccent", |r| r.on_accent),
    ("select", |r| r.select),
    ("red", |r| r.red),
    ("green", |r| r.green),
    ("yellow", |r| r.yellow),
    ("blue", |r| r.blue),
    ("magenta", |r| r.magenta),
    ("cyan", |r| r.cyan),
];

/// The least way (Oklab) between two blocks of the prompt: closer ones read as one.
const APART: f64 = 0.07;

impl Roles {
    /// The role a data file names, or a block of the prompt (`BLOCKS`); the ink for a name we don't know.
    pub fn named(&self, name: &str) -> Rgb {
        if let Some(i) = BLOCKS.iter().position(|b| *b == name) {
            return self.programs()[self.blocks()[i] - 1];
        }
        ROLE_NAMES
            .iter()
            .find(|(n, _)| *n == name)
            .map_or(self.ink, |(_, f)| f(self))
    }

    /// ANSI colours 1 to 6 in order.
    fn programs(&self) -> [Rgb; 6] {
        [
            self.red,
            self.green,
            self.yellow,
            self.blue,
            self.magenta,
            self.cyan,
        ]
    }

    /// The prompt's blocks (`BLOCKS`) as ANSI colours (1..=6), so each theme has a prompt of its own: the folder is the
    /// colour nearest the accent; a clean branch is green and a changed one yellow, unless that is too near a block
    /// already coloured.
    pub fn blocks(&self) -> [usize; 3] {
        let all = self.programs().map(to_lab);
        let far = |a: V3, b: V3| (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f64>().sqrt();
        let accent = to_lab(self.accent);
        let near = |i: &usize| far(all[i - 1], accent);
        let folder = (1..=6)
            .min_by(|a, b| near(a).total_cmp(&near(b)))
            .unwrap_or(BLUE);
        let pick = |wish: [usize; 4], taken: &[usize]| {
            let apart = |i: &usize| taken.iter().all(|t| far(all[i - 1], all[t - 1]) >= APART);
            let free = |i: &usize| !taken.contains(i);
            (wish.iter().copied().find(apart))
                .or_else(|| wish.iter().copied().find(free))
                .unwrap_or(wish[0])
        };
        let clean = pick([GREEN, CYAN, BLUE, MAGENTA], &[folder]);
        let changed = pick([YELLOW, MAGENTA, RED, CYAN], &[folder, clean]);
        [folder, clean, changed]
    }
}

/// The prompt's blocks, as `pictures` in settings.json names them: the folder, a clean branch, a changed one.
const BLOCKS: [&str; 3] = ["folder", "clean", "changed"];
const RED: usize = 1;
const GREEN: usize = 2;
const YELLOW: usize = 3;
const BLUE: usize = 4;
const MAGENTA: usize = 5;
const CYAN: usize = 6;

/// How nine colours become every role (`Theme::roles`): WCAG contrast targets, and how far each surface steps from
/// the ground toward the ink. A pair is (light theme, dark theme).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Derive {
    /// A ground brighter than this (relative luminance) makes a light theme.
    pub light_at: f64,
    /// How far each step of a walk toward the ink goes, when a colour reads too faintly.
    pub walk: f64,
    /// Contrast the surfaces' base ink must reach on the ground.
    pub read: f64,
    /// Contrast the ink must reach on the hardest surface.
    pub ink: f64,
    /// Contrast the accent must reach on the ground.
    pub accent: f64,
    /// Contrast program colours (red, green...) must reach.
    pub program: f64,
    /// Contrast quiet text must reach.
    pub ink2: f64,
    /// Contrast ghost text must reach.
    pub ink3: f64,
    /// The frame's step from the ground.
    pub frame: [f64; 2],
    /// A light theme's raised surface: this much of the way to white.
    pub raised_light: f64,
    /// A dark theme's raised surface: this step from the ground.
    pub raised: f64,
    /// The surface a light theme's quiet text has the hardest time on.
    pub worst_light: f64,
    /// A pane without focus.
    pub rest: f64,
    pub hover: [f64; 2],
    pub raised_hover: [f64; 2],
    pub well: [f64; 2],
    /// Quiet text: this much of the way from the ink to the ground.
    pub ink2_mix: f64,
    /// Ghost text: this much of the way from the ink to the ground.
    pub ink3_mix: f64,
    /// The step ghost text must read on.
    pub ink3_on: f64,
    pub line: [f64; 2],
    /// The selection: this much of the way from the ground to the accent.
    pub select: f64,
    /// Bright ANSI colours: this much of the way toward the ink.
    pub bright: f64,
}

/// `ui.json`: type, layout, motion and keys. Sizes marked "grid" count `grid` px.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Ui {
    pub shadow: ShadowUi,
    /// The colours worn, by name in `themes.json`.
    pub theme: String,
    /// The Parallax look the chrome wears (`laptop-liquid27`, `doors11`, `donux`, ...); our colours go over it.
    pub look: String,
    #[serde(rename = "type")]
    pub kind: Type,
    pub tabs: Tabs,
    pub pane: Pane,
    pub prompt: Prompt,
    pub cursor: Cursor,
    pub inlay: InlayUi,
    pub motion: Motion,
    pub backdrop: Backdrop,
    pub wallpaper: Wallpaper,
    pub palette: PaletteUi,
    pub activity: Activity,
    pub splits: Splits,
    pub notify: Notify,
    pub toast: ToastUi,
    pub update: UpdateUi,
    #[serde(rename = "appIcon")]
    pub app_icon: AppIcon,
    pub restore: Restore,
    pub settings: SettingsUi,
    pub scroll: Scroll,
    pub mouse: Mouse,
    pub links: Links,
    pub find: Find,
    pub paste: Paste,
    pub pictures: Pictures,
    pub keyboard: Keyboard,
    /// Action → its bindings, one spec or several (`"mod+k"` or `["mod+k", "f1"]`); `""` leaves it unbound.
    pub keys: BTreeMap<String, Keys>,
    /// The grid every gap, inset and size of the chrome sits on, logical px.
    pub grid: f32,
    /// How big the chrome is drawn for the screen it is on, and when a window counts as tight or wide.
    pub fit: FitUi,
    pub window: WindowUi,
    pub bar: Bar,
    pub menu: MenuUi,
    pub frost: Frost,
    pub wash: Wash,
    pub controls: Controls,
    pub programs: Programs,
    pub derive: Derive,
    /// What the menus call each action and its icon, by its name in `keys`; an action left out keeps its own.
    #[serde(default)]
    pub actions: BTreeMap<String, ActionLook>,
    /// The Rex client: how it reconnects and paces itself, and the other machines the sessions menu offers.
    pub rex: RexUi,
    pub permission: PermissionUi,
}

/// One action's key bindings in `ui.json`: a spec, a list of them, or a spec per system where one system keeps a chord
/// for itself.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Keys {
    One(String),
    Many(Vec<String>),
    PerSystem {
        #[serde(rename = "else")]
        other: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mac: Option<Box<Keys>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        windows: Option<Box<Keys>>,
    },
}

impl Keys {
    /// The specs in order, empty ones (unbound) left out.
    pub fn specs(&self) -> Vec<&str> {
        self.specs_on(std::env::consts::OS)
    }

    /// `specs` as `system` (`std::env::consts::OS`'s words) reads them.
    pub fn specs_on(&self, system: &str) -> Vec<&str> {
        match self {
            Keys::One(s) => vec![s.as_str()],
            Keys::Many(v) => v.iter().map(String::as_str).collect(),
            Keys::PerSystem {
                other,
                mac,
                windows,
            } => {
                let own = match system {
                    "macos" => mac,
                    "windows" => windows,
                    _ => &None,
                };
                match own {
                    Some(own) => own.specs_on(system),
                    None => vec![other.as_str()],
                }
            }
        }
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect()
    }
}

/// An action's words and icon in the menus.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ActionLook {
    pub label: String,
    pub icon: String,
}

/// The chrome's size for the screen (`look::fit`) and the window's room (`look::room`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FitUi {
    /// Each step: a screen at least this wide (logical px) draws the chrome this many times its designed size. The
    /// widest step the screen reaches wins; a screen no step reaches is drawn as designed.
    pub steps: Vec<[f32; 2]>,
    /// The chrome is never drawn smaller or bigger than this many times its designed size.
    pub least: f32,
    pub most: f32,
    /// A window narrower than this many grid units is tight; wider than `wide`, wide.
    pub tight: f32,
    pub wide: f32,
}

/// The window itself.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WindowUi {
    /// A new window's size, logical px.
    pub width: f32,
    pub height: f32,
    /// Between the window's edge and the sheets (grid).
    pub inset: f32,
    /// How much of the frame covers the desktop behind (0..1); 1 is opaque.
    pub opacity: f32,
    /// Blur the desktop behind a see-through frame, where the compositor can.
    pub blur: bool,
    /// The smallest the window may be made, wide and high (grid).
    pub least: [f32; 2],
    /// macOS's own window buttons, which the bar makes room for.
    pub lights: Lights,
    /// Our minimise, maximise and close, drawn where the system's title bar is off (Windows).
    pub caption: Caption,
    /// The system menu bar's own words (macOS, Windows); the rest are the actions' labels.
    pub words: WindowWords,
}

/// The window buttons as Windows 11 draws them: a button's width (logical px, as tall as the bar), its shade of ink
/// under the pointer and pressed, how much of a glyph is left while another window is in use, and close's own red with
/// the glyph on it, and how much of that red is left when pressed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Caption {
    pub width: f32,
    pub hover: f32,
    pub press: f32,
    pub quiet: f32,
    pub close: [Rgb; 2],
    pub close_press: f32,
}

/// macOS's traffic lights as the system draws them (14 wide and 9 apart since macOS 26; 12 and 8 before), logical px: a button's side, the space between two, and the
/// room left after the third before the bar's own buttons. They sit at the bar's inset, centred in its height.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Lights {
    pub size: f32,
    pub gap: f32,
    pub after: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowWords {
    /// The first menu on macOS, named after the app.
    pub app: String,
    pub services: String,
    pub hide: String,
    pub hide_others: String,
    pub show_all: String,
    pub quit: String,
    pub minimize: String,
    pub zoom: String,
}

/// One bar button: an action to run or a menu to open, its icon and what it's called.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BarButton {
    pub icon: String,
    pub label: String,
    /// The action it runs (a name in `keys`).
    #[serde(default)]
    pub act: String,
    /// The menu it opens instead: `sessions`, `activity` or `commands`.
    #[serde(default)]
    pub menu: Option<String>,
}

/// The bar along the window's top.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Bar {
    /// Its height, logical px.
    pub height: f32,
    /// Its inset from the window's sides, logical px.
    pub inset: f32,
    /// Between its buttons (grid).
    pub gap: f32,
    /// A button's size (grid).
    pub button: f32,
    /// A button's corner (grid).
    pub radius: f32,
    /// How milky a button's frost is (0..1).
    pub milk: f32,
    /// The ink wash on a button whose menu is open, under the pointer, and pressed.
    pub lit: f32,
    pub hover: f32,
    pub press: f32,
    /// How far below a button its menu hangs (grid).
    pub drop: f32,
    /// Where the tabs (or the space when they're down the side) go among the buttons; a menu from a button before
    /// them hangs to the right, after them to the left.
    pub strip_at: usize,
    /// The buttons, left to right. The `tabs` action's button shows only while the tabs are down the side.
    pub buttons: Vec<BarButton>,
}

/// macOS's Full Disk Access (`permission.rs`): the list it is given in, the guide beside that, and its words.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PermissionUi {
    /// The address of the list in System Settings.
    pub list: String,
    /// The guide's width and height, its app's icon, and its gaps (grid).
    pub size: [f32; 2],
    pub icon: f32,
    pub gap: f32,
    /// How often it is looked for while it is asked for, and how long System Settings may take to show, ms.
    pub look_ms: u64,
    pub wait_ms: u64,
    pub words: PermissionWords,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PermissionWords {
    pub name: String,
    pub help: String,
    pub granted: String,
    pub asking: String,
    /// The system won't say.
    pub untold: String,
    pub ask: String,
    pub again: String,
    /// What the guide says; `{app}` is the app's name.
    pub drag: String,
    pub leave: String,
}

/// One row of the sessions menu's places for the tabs.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Place {
    pub side: Side,
    pub label: String,
}

/// The settings (`settings/`): every size of the pages, the rail and their controls.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsUi {
    pub welcome: WelcomeUi,
    /// How thick the ring around what the keyboard is on is (grid).
    pub ring: f32,
    /// How tall a line of words is on a page (grid).
    pub line: f32,
    /// How wide the code a phone scans is (grid).
    pub code: f32,
    /// A row on a page, and one in the welcome.
    pub row: RowUi,
    pub welcome_row: RowUi,
    pub rail: RailUi,
    pub page: PageUi,
    pub slider: SliderUi,
    pub number: NumberUi,
    pub switch: SwitchUi,
    pub segment: SegmentUi,
    pub well: WellUi,
    pub button: ButtonUi,
    pub themes: ThemesUi,
    pub ask: AskUi,
}

/// The welcome: a frosted panel of one size on the field, its steps along the top and its buttons along the foot, so
/// that only what a step holds changes (grid).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WelcomeUi {
    /// How much of the window it takes, in the window's own proportions; no wider than `most`, and no lower than
    /// `least` while the window has the room.
    pub share: f32,
    pub most: f32,
    pub least: f32,
    /// How wide a step's words run beside what it holds, and between the two.
    pub words: f32,
    pub gutter: f32,
    /// The least room what it holds needs there; with less, the words go over it.
    pub held: f32,
    /// What the window keeps free around it.
    pub margin: f32,
    pub radius: f32,
    /// Around the steps, and around everything else.
    pub pad: f32,
    pub side: f32,
    /// How tall the steps are.
    pub bar: f32,
    /// The app's mark on the first step.
    pub mark: f32,
    /// A step's title, and the room between a step's parts.
    pub title: f32,
    pub gap: f32,
    /// The themes' cards: how much of them shows.
    pub themes: f32,
    /// How tall the stage is where something new is tried.
    pub practice: f32,
    /// How far a step rises as it comes in.
    pub rise: f32,
    /// The title's line, for one that takes two.
    pub line: f32,
    /// How much the panel's glass takes from what is behind it, and how much of its own colour it lays over.
    pub stain: f32,
    pub body: f32,
    /// How far from the ground to the ink the glass comes out: what stands in for it where there is none.
    pub flat: f32,
}

/// One row of a setting (grid).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RowUi {
    pub height: f32,
    pub pad: f32,
    /// Between its name and its control.
    pub gap: f32,
    pub radius: f32,
    /// The wash of ink on the row under the pointer.
    pub hover: f32,
    /// How wide the names' column is: the controls start right after it. Narrower in a tight window; long for the
    /// choices, whose names are whole sentences.
    pub name: f32,
    pub name_tight: f32,
    pub name_long: f32,
}

/// The settings' rail (grid): insets run top, right, bottom, left.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RailUi {
    pub width: f32,
    pub pad: [f32; 4],
    pub row: f32,
    /// A row's inset, and between its icon and name.
    pub inset: f32,
    pub radius: f32,
    pub gap: f32,
    /// Above and below a group's name.
    pub head: [f32; 2],
}

/// A page of the settings and its cards (grid): insets run top, right, bottom, left.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PageUi {
    pub pad: [f32; 4],
    /// The title's text, its row, and the room under it.
    pub title: f32,
    pub title_row: f32,
    pub title_gap: f32,
    /// A card at its widest, its inset, the room under it, its corner.
    pub card: f32,
    pub card_pad: f32,
    pub card_gap: f32,
    pub card_radius: f32,
    /// How far a card is lifted from the page toward what is raised, in a light theme and a dark one (0..1).
    pub lift: [f32; 2],
    /// The row that opens the Advanced fold, and how far the fold slides in from.
    pub more: f32,
    pub slide: f32,
    /// The app's mark on Updates and about, that row's height, and the version's text.
    pub mark: f32,
    pub about: f32,
    pub version: f32,
    /// A card of more rows than this is made a row at a time, only what is on show.
    pub long: usize,
    /// How far beyond the page's edges rows are still made, so the keyboard walks on into them.
    pub overdraw: f32,
}

/// The slider (grid): its track narrows to `least` where the row is short of room.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SliderUi {
    pub width: f32,
    pub least: f32,
    pub height: f32,
    pub groove: f32,
    /// The mark at the shipped value: wide, high, and how far down it starts.
    pub tick: [f32; 2],
    pub tick_at: f32,
    pub knob: f32,
    /// How many times its size the knob is under the pointer, and pressed.
    pub hover: f32,
    pub press: f32,
}

/// The number field (grid): its least width, and how its minus and plus repeat while held (first after, then every).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NumberUi {
    pub width: f32,
    pub height: f32,
    pub button: f32,
    pub radius: f32,
    pub repeat_ms: [u64; 2],
}

/// The switch (grid).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SwitchUi {
    pub width: f32,
    pub height: f32,
    pub knob: f32,
    pub inset: f32,
    /// How much of the ink an off switch's track has.
    pub rest: f32,
}

/// The shadows of what floats, light and tight: strengths in a light theme and a dark one (0..1).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ShadowUi {
    /// The hairline at the edge; light in a dark theme, where a shadow hardly shows.
    pub ring: [f32; 2],
    /// The tight band right under what floats.
    pub contact: [f32; 2],
    /// The soft one that fades out below, and its blur (px) for a card, tab or sheet, a menu, and a panel over all.
    pub taper: [f32; 2],
    pub blur: [f32; 3],
}

/// The segmented control (grid): its corners outside and inside, and how many choices and letters it takes before a
/// menu reads better.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SegmentUi {
    pub height: f32,
    pub pad: f32,
    pub inset: f32,
    pub radius: [f32; 2],
    pub most: usize,
    pub letters: usize,
}

/// A value's well on a page (grid): its inset, between its words and icon, and its widest.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WellUi {
    pub pad: f32,
    pub gap: f32,
    pub most: f32,
}

/// A button of words on a page (grid), and its scale while pressed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ButtonUi {
    pub height: f32,
    pub pad: f32,
    pub gap: f32,
    pub radius: f32,
    pub press: f32,
}

/// The themes' cards (grid).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThemesUi {
    /// A card's least width, and all of them side by side at most.
    pub least: f32,
    pub most: f32,
    pub gap: f32,
    pub pad: f32,
    pub radius: f32,
    /// The picture's height, corner and inset (up and down, side to side), its text and its lines.
    pub picture: f32,
    pub picture_radius: f32,
    pub picture_pad: [f32; 2],
    pub text: f32,
    pub line: f32,
    /// The name's row, and its inset.
    pub name: f32,
    pub name_inset: f32,
    /// How wide a colour's name is beside its well, where a theme's colours are changed.
    pub colour: f32,
}

/// The one question the settings ask (grid): how far it sits off what opened it, and the scale it grows from.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AskUi {
    pub width: f32,
    pub pad: f32,
    pub radius: f32,
    pub gap: f32,
    pub from: f32,
}

/// Our menus (`menu.rs`): sizes, and what the bar's menus hold.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MenuUi {
    /// A row's height, and a heading's (grid).
    pub row: f32,
    pub head: f32,
    /// A row's inset from the panel's sides, and between its icon, words and keys (grid).
    pub pad_x: f32,
    pub gap: f32,
    /// A row's corner (grid).
    pub radius: f32,
    /// The ink wash on a row under the pointer, and pressed.
    pub hover: f32,
    pub press: f32,
    /// How strong a hairline between groups is, and the room above/below and beside it (grid).
    pub line: f32,
    /// The hairline's thickness, logical px.
    pub line_width: f32,
    pub line_around: [f32; 2],
    /// The icon's box (grid).
    pub icon: f32,
    /// The square targets at a row's end: its own menu, and what ends it (grid).
    pub end: f32,
    /// The panel's narrowest and widest (grid).
    pub width: [f32; 2],
    /// The panel's inset, its corner, and its room from the window's edge (grid).
    pub pad: f32,
    pub corner: f32,
    pub margin: f32,
    /// How tall a list of choices grows before it scrolls, how wide its field is (grid), and past how many it is found
    /// by typing.
    pub list: f32,
    pub field: f32,
    pub most: usize,
    /// How milky the panel's frost is (0..1).
    pub milk: f32,
    /// How much smaller headings and keys are than the text, px.
    pub smaller: f32,
    /// The actions under the sessions menu's heading.
    pub sessions: Vec<String>,
    /// The commands menu's actions, in order; empty lists every action.
    pub commands: Vec<String>,
    /// Where the tabs can go: the order `tabsPlace` moves through, and the sessions menu's rows.
    pub places: Vec<Place>,
    /// The sessions menu's heading, on Rex and on this computer, and the activity menu's heading for idle tabs.
    pub on_rex: String,
    pub on_computer: String,
    pub idle: String,
}

/// The flat milky frost every floating surface wears (`Look::milk`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Frost {
    /// Blur radius, logical px.
    pub blur: f32,
    pub bezel: f32,
    /// Index of refraction; 1 bends nothing.
    pub ior: f32,
    pub dispersion: f32,
    pub shine: f32,
    pub edge: f32,
    pub shadow: f32,
    /// How far the frost's tint goes from the raised hover colour toward the ink.
    pub tint: f64,
    /// How far from the ground to the ink the field is on the whole: what frost over it comes to where there is none.
    pub field: f64,
}

/// Washes of ink: the highlights on frost and field.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Wash {
    /// Every wash is this many times stronger on a light theme.
    pub light: f32,
    /// Parallax's highlight token, dark and light.
    pub highlight: f32,
    pub highlight_light: f32,
    /// What is chosen, or pressed to act, on a page: light theme, dark theme.
    pub raised: [f32; 2],
    /// What holds a value, on any ground; and how much accent is in the ground of what is pressed to act.
    pub well: f32,
    pub act: f32,
}

/// What Parallax still draws for us (the window controls), on our grid.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Controls {
    /// Small, medium and large controls: (height, side padding), grid.
    pub sizes: [[f32; 2]; 3],
    pub gap: f32,
    pub icon: f32,
    /// The smallest target a pointer gets, and how far an overlay sits off what opened it (grid).
    pub touch: f32,
    pub overlay: f32,
    /// Small, medium and large corners (grid).
    pub radius: [f32; 3],
}

/// A tab state by the program's own word (OSC 7501 or Rex).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct State {
    pub state: String,
    /// What the activity menu calls it.
    pub label: String,
    /// Its tile's colour role.
    pub colour: String,
    /// Its icon; empty is a dot.
    pub icon: String,
    /// Whether the dot pings.
    pub pings: bool,
}

/// A program by the command that runs it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Program {
    /// The command that runs it.
    pub name: String,
    /// Other commands that run it (`python3`, `pnpx`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub commands: Vec<String>,
    /// What a screen reader calls it; empty says its command.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
    /// Our glyph, when it wears no mark.
    #[serde(default)]
    pub icon: String,
    /// Its tile's colour: a colour role, or `#rrggbb` for a mark's brand colour.
    pub colour: String,
    /// Its mark: one-colour SVG path data on `view`, filled.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mark: Vec<String>,
    /// The mark's view box (`0 0 24 24`).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub view: String,
    /// Where the mark came from, and under which licence (`NOTICE`).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub from: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub licence: String,
}

impl Program {
    /// Whether `command` runs it.
    pub fn runs(&self, command: &str) -> bool {
        self.name == command || self.commands.iter().any(|c| c == command)
    }
    /// Its mark as an SVG document; `None` when it has none.
    pub fn svg(&self) -> Option<String> {
        (!self.mark.is_empty()).then(|| {
            let paths: String = self
                .mark
                .iter()
                .map(|d| format!("<path d='{d}'/>"))
                .collect();
            format!(
                "<svg xmlns='http://www.w3.org/2000/svg' viewBox='{}'>{paths}</svg>",
                self.view
            )
        })
    }
}

/// The marks we ship, by command (`data/programs/marks.json`, made by `scripts/icons.py`).
pub const DEFAULT_MARKS: &str = include_str!("../../../data/programs/marks.json");

/// The programs that ship with a mark of their own.
pub fn marks() -> &'static [Program] {
    #[derive(Deserialize)]
    struct File {
        programs: Vec<Program>,
    }
    static MARKS: std::sync::OnceLock<Vec<Program>> = std::sync::OnceLock::new();
    MARKS.get_or_init(|| {
        serde_json::from_str::<File>(DEFAULT_MARKS).map_or_else(
            |e| {
                log::warn!("marks: {e}");
                Vec::new()
            },
            |f| f.programs,
        )
    })
}

/// What a tab shows of its program.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Programs {
    /// The states a tab can show; add a row to show a new one.
    pub states: Vec<State>,
    /// The programs we know; anything else wears the `shell`'s row, whose commands are the shells. A row with a `mark`
    /// wears it before any shipped one.
    pub known: Vec<Program>,
    pub shell: Program,
    /// Whether programs wear the marks we ship; off, they wear our glyphs.
    pub marks: bool,
    /// Words that run the command after them and step aside (`sudo`, `env`, `nohup`).
    pub skip: Vec<String>,
    /// Each wrapper's options that take the next word as their value (`sudo -u root`), by the wrapper's name.
    #[serde(default)]
    pub takes: BTreeMap<String, Vec<String>>,
    /// Programs that run another (`node`, `npx`, `uv`): the one they run shows when we know it, else they do.
    pub runners: Vec<String>,
    /// Words a runner takes before what it runs (`npm run`, `uv run`).
    pub verbs: Vec<String>,
    /// The least time between two looks at what a pane is running, ms; looks happen only when it writes.
    pub look_ms: u64,
    /// Contrast a mark's tile keeps against the bar, so a black or ground-coloured brand still shows.
    pub tile_contrast: f64,
    /// A mark's size in its tile, a menu row or a header (grid).
    pub mark_size: f32,
    /// The light a mark may wear on its tile; it wears whichever of this, the ground and the ink reads best.
    pub mark_light: Rgb,
}

/// Where a command line is while we read it (`Programs::command`).
enum Reading {
    /// Nothing yet.
    Start,
    /// Past a word that steps aside (`sudo`): the last such word, and the first word we didn't know, if any.
    Skipped { by: String, first: Option<String> },
    /// Inside a runner (`node`, `npx`).
    Runner(String),
}

impl Programs {
    /// The row for `command`: the person's own mark, then the one we ship, then our glyph; the shell for the rest.
    pub fn of(&self, command: &str) -> &Program {
        let shipped = marks().iter().filter(|_| self.marks);
        self.known
            .iter()
            .filter(|p| !p.mark.is_empty())
            .chain(shipped)
            .chain(&self.known)
            .find(|p| p.runs(command))
            .unwrap_or(&self.shell)
    }
    /// Whether `command` is a program we have a row for (not just some shell or script).
    pub fn knows(&self, command: &str) -> bool {
        self.known.iter().chain(marks()).any(|p| p.runs(command))
    }
    /// Whether a pane with `command` in front runs something: any program the pane didn't begin with (`first`), a
    /// script or a shell included, and one it did begin with that is no shell. Nothing known is a prompt.
    pub fn busy(&self, command: &str, first: bool) -> bool {
        !command.is_empty() && !(first && self.shell.runs(command))
    }
    /// The program that shows of `lines`, the command lines of the one in front and of those that started it: the
    /// first we know (`less` in `git log` is git); none known, whatever is in front.
    pub fn shown(&self, lines: &[Vec<String>]) -> String {
        let mut run = (lines.iter()).map(|l| self.command(l.iter().map(String::as_str)));
        let first = run.next().unwrap_or_default();
        (std::iter::once(first.clone()).chain(run))
            .find(|c| self.knows(c))
            .unwrap_or(first)
    }
    /// The program a title or a program's own word for itself (`claude-code`) is the whole name of, by its command or
    /// its label, past what a program draws before it (`✳ Claude Code`).
    pub fn named(&self, title: &str) -> Option<&str> {
        let title = title.trim_start_matches(|c: char| !c.is_alphanumeric());
        let title = title.trim_end().to_lowercase();
        (self.known.iter().chain(marks()))
            .find(|p| p.runs(&title) || p.label.to_lowercase() == title.replace('-', " "))
            .filter(|_| !title.is_empty())
            .map(|p| p.name.as_str())
    }
    /// A word as a command: its file name, lower case, without `.exe`, then without a script's extension or a version
    /// (`python3.14`) when that is what we know.
    fn word(&self, word: &str) -> String {
        let base = word
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or(word)
            .to_lowercase();
        let base = base.strip_suffix(".exe").unwrap_or(&base).to_owned();
        let script = base
            .rsplit_once('.')
            .filter(|(_, ext)| ext.chars().all(|c| c.is_ascii_alphabetic()))
            .map(|(stem, _)| stem.to_owned());
        let version = base.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.' || c == '-');
        [Some(base.clone()), script, Some(version.to_owned())]
            .into_iter()
            .flatten()
            .find(|w| !w.is_empty() && self.knows(w))
            // A file named by its version (`~/.local/share/claude/versions/2.1.34`) is what a folder over it says.
            .or_else(|| {
                let numbered = !base.is_empty() && version.is_empty();
                let mut over = word.rsplit(['/', '\\']).skip(1).map(str::to_lowercase);
                numbered.then(|| over.find(|w| self.knows(w)))?
            })
            .unwrap_or(base)
    }
    /// The command a command line runs, seen through wrappers (`sudo`, `env X=1`), runners (`node /usr/bin/claude`,
    /// `python -m pytest`, `npx vite`, `npm run dev`), paths and versions. A runner's subcommand we know as one name
    /// (`docker compose`: `docker-compose`) wins. Empty when there is nothing to run.
    pub fn command<'a>(&self, words: impl IntoIterator<Item = &'a str>) -> String {
        let mut words = words.into_iter().filter(|w| !w.is_empty()).peekable();
        let mut at = Reading::Start;
        while let Some(w) = words.next() {
            let option = w.starts_with('-') || w.parse::<f64>().is_ok();
            let setting = w.split_once('=').is_some_and(|(k, _)| !k.contains('/'));
            if let Reading::Skipped { by, .. } = &at
                && self.takes.get(by).is_some_and(|t| t.iter().any(|o| o == w))
            {
                words.next();
                continue;
            }
            if option || (setting && !matches!(at, Reading::Runner(_))) {
                continue;
            }
            let word = self.word(w);
            let has = |list: &[String]| list.contains(&word);
            let inside = matches!(at, Reading::Runner(_));
            // Inside a runner its own verbs (`npm exec`) and the words that step aside are passed over, the runner kept:
            // `sh /usr/bin/command claude` is the `command` script some systems ship, running claude.
            if inside && (has(&self.verbs) || has(&self.skip)) {
                continue;
            }
            if has(&self.skip) {
                at = Reading::Skipped {
                    first: match at {
                        Reading::Skipped { first, .. } => first,
                        Reading::Start | Reading::Runner(_) => None,
                    },
                    by: word,
                };
                continue;
            }
            if has(&self.runners) {
                at = Reading::Runner(word);
                continue;
            }
            if !self.knows(&word) {
                match at {
                    Reading::Runner(runner) => return runner,
                    Reading::Skipped { by, first } => {
                        at = Reading::Skipped {
                            by,
                            first: first.or(Some(word)),
                        };
                        continue;
                    }
                    Reading::Start => {}
                }
            }
            let joined = words
                .peek()
                .map(|next| format!("{word}-{}", self.word(next)));
            return joined.filter(|j| self.knows(j)).unwrap_or(word);
        }
        match at {
            Reading::Runner(runner) => runner,
            Reading::Skipped { first, .. } => first.unwrap_or_default(),
            Reading::Start => String::new(),
        }
    }
    pub fn state(&self, state: &str) -> Option<&State> {
        self.states.iter().find(|s| s.state == state)
    }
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
    /// What it says while a tab's new name is typed, and while a folder is.
    pub rename: String,
    pub go: String,
    /// And while a kind of Rex block is picked.
    pub block: String,
    /// The command that goes to a folder; `{}` is the folder.
    pub cd: String,
    /// How a theme's row reads; `{}` is the theme's name.
    pub theme: String,
    /// How a folder's row reads; `{}` is the folder.
    pub folder: String,
    /// Folders remembered for the palette.
    pub folders: usize,
    /// The caret's width, logical px.
    pub caret: f32,
    /// Actions first in the palette before anything is typed, in this order; those run lately follow.
    pub first: Vec<String>,
    /// Actions that open a second step in the palette, marked with a chevron.
    pub more: Vec<String>,
    /// Rows show their icons.
    pub icons: bool,
    /// The quiet last row's words for changing the lit action's shortcut, and for running it.
    pub change: String,
    pub run: String,
}

/// The activity menu: how long ago each tab changed, at the right of its row.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Activity {
    /// Under a minute.
    pub now: String,
    /// `{}` is the count.
    pub minutes: String,
    pub hours: String,
    pub days: String,
    /// What the filter field says.
    pub filter: String,
}

/// Panes in a tab.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Splits {
    /// How much a key press grows or shrinks a pane, as a share of its run.
    pub step: f32,
    /// The smallest share of its run a pane may be dragged or keyed down to.
    pub least: f32,
}

/// The short word that something happened ("Copied"), at the window's edge.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToastUi {
    /// How long it shows, ms.
    pub ms: u64,
    pub corner: Corner,
    /// The widest it gets (grid); longer words are cut with an ellipsis.
    pub width: f32,
    /// Between it and the window's edge (grid).
    pub margin: f32,
    /// What it says, by what happened; a word left out is never said.
    pub words: std::collections::BTreeMap<String, String>,
}

/// Where along the window's edge: a corner, or the middle of its top or bottom.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Corner {
    TopLeft,
    Top,
    TopRight,
    BottomLeft,
    Bottom,
    BottomRight,
}

/// What the window tells you when you aren't looking.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Notify {
    /// Desktop notifications at all.
    pub desktop: bool,
    /// A bell asks the desktop to point at the window (urgency).
    pub attention: bool,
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
    /// The window, its tabs and folders are looked at this often, and saved if they changed, while it is in front (ms), besides on every change.
    pub every: u64,
}

/// The app's icon (the Dock's on a Mac, and the one in the interface).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AppIcon {
    /// It takes the theme's colours, for any theme but the one Scute comes with.
    pub theme: bool,
}

/// Scute's own updates: a quiet check at start, and the Updates section in Settings. Nothing updates without a click.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateUi {
    /// Whether each start asks GitHub for a newer release.
    pub check: bool,
    /// The GitHub repository releases come from (`owner/name`).
    pub repo: String,
    pub words: UpdateWords,
}

/// What the Updates section says; `{version}` is a release's version, `{why}` a failure in words.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateWords {
    /// The row's name: the version running.
    pub have: String,
    /// Not asked yet this run.
    pub unchecked: String,
    pub checking: String,
    pub current: String,
    /// A newer release is out.
    pub out: String,
    pub updating: String,
    /// Installed; the new one runs from the next start.
    pub updated: String,
    pub failed: String,
    /// The buttons.
    pub check_now: String,
    pub update: String,
    /// The button for a copy the system's packages own: the release page.
    pub page: String,
    pub restart: String,
}

/// How Scute talks to Rex (`crates/session`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RexUi {
    /// Waits before each reconnect attempt, ms; the last one repeats.
    pub backoff_ms: Vec<u64>,
    /// Reconnect attempts before a pane shows it is gone.
    pub attempts: u32,
    /// How long terminal sizes gather before one resize goes to Rex, ms.
    pub resize_batch_ms: u64,
    /// How often we ping the server, ms.
    pub ping_ms: u64,
    /// Silence after which the connection counts as dropped, ms.
    pub silence_ms: u64,
    /// How long the first connection may take before a local shell opens instead, ms.
    pub connect_ms: u64,
    /// How long another machine may take to answer over ssh, ms.
    pub reach_ms: u64,
    /// Whether the terminal colours go to Rex too, so programs that ask see ours (other clients of the session see
    /// them as well).
    pub push_theme: bool,
    /// Where this machine's Rex listens, as a socket path or a `unix://` address; empty is where it listens by itself.
    pub server: String,
    /// Other machines' Rex servers, picked in the sessions menu.
    pub hosts: Vec<Host>,
    /// The sessions menu's words.
    pub words: RexWords,
}

/// What the sessions menu says.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RexWords {
    /// The field on top, filtering the sessions; Enter on no match makes one by that name.
    pub filter: String,
    /// The field when adding a machine.
    pub add_host: String,
    /// The field when renaming a session or a machine.
    pub rename: String,
    /// A new session on a listed machine, under its name.
    pub new_here: String,
    /// The row that starts this machine's Rex when it is installed but not running.
    pub start: String,
    /// The row when Rex isn't installed, and the one under it that fetches it.
    pub missing: String,
    pub install: String,
    /// The row while a machine is being reached.
    pub reaching: String,
    /// Over the machines of the person's ssh config.
    pub saved: String,
    /// Under what ssh said when it failed.
    pub ended: String,
    /// What a right click on a session or machine offers.
    pub rename_row: String,
    pub remove: String,
    pub end: String,
}

/// A machine with a Rex server.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Host {
    /// Its name in the sessions menu.
    pub label: String,
    /// `ssh://[user@]host` (through the system ssh) or `unix:///path/to/server.sock`.
    pub endpoint: String,
}

/// The scrollback and how the view moves through it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Scroll {
    /// Most rows kept above the screen; past it libghostty drops a few hundred at a time.
    pub scrollback: usize,
    /// Most bytes the scrollback may take; 0 is no limit, so the rows alone count.
    pub scrollback_bytes: usize,
    /// Rows the view moves per wheel row.
    pub speed: f32,
    /// Scroll our history by pixels, not whole rows.
    pub smooth: bool,
    /// Show the scrollbar you can grab.
    pub bar: bool,
    /// How wide the strip is that takes hold of the scrollbar (px).
    pub grab: f32,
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
    /// Files dropped on a pane also open a small menu to copy or move them into its folder.
    pub drop_menu: bool,
    /// The modifier that takes the mouse back from a program that reports it (`shift`, `alt`, `ctrl`, `super`).
    pub take_back: String,
    /// What ends a word when a double-click selects one.
    pub word_breaks: String,
    /// How close clicks come to make a double- or triple-click (ms).
    pub click: f32,
    /// How often a selection drag past the edge scrolls a row (ms).
    pub autoscroll: f32,
}

/// Where a web address in the terminal opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LinksIn {
    /// In the split beside the terminal, as `scee` shows it.
    Split,
    /// In the system's browser.
    Browser,
}

/// Links in the terminal: the program's own (OSC 8) and URLs or paths written as text.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Links {
    /// The modifier held to open a link with a click (`ctrl`, `alt`, `shift`, `super`, `mod`).
    pub open: String,
    /// A plain click opens a web address too, where the program doesn't use the mouse itself.
    pub click: bool,
    /// Where a web address opens.
    pub opens: LinksIn,
    /// When a link underlines under the pointer: `held` (when a click would open it) or `always`.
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

/// The keyboard.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Keyboard {
    /// Which Option keys type as Alt on a Mac: `none`, `both`, `left` or `right`.
    pub option_as_alt: String,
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
    /// Which field: 0 is the shipped one; any other number grows another (`Field::from_seed`).
    pub seed: u64,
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
    /// The light from above the frame's top, (light theme, dark theme).
    pub glow: [f32; 2],
    /// How dark the frame's corners go, (light theme, dark theme).
    pub vignette: [f32; 2],
    /// The frame's bottom colour: this much of the way from the frame to the ground.
    pub bottom: f64,
    /// The dots' colour: this much of the way from the frame to the accent.
    pub dot_tone: f64,
    /// The field's shape, each value set by hand here or grown from the seed when left out.
    #[serde(default)]
    pub field: FieldOverride,
    pub shader: Shader,
}

/// What the frame shows under the field: the field alone (as always), or a picture of the person's own.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Field,
    Picture,
}

/// How a picture fills the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Fit {
    /// Fills the window, cropped at `position`.
    Cover,
    /// Whole, on the frame colour.
    Contain,
    /// At its own size, repeated from the top left.
    Tile,
    /// At its own size, at `position`.
    Centre,
}

/// A picture under the frame's field (`wallpaper.rs`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Wallpaper {
    /// `field` is the window as it always was; `picture` shows `file`.
    pub source: Source,
    /// The picture: one in the library (made by "Choose a wallpaper"), or any path.
    pub file: String,
    pub fit: Fit,
    /// Where a cropped or smaller picture sits, 0 to 1 across and down.
    pub position: [f32; 2],
    /// How soft it is, logical px.
    pub blur: f32,
    /// How far it goes toward the frame colour (0..1), so the tabs stay readable.
    pub dim: f32,
    /// Its colour: 1 as it is, 0 grey.
    pub saturation: f32,
    /// How strongly the field's dots and glyphs show over it (0 off, 1 as on the plain frame).
    pub field: f32,
    /// A moving picture moves; it always stops while the window is behind others or under reduce motion.
    pub motion: bool,
    /// The longest side of an imported still, px.
    pub most: u32,
    /// The longest side of a thumbnail, px.
    pub thumb: u32,
    /// A thumbnail's side in settings, grid units.
    pub shelf: f32,
    /// The quality imported stills are saved at (JPEG, 1..100).
    pub quality: u8,
    /// The file kinds the picker offers and a drop takes, by extension.
    pub kinds: Vec<String>,
    /// The file kinds that are films, by extension: played through ffmpeg, as moving pictures are.
    pub films: Vec<String>,
    /// Frames a second a film or moving picture plays at.
    pub fps: f32,
    /// The longest side a film is converted and played at, px.
    pub film_most: u32,
    /// ffmpeg's arguments for reading a film as it plays (before `-i`): threads, hardware decoding (`-hwaccel auto`).
    pub decode: Vec<String>,
    /// How a film is converted, tried in turn until one works: (the copy's extension, ffmpeg's arguments for it).
    pub encoders: Vec<(String, Vec<String>)>,
    /// What the settings row says when a moving picture can't play because there is no ffmpeg.
    pub no_player: String,
}

/// The shader's fixed constants.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Shader {
    /// A glyph's cell (glyph pixels): 5 x 6 drawn, the rest spacing.
    pub cell: [f32; 2],
    /// Blocks per glyph pixel.
    pub glyph_pixel: f32,
    /// How fast glyphs climb the ramp with density.
    pub glyph_gain: f32,
    /// A glyph's strength: the faintest, and what density adds on top.
    pub glyph_tone: [f32; 2],
    /// The most of the frame dots may cover (0..1).
    pub coverage: f32,
}

/// The field's shape. Each is grown from the seed (`Field::from_seed`) unless set here.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FieldOverride {
    pub lattice: Option<[f32; 3]>,
    pub turn: Option<[f32; 2]>,
    pub lacunarity: Option<f32>,
    pub shift: Option<[f32; 2]>,
    pub warp: Option<[f32; 2]>,
    pub drift: Option<[f32; 2]>,
    pub ramp: Option<usize>,
}

/// The field's shape, as the shader takes it.
#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    /// The noise lattice's hash: two scales and an offset.
    pub lattice: [f32; 3],
    /// How far each octave turns, as (cos, sin).
    pub turn: [f32; 2],
    /// How much finer each octave is.
    pub lacunarity: f32,
    /// How far each octave moves.
    pub shift: [f32; 2],
    /// How hard the domain warps, first pass and second.
    pub warp: [f32; 2],
    /// Which way the field drifts (x, y), per unit of `drift`.
    pub drift: [f32; 2],
    /// Which glyph ramp the dense parts are drawn in (`RAMPS`).
    pub ramp: usize,
}

/// Glyph ramps, lightest to densest: ten 5 x 6 glyphs, a bit a pixel, row by row from the top, left pixel highest.
pub const RAMPS: [[u32; 10]; 3] = [
    // . : - = + * # and friends: the shipped one.
    [
        0, 4194304, 4194432, 14336, 459200, 145536, 4897444, 11512810, 20288345, 520838702,
    ],
    // Dots that grow into rings, then blocks.
    [
        0, 4096, 12672, 405504, 469440, 473536, 15255086, 15592896, 15396526, 33554431,
    ],
    // Slashes that cross into hatching.
    [
        0, 4194304, 8521728, 17043521, 581052960, 18157905, 18185553, 22369621, 20615865, 33226431,
    ],
];

impl Field {
    /// The field a seed grows. Seed 0 is the shipped field exactly; any other seed picks every value from a hash
    /// of the seed, within ranges that keep the field a cloud (not stripes, not noise).
    pub fn from_seed(seed: u64) -> Field {
        if seed == 0 {
            return Field {
                lattice: [0.1031, 0.1030, 33.33],
                turn: [0.8, 0.6],
                lacunarity: 2.03,
                shift: [17.1, 9.2],
                warp: [3.5, 3.0],
                drift: [1.0, 0.35],
                ramp: 0,
            };
        }
        // splitmix64: each call a new well-mixed number from the seed, as a fraction in 0..1.
        let mut state = seed;
        let mut next = move || {
            state = state.wrapping_add(0x9e3779b97f4a7c15);
            let mut z = state;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
            ((z ^ (z >> 31)) >> 40) as f32 / (1u64 << 24) as f32
        };
        let mut within = |lo: f32, hi: f32| lo + (hi - lo) * next();
        let angle = within(0.0, std::f32::consts::TAU);
        let lattice = [within(0.08, 0.13), within(0.08, 0.13), within(19.0, 47.0)];
        let turn = within(0.45, 0.85);
        let turn = [turn.cos(), turn.sin()];
        let lacunarity = within(1.9, 2.2);
        let shift = [within(-20.0, 20.0), within(-20.0, 20.0)];
        let warp = [within(2.2, 4.2), within(2.0, 3.6)];
        let ramp = (within(0.0, RAMPS.len() as f32) as usize).min(RAMPS.len() - 1);
        Field {
            lattice,
            turn,
            lacunarity,
            shift,
            warp,
            drift: [angle.cos(), angle.sin()],
            ramp,
        }
    }

    /// The seed's field with what `o` sets by hand.
    pub fn new(seed: u64, o: &FieldOverride) -> Field {
        let f = Field::from_seed(seed);
        Field {
            lattice: o.lattice.unwrap_or(f.lattice),
            turn: o.turn.unwrap_or(f.turn),
            lacunarity: o.lacunarity.unwrap_or(f.lacunarity),
            shift: o.shift.unwrap_or(f.shift),
            warp: o.warp.unwrap_or(f.warp),
            drift: o.drift.unwrap_or(f.drift),
            ramp: o.ramp.unwrap_or(f.ramp).min(RAMPS.len() - 1),
        }
    }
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
    /// The chrome's own size, whatever the terminal's is: larger terminal text makes no larger menus.
    pub chrome: f32,
    /// The terminal's.
    pub size: f32,
    pub row: f32,
    /// Weight of plain grid text, 100 to 900 (400 regular, 500 medium).
    pub weight: f32,
    /// Weight of bold grid text.
    pub bold: f32,
    /// Logical px added to every cell's width (letter spacing); may be negative.
    pub letter: f32,
    /// Logical px the text sits lower in its row (negative: higher).
    pub baseline: f32,
    /// Shape runs so the font's ligatures show (`calt`, `liga`); off keeps one glyph per cell.
    pub ligatures: bool,
    /// OpenType features for the grid, as `ss01` (on) or `zero=0` (off).
    pub features: Vec<String>,
    /// How much faint text (SGR 2) keeps of its colour, 0 to 1.
    pub faint: f32,
    /// Minimum contrast between text and its ground (WCAG ratio, 1 to 21; 1 is off).
    pub contrast: f32,
    /// Underline, strike and box-drawing line thickness in device px; 0 takes it from the font.
    pub stroke: f32,
}
/// The grid's cursor, as it is drawn.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Cursor {
    /// A bar's width, logical px (rounded to device px).
    pub bar: f32,
    /// An underline cursor's height, logical px.
    pub underline: f32,
    /// How much of the row a bar or block fills, 0 to 1 (centred).
    pub height: f32,
    /// Corner radius, logical px.
    pub radius: f32,
    /// A hollow cursor's line, device px.
    pub hollow: f32,
    /// The block's glow: its opacity, 0 to 1, and its blur, logical px.
    pub glow: f32,
    pub blur: f32,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    Left,
    Right,
    Top,
}
/// Where a new tab or split's shell starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StartIn {
    /// In the folder of the pane it was opened from.
    Here,
    Home,
}
/// The tabs: along the top in a row, or down the side in a rail. Sizes in grid units.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Tabs {
    pub side: Side,
    /// A tab's height along the top, and down the side.
    pub height: f32,
    pub side_height: f32,
    /// The widest a tab along the top gets.
    pub max_width: f32,
    /// The narrowest; past it the row scrolls. In a tight window a tab may narrow to `min_width_tight`.
    pub min_width: f32,
    pub min_width_tight: f32,
    /// A tab's inset, left and right, along the top and down the side.
    pub pad: [f32; 2],
    pub side_pad: [f32; 2],
    /// Between a tab's tile, title and close button.
    pub gap: f32,
    /// A tab's corner.
    pub radius: f32,
    /// How milky a quiet tab's frost is, and the active tab's pill (0..1).
    pub milk: f32,
    pub pill: f32,
    /// The ink wash on a quiet tab under the pointer, and pressed.
    pub hover: f32,
    pub press: f32,
    /// How strongly a quiet tab's title shows (0..1).
    pub quiet: f32,
    /// The program's tile, and its corner.
    pub tile: f32,
    pub tile_radius: f32,
    /// A state's dot, logical px.
    pub dot: f32,
    /// The close button, and its wash under the pointer.
    pub close: f32,
    pub close_hover: f32,
    /// The row of tabs along the top: its height and the gap between tabs.
    pub strip: f32,
    pub strip_gap: f32,
    /// The arrow at each end of the tabs while more are there than fit, along the way they go.
    pub more: f32,
    /// The side rail: its width at first, narrowest and widest, its dragged edge, the gap between its tabs.
    pub rail: f32,
    pub rail_min: f32,
    pub rail_max: f32,
    pub rail_edge: f32,
    pub rail_gap: f32,
    /// Closing a tab or window while a program (not a bare shell) runs asks first.
    pub confirm_close: bool,
    /// Where a new tab or split's shell starts.
    pub start_in: StartIn,
    /// How far a pressed tab moves before it is dragged, in grid steps (less is a click).
    pub drag_from: f32,
    /// How much bigger a dragged tab is drawn, lifted off the row.
    pub lift: f32,
    /// A tab let go over a pane of the tab on show lands beside it, as a split, and one held over another tab joins it.
    pub drop_split: bool,
    /// How long it is held there first, ms, and how much of that tab, around its middle, takes it (0..1).
    pub join_ms: u64,
    pub join_middle: f32,
    /// The landing place shown over that pane: the accent at this alpha, this many grid steps in from its edges.
    pub drop_tint: f32,
    pub drop_inset: f32,
    /// A tab let go far from the tabs (or out of the window) opens in a window of its own.
    pub tear_off: bool,
    /// How far from the tabs is far, in grid steps.
    pub tear_off_at: f32,
    /// Closing a tab or pane ends every program in it at once; else they run on in Rex.
    pub end_programs: bool,
    /// How many seconds a closed tab's programs run on (with `endPrograms`), so `reopenTab` brings it back as it was; 0
    /// ends them at once.
    pub keep_closed: f32,
    /// How many closed tabs `reopenTab` can bring back.
    pub reopen: usize,
    /// A waiting agent's choices show under its tab in the activity menu.
    pub answer_here: bool,
    /// What closing asks when a program runs; `{}` is the program.
    pub ask: String,
    /// The answer that closes.
    pub close_anyway: String,
    /// The answer that keeps it.
    pub keep: String,
}
/// Which tabs a pane header button is in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum When {
    #[default]
    Always,
    /// Only a tab of more than one pane, a zoomed one included.
    Split,
}
/// One pane header button: its icon, the action it runs on its pane, its label, and when it is there.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PaneButton {
    pub icon: String,
    pub act: String,
    pub label: String,
    #[serde(default)]
    pub when: When,
}
/// A terminal pane on its sheet. Sizes in grid units unless marked px.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Pane {
    /// Between split panes, logical px.
    pub gap: f32,
    /// The sheet's corner, logical px.
    pub radius: f32,
    /// How much bigger or smaller one step of `zoomIn` / `zoomOut` makes the text.
    pub zoom: f32,
    /// The header row above the terminal.
    pub header: bool,
    /// Narrower than this (grid), its buttons are in the pane's menu, under one button.
    pub fold: f32,
    /// A pane without focus dims, to `dim` (0..1).
    pub rest_dim: bool,
    pub dim: f32,
    /// How much the terminal's own ground covers the frame behind it (0..1); below 1 the field shows through
    /// milky frost. Text and coloured cells stay solid.
    pub opacity: f32,
    /// How milky that frost is (0..1).
    pub frost: f32,
    /// The header's height, the gap between its parts, its inset left and right.
    pub header_height: f32,
    /// The least room the title takes, so the buttons right after it stay put under short titles (grid).
    pub title: f32,
    pub header_gap: f32,
    pub header_pad: [f32; 2],
    /// How long the program's top-row colour must hold before the header takes it, ms: a program that clears its
    /// screen and paints it again shows the cleared row for a frame, and the header must not blink with it.
    pub header_settle_ms: u64,
    /// A header button's size and corner, the gap between buttons (logical px), its wash under the pointer.
    pub button: f32,
    pub button_radius: f32,
    pub button_gap: f32,
    pub button_hover: f32,
    /// The header's buttons, left to right.
    pub buttons: Vec<PaneButton>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Prompt {
    pub caret: String,
    pub glide: f32,
    /// How long the caret shows, then hides (ms); 0 keeps it still.
    pub blink: f32,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InlayUi {
    /// How long a page's load that brought nothing waits for another before it is a refused download, ms.
    pub download_ms: u64,
    /// Where `scee` shows things when its command line (`--in`) doesn't say.
    pub opens: scee::Opens,
    /// The terminal's share of the pane when a split opens beside it for a shown thing (0..1).
    pub share: f32,
    /// Width in cells when the command doesn't say.
    pub cols: u16,
    /// Corner radius of a shown thing, logical px.
    pub radius: f32,
    /// A playing film scrolled off the screen sits in the pane's corner.
    pub follow_film: bool,
    /// That corner film's width in cells.
    pub follow_cols: u16,
    /// Gap between the corner film and the pane's edge, logical px.
    pub follow_gap: f32,
    /// Height of the bar under a film or song (play, scrub, time, sound), logical px.
    pub bar: f32,
    /// Seconds between time updates from a playing film.
    pub tick: f64,
    /// Rows of a table or page drawn at most; the rest says how many more.
    pub max_rows: usize,
    /// The last row of a table that shows less than it holds: the rows shown, then all of them (`{}`, `{}`).
    pub cut: String,
    /// Bytes read from a text, table or diff file at most.
    pub max_bytes: u64,
    /// Bars in a song's waveform.
    pub wave_bars: usize,
    /// Volume a film starts at (0..1).
    pub volume: f64,
    /// How far a key takes a film or song, seconds, and with Shift.
    pub skip: f64,
    pub skip_less: f64,
    /// How much a key makes it louder or quieter (0..1).
    pub volume_step: f64,
    /// How long the keys rest before the command says where they took it, ms.
    pub keys_rest: u64,
    /// How much closer a key brings a picture (times), the closest it gets, and how far a key moves it (a share of
    /// the frame).
    pub zoom_step: f32,
    pub zoom_most: f32,
    pub pan_step: f32,
    /// Films start without sound.
    pub muted: bool,
    /// Films start again at the end.
    pub looping: bool,
    /// Films and songs play as soon as they show.
    pub autoplay: bool,
    /// How strongly a click-to-load placeholder shows its frost (0..1).
    pub frost: f32,
    /// Opacity of the cells' edge an inlay can be dragged by (0..1) while hovered.
    pub edge: f32,
    /// Width of that edge, logical px.
    pub edge_width: f32,
    /// Bytes the cache of remote files keeps at most.
    pub cache_bytes: u64,
    /// What to install when a kind's engine is missing, by kind (`web`, `pdf`, `film`).
    pub missing: BTreeMap<String, String>,
    /// A shown thing's right-click menu, top to bottom.
    pub menu: Vec<InlayMenuRow>,
    /// Space between things in a bar or placeholder, and around a table's cells, logical px.
    pub gap: f32,
    /// Space inside a placeholder, a plot and a page, logical px.
    pub pad: f32,
    /// Thickness of a film's scrub line, logical px.
    pub scrub: f32,
    /// How strongly the unplayed part of the scrub shows (0..1).
    pub unplayed: f32,
    /// The ink wash under a hovered control (0..1).
    pub hover: f32,
    /// Corner radius of a bar button, logical px.
    pub button_radius: f32,
    /// How strong a grade's wash is at the end of its range (0..1).
    pub grade: f32,
    /// What a shown thing says while it waits for its click, and while it comes over from a Rex host.
    pub load: String,
    pub fetching: String,
    /// What a page says until its first picture arrives.
    pub loading: String,
}

/// One row of a shown thing's menu.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct InlayMenuRow {
    pub label: String,
    pub icon: String,
    /// What it does: `copyCommand`, `runAgain`, `putAtPrompt`, `saveCopy`, `copyPicture`, `openWithSystem`,
    /// `always` or `remove`.
    pub does: String,
    /// The kinds that have it (`image`, `film`, ...); empty is every kind.
    #[serde(default)]
    pub kinds: Vec<String>,
}
/// `commands.json`: what each command takes and which inlay draws it. Flags with a range can be dragged.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Command {
    pub does: String,
    pub takes: String,
    pub inlay: String,
    pub flags: BTreeMap<String, Flag>,
    /// Width over height of what it shows before the thing says its own (a film, a page): 0 for a list of rows.
    #[serde(default)]
    pub aspect: f32,
    /// File endings this command shows; `scee` picks the command whose list holds the file's.
    #[serde(default)]
    pub ends: Vec<String>,
    /// Rows `scee` adds under what it shows, for its controls (a film's bar).
    #[serde(default)]
    pub bar: u16,
}
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Flag {
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub of: Option<Vec<String>>,
    /// What it is when the command leaves it out.
    #[serde(default)]
    pub default: Option<serde_json::Value>,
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

/// `shell.json`: the shell kit Scute offers (Starship, Sheldon, plugins), pinned, and the words the offer uses.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShellKit {
    /// Offer the kit on a host's first connect. Off in the twin and tests.
    pub offer: bool,
    pub card: KitCard,
    /// What each found thing is called, by its id (`ohMyZsh`, `starship`…).
    pub names: BTreeMap<String, String>,
    /// The shell new tabs start; empty is the person's own.
    pub command: String,
    /// The prompt Starship draws: `auto` (the Oh My Zsh theme found, if we have its twin, else `scute`), `scute`
    /// (`prompt` and `palette` below, coloured by the theme) or a preset in `data/shell/starship` (`agnoster`).
    pub preset: String,
    /// Starship modules in the order the `scute` prompt shows them.
    pub prompt: Vec<String>,
    /// Starship's colours by part, each a role name (`accent`, `red`…) from the current theme.
    pub palette: BTreeMap<String, String>,
    /// The prompt's last mark, coloured `success` or `error` by the last command.
    pub symbol: String,
    pub plugins: Vec<Plugin>,
    pub tools: Vec<Tool>,
    /// The Recommendations section, top to bottom; "Set up all" installs every one.
    pub recommend: Vec<Recommend>,
    /// Recommendations' row for agents (the welcome's agents step).
    pub agents: AgentsRow,
    /// The row for the skill that tells agents what Scute can do.
    pub skill: AgentsRow,
    /// The rows that add `scee`'s line to a shell's own startup file.
    pub line: LineRow,
    /// Rex: where it is fetched from, and the words of its rows.
    pub rex: RexKit,
    /// Path links open in skink instead of the system's app.
    pub open_files_in_skink: bool,
}

/// One row of Recommendations: a tool from `tools`, what it's called, its icon (ours, or `app:<name>` for a
/// program's own from `data/apps`), and its one-line help, shown on hover.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Recommend {
    pub tool: String,
    pub name: String,
    pub icon: String,
    pub help: String,
}

/// The words of the rows that add `scee`'s line to a startup file. `{line}` and `{file}` are filled in.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LineRow {
    pub help: String,
    pub add: String,
    pub adds: String,
    pub added: String,
    pub theirs: String,
    pub missing: String,
    pub broken: String,
}

/// Rex, by others: fetched from their source on the person's press, never bundled.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RexKit {
    pub terms: String,
    pub page: String,
    /// How often an opened installer is looked after, ms.
    pub watch_ms: u64,
    pub words: RexSetupWords,
    pub pair: PairWords,
    /// By system, as Rust names it (`linux`, `macos`, `windows`).
    pub sources: BTreeMap<String, RexSource>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RexSetupWords {
    pub name: String,
    /// The row's name where there is none yet: what Install fetches.
    pub server: String,
    pub icon: String,
    pub help: String,
    pub looking: String,
    pub missing: String,
    pub fetching: String,
    pub installing: String,
    pub installed: String,
    pub failed: String,
    pub nothing: String,
    pub install: String,
    pub again: String,
    pub page: String,
    pub by: String,
    pub terms: String,
    pub at: String,
    pub folder: String,
    pub ours: String,
    pub remove: String,
    pub removing: String,
    pub kept: String,
}

/// The words of the row that lets a device into this computer's Rex. `{name}`, `{code}` and `{why}` are filled in.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PairWords {
    pub name: String,
    /// Where there is no Rex.
    pub needs: String,
    pub about: String,
    pub open: String,
    pub opening: String,
    pub scan: String,
    pub copy: String,
    pub cancel: String,
    pub asks: String,
    pub allow: String,
    pub refuse: String,
    pub on: String,
    pub off: String,
    pub remove: String,
    pub failed: String,
    pub again: String,
    /// A device that gave no name.
    pub unnamed: String,
}

/// What a fetched Rex file is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RexHow {
    /// A shell script we run.
    Script,
    /// An installer the system opens, for the person to finish.
    Open,
    /// The address is a release list: the file it names is checked against its sha256 and unpacked into
    /// `~/.local/bin`.
    Archive,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RexSource {
    /// HTTPS only; plain HTTP is taken from this computer alone.
    pub url: String,
    pub how: RexHow,
    /// The script's arguments.
    pub args: Vec<String>,
    /// The release list's name for the archive.
    pub file: String,
    /// What to do in the window that opened.
    pub then: String,
    /// Where `rex` is when it is not on the PATH: inside Rex's app, or where an installer puts it.
    pub places: Vec<String>,
    /// `rex`'s own commands that start the server by itself and stop doing so, run where it has them.
    pub boot: Vec<String>,
    pub unboot: Vec<String>,
}

/// Recommendations' row for agents: what it's called, its icon and hover help, and what it says set up or not.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AgentsRow {
    pub name: String,
    pub icon: String,
    pub help: String,
    pub on: String,
    pub off: String,
}

/// The words on the first-connect row. `{found}` and `{shell}` are filled in.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KitCard {
    pub found: String,
    /// When nothing but the shell itself is found.
    pub plain: String,
    pub pitch: String,
    pub switch: String,
    pub later: String,
    /// While the kit downloads and installs.
    pub working: String,
    /// When it couldn't; `{why}` is filled in.
    pub failed: String,
    /// The card's one button for everything, and its link to the settings section.
    pub set_up: String,
    pub more: String,
    /// Recommendations' words: the button for all, each row's buttons and its state (`{version}` filled in).
    pub set_up_all: String,
    /// What the row of `set_up_all` is called.
    pub all: String,
    pub install: String,
    pub add: String,
    pub remove: String,
    pub installed: String,
    /// On PATH from elsewhere.
    pub theirs: String,
    pub missing: String,
    pub update: String,
    /// Between found things.
    pub join: String,
}

/// A zsh plugin Sheldon loads from GitHub at a pinned tag.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Plugin {
    pub name: String,
    /// `owner/repo`.
    pub github: String,
    pub tag: String,
    /// What it does, in one plain line.
    pub about: String,
    pub licence: String,
    pub on: bool,
}

/// A program the kit installs from a release archive, checked against its sha256.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Tool {
    pub name: String,
    pub version: String,
    pub licence: String,
    /// By platform, `os-arch` as Rust names them (`linux-x86_64`, `macos-aarch64`).
    pub assets: BTreeMap<String, Asset>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Asset {
    pub url: String,
    pub sha256: String,
}

const WINDOWS_RESERVED: [&str; 22] = [
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// A tool name the kit may join paths with: one plain component. Anything else (`../x`, `/abs`, a
/// separator) would let a config patch aim the kit's writes and `remove_dir_all`s outside its folder.
pub fn tool_name_ok(name: &str) -> bool {
    // Windows treats these as devices whatever the extension (`nul.txt`), and drops a trailing dot or space.
    let stem = name.split('.').next().unwrap_or_default();
    !name.is_empty()
        && name != "."
        && name != ".."
        && !name.ends_with(['.', ' '])
        && !WINDOWS_RESERVED
            .iter()
            .any(|r| r.eq_ignore_ascii_case(stem))
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// Everything the app reads at start.
#[derive(Clone, Debug, PartialEq)]
pub struct Design {
    pub themes: Vec<Theme>,
    pub ui: Ui,
    pub commands: BTreeMap<String, Command>,
    pub trust: Trust,
    pub icons: Icons,
    pub shell: ShellKit,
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
        // Through the store's one validation (`too_big`, `CANNOT`), so a design this entry point
        // builds is a design the store would have accepted too.
        let texts = [themes, ui, commands, trust, icons, DEFAULT_SHELL];
        let mut values: [serde_json::Value; 6] = std::array::from_fn(|_| serde_json::Value::Null);
        for (value, text) in values.iter_mut().zip(texts) {
            *value = serde_json::from_str(text)?;
        }
        crate::store::build(&values)
    }
    pub fn theme(&self, name: &str) -> Option<&Theme> {
        self.themes.iter().find(|t| t.name == name)
    }
}

/// The host of an address as a browser reads it, which is what trust rules are kept under: lower case, punycode,
/// without user info, port or a trailing dot.
pub fn host_of(address: &str) -> Option<String> {
    let url = url::Url::parse(address).ok()?;
    let host = url.host_str()?.trim_end_matches('.');
    (!host.is_empty()).then(|| host.to_owned())
}

impl Trust {
    /// The rules for `host`: its overrides on top of the defaults. A host typed by hand in another spelling
    /// (`EVIL.com`, `Müller.de`) is the same host; a name with more than a host in it only matches as written.
    pub fn rules_for(&self, host: &str) -> TrustRules {
        let d = &self.rules;
        let typed = || {
            self.hosts.iter().find_map(|(name, o)| {
                let bare = !name.contains(['@', '/', '\\', '?', '#']);
                (bare && host_of(&format!("http://{name}")).as_deref() == Some(host)).then_some(o)
            })
        };
        let Some(o) = self.hosts.get(host).or_else(typed) else {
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

/// What Shift makes of each symbol key (US). A system reports such a press as the symbol with Shift already spent, so
/// Ctrl+Shift+, comes in as Ctrl+<.
const SHIFTED: &[(&str, &str)] = &[
    ("~", "`"),
    ("!", "1"),
    ("@", "2"),
    ("#", "3"),
    ("$", "4"),
    ("%", "5"),
    ("^", "6"),
    ("&", "7"),
    ("*", "8"),
    ("(", "9"),
    (")", "0"),
    ("_", "-"),
    ("+", "="),
    ("{", "["),
    ("}", "]"),
    ("|", "\\"),
    (":", ";"),
    ("\"", "'"),
    ("<", ","),
    (">", "."),
    ("?", "/"),
];

impl Chord {
    /// This chord by the key's own name: a symbol Shift made (`<`) is its key with Shift (`shift+,`). A binding and a
    /// press both go through here, so either spelling matches.
    pub fn by_key(self) -> Chord {
        match SHIFTED.iter().find(|(s, _)| *s == self.key) {
            Some((_, key)) => Chord {
                shift: true,
                key: (*key).to_owned(),
                ..self
            },
            None => self,
        }
    }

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
        Some(c.by_key())
    }

    /// The spec `parse` reads back as this chord, in the portable `mod` form when it fits so one file serves
    /// every platform.
    pub fn spec(&self, platform: Platform) -> String {
        let c = self;
        let parts = match platform {
            Platform::Other if c.ctrl && c.shift => [
                (true, "mod"),
                (c.alt, "shift"),
                (c.super_, "super"),
                (false, ""),
            ],
            Platform::Mac if c.super_ => [
                (true, "mod"),
                (c.ctrl, "ctrl"),
                (c.alt, "alt"),
                (c.shift, "shift"),
            ],
            _ => [
                (c.ctrl, "ctrl"),
                (c.alt, "alt"),
                (c.shift, "shift"),
                (c.super_, "super"),
            ],
        };
        parts
            .iter()
            .filter(|(on, _)| *on)
            .map(|(_, m)| *m)
            .chain([c.key.as_str()])
            .collect::<Vec<_>>()
            .join("+")
    }
}

/// Where an action's keys work, when only in one place: the first part of its name in `ui.json` `keys` (`film.back`
/// works in a film's panel, `panel.leave` in every panel with keys of its own). `None`: everywhere.
pub fn place(action: &str) -> Option<&str> {
    action.split_once('.').map(|(place, _)| place)
}

impl Ui {
    /// Every key binding as (action, chord), an action once per binding in order. Bindings that don't parse are
    /// left out and named in the error list.
    pub fn chords(&self, platform: Platform) -> (Vec<(String, Chord)>, Vec<String>) {
        let mut bad = Vec::new();
        let ok = self
            .keys
            .iter()
            .flat_map(|(action, keys)| keys.specs().into_iter().map(move |spec| (action, spec)))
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

#[cfg(test)]
mod tests {
    use super::*;

    /// A press as the system reports it finds its binding, however either is spelled.
    #[test]
    fn a_shifted_symbol_is_its_key_with_shift() {
        // (binding, the press's modifiers without Shift and its key, a hit on Linux)
        let rows = [
            ("mod+,", "<", true),
            ("mod+]", "}", true),
            ("mod+=", "+", true),
            ("mod++", "+", true),
            ("mod+1", "!", true),
            ("ctrl+<", "<", true),
            ("ctrl+shift+,", "<", true),
            ("ctrl+,", "<", false),
            ("mod+.", "<", false),
        ];
        for (spec, key, hit) in rows {
            let press = Chord {
                ctrl: true,
                key: key.to_owned(),
                ..Chord::default()
            };
            let bound = Chord::parse(spec, Platform::Other).unwrap();
            assert_eq!(bound == press.by_key(), hit, "{spec} by {key}");
        }
    }

    #[test]
    fn each_system_has_its_own_chords() {
        let ui = Design::defaults().unwrap().ui;
        // (action, Linux, macOS (each of its chords), Windows)
        let rows = [
            ("nextTab", "mod+tab", "ctrl+tab", "mod+tab"),
            (
                "prevTab",
                "mod+shift+tab",
                "ctrl+shift+tab",
                "ctrl+shift+pageup",
            ),
            ("fullscreen", "f11", "ctrl+cmd+f", "f11"),
            (
                "releaseKeys",
                "ctrl+shift+escape",
                "ctrl+shift+escape",
                "ctrl+alt+escape",
            ),
            ("copy", "mod+c", "mod+c", "mod+c"),
            ("interface", "mod+e", "mod+, mod+e", "mod+e"),
            ("shortcuts", "mod+,", "mod+/", "mod+,"),
        ];
        for (action, linux, mac, windows) in rows {
            let on = |system| ui.keys[action].specs_on(system);
            assert_eq!(
                (on("linux"), on("macos"), on("windows")),
                (vec![linux], mac.split(' ').collect(), vec![windows]),
                "{action}"
            );
        }
    }

    #[test]
    fn specs_round_trip() {
        let design = Design::defaults().unwrap();
        let bundled = (design.ui.keys.values())
            .flat_map(|k| ["linux", "macos", "windows"].map(|system| k.specs_on(system)))
            .flatten();
        let extra = [
            "ctrl+c",
            "alt+x",
            "shift+tab",
            "ctrl+shift+escape",
            "super+k",
        ];
        for spec in bundled.chain(extra) {
            for platform in [Platform::Mac, Platform::Other] {
                let chord = Chord::parse(spec, platform).unwrap();
                let back = chord.spec(platform);
                assert_eq!(
                    Chord::parse(&back, platform),
                    Some(chord),
                    "{platform:?}: {spec} -> {back}"
                );
                if spec.starts_with("mod") {
                    assert_eq!(back, spec, "{platform:?}");
                }
            }
        }
    }

    #[test]
    fn tool_names_are_one_plain_folder() {
        let rows = [
            ("starship", true),
            ("my-tool_2.0", true),
            ("", false),
            (".", false),
            ("..", false),
            ("../x", false),
            ("/abs", false),
            ("a/b", false),
            ("a\\b", false),
            ("a b", false),
            ("tool.", false),
            ("con", false),
            ("NUL", false),
            ("nul.txt", false),
            ("Com1.exe", false),
            ("lpt9", false),
            ("com0", true),
            ("console", true),
        ];
        for (name, ok) in rows {
            assert_eq!(tool_name_ok(name), ok, "{name:?}");
        }
    }

    #[test]
    fn keys_one_or_many() {
        let rows: [(&str, &[&str]); 4] = [
            (r#""mod+k""#, &["mod+k"]),
            (r#""""#, &[]),
            (r#"["mod+k", "", "f1"]"#, &["mod+k", "f1"]),
            ("[]", &[]),
        ];
        for (json, want) in rows {
            let keys: Keys = serde_json::from_str(json).unwrap();
            assert_eq!(keys.specs(), want, "{json}");
        }
    }
}
