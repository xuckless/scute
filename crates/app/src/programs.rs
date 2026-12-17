//! What a tab's program is: its state, its glyph and tile, and its own icon.

use parallax::gpui::{Image, ImageFormat};
use seesaw_config::{Rgb, Roles};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Tab states by the program's own word (OSC 7501 or Rex): (state, what the activity menu calls it, colour, icon,
/// pings). An empty icon is a dot. Add a row to show a new state.
pub const STATES: &[(&str, &str, fn(&Roles) -> Rgb, &str, bool)] = &[
    ("working", "Working", |r| r.accent, "", true),
    ("blocked", "Waiting for you", |r| r.yellow, "", true),
    ("error", "Stopped", |r| r.red, "x", false),
    ("done", "Done", |r| r.green, "check", false),
    ("rang", "Rang the bell", |r| r.accent, "", true),
];

/// A program by the first word of its tab title: (name, icon, its tile's colour). Anything else is a shell. Add a row
/// to know a program.
pub const PROGRAMS: &[(&str, &str, fn(&Roles) -> Rgb)] = &[
    ("claude", "sparkle", |r| r.red),
    ("codex", "sparkle", |r| r.cyan),
    ("vim", "pen", |r| r.green),
    ("nvim", "pen", |r| r.green),
    ("hx", "pen", |r| r.magenta),
    ("htop", "pulse", |r| r.magenta),
    ("btop", "pulse", |r| r.magenta),
    ("top", "pulse", |r| r.magenta),
    ("ssh", "globe", |r| r.blue),
    ("git", "branch", |r| r.yellow),
    ("lazygit", "branch", |r| r.yellow),
    ("python", "code", |r| r.blue),
    ("node", "code", |r| r.green),
    ("npm", "package", |r| r.green),
    ("cargo", "package", |r| r.yellow),
    ("man", "book", |r| r.cyan),
];
pub const SHELL: (&str, &str, fn(&Roles) -> Rgb) = ("", "terminal", |r| r.raised_hover);

/// What a tab title runs: its first word, as the programs table and the app icons name it.
pub fn first_word(title: &str) -> String {
    title
        .split_whitespace()
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase()
}

pub fn program(title: &str) -> (&'static str, &'static str, fn(&Roles) -> Rgb) {
    let first = first_word(title);
    PROGRAMS
        .iter()
        .find(|(n, ..)| *n == first)
        .copied()
        .unwrap_or(SHELL)
}

/// The icons we ship for programs that have their own (the owner's skink). Add a row with its file in `data/apps`.
pub const APP_ICONS: &[(&str, &[u8])] =
    &[("skink", include_bytes!("../../../data/apps/skink.svg"))];

/// A program's own icon, the way a dock finds it: the person's own file first (`~/.config/seesaw/apps/<name>.svg`
/// or `.png`), then one we ship, then the one its desktop entry names in the icon theme. `None`: it wears our glyph.
pub fn app_icon(name: &str) -> Option<Arc<Image>> {
    let home = PathBuf::from(std::env::var_os("HOME")?);
    let xdg = |var: &str, fallback: &str| {
        std::env::var_os(var).map_or_else(|| home.join(fallback), PathBuf::from)
    };
    let (config, data) = (
        xdg("XDG_CONFIG_HOME", ".config"),
        xdg("XDG_DATA_HOME", ".local/share"),
    );
    let load = |path: &Path| {
        let format = match path.extension()?.to_str()? {
            "svg" => ImageFormat::Svg,
            "png" => ImageFormat::Png,
            _ => return None,
        };
        Some(Arc::new(Image::from_bytes(
            format,
            std::fs::read(path).ok()?,
        )))
    };
    let own = ["svg", "png"]
        .iter()
        .find_map(|ext| load(&config.join(format!("seesaw/apps/{name}.{ext}"))));
    let shipped = || {
        APP_ICONS
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, bytes)| Arc::new(Image::from_bytes(ImageFormat::Svg, bytes.to_vec())))
    };
    // The desktop entry whose `Exec` runs this program names its icon; the theme (hicolor, then pixmaps) has the file.
    let shares = [
        data.clone(),
        data.join("flatpak/exports/share"),
        "/var/lib/flatpak/exports/share".into(),
        "/usr/share".into(),
    ];
    let themed = || {
        let icon = shares.iter().find_map(|share| {
            std::fs::read_dir(share.join("applications"))
                .ok()?
                .flatten()
                .find_map(|entry| {
                    let text = std::fs::read_to_string(entry.path()).ok()?;
                    let field = |key: &str| {
                        text.lines()
                            .find_map(|l| l.strip_prefix(key))
                            .map(str::trim)
                    };
                    let exec = field("Exec=")?.split_whitespace().next()?;
                    (Path::new(exec).file_name()? == name)
                        .then(|| field("Icon=").map(str::to_owned))?
                })
        })?;
        if Path::new(&icon).is_absolute() {
            return load(Path::new(&icon));
        }
        let icon = icon.as_str();
        let sizes = [
            "scalable", "512x512", "256x256", "128x128", "64x64", "48x48",
        ];
        shares
            .iter()
            .flat_map(|share| {
                sizes.iter().flat_map(move |size| {
                    ["svg", "png"]
                        .map(|ext| share.join(format!("icons/hicolor/{size}/apps/{icon}.{ext}")))
                })
            })
            .chain(
                ["svg", "png"].map(|ext| PathBuf::from(format!("/usr/share/pixmaps/{icon}.{ext}"))),
            )
            .find_map(|path| load(&path))
    };
    own.or_else(shipped).or_else(themed)
}
