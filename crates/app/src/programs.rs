//! What a tab's program is: its state, its glyph, mark and tile, and its own icon.

use crate::look::{Look, hsla};
use parallax::gpui::{
    AnyElement, CornerShape, Div, ElementId, Hsla, Image, ImageFormat, IntoElement, ObjectFit,
    ParentElement, SharedString, Styled, div, img, px, svg, transparent_black,
};
use parallax::icons::icon;
use parallax::motion::chain::AnimateExt as _;
use parallax::prelude::*;
use parallax_style::aliases::{LoopExt as _, PING};
use seesaw_config::{Programs, Rgb, State, contrast, legible};
use std::path::{Path, PathBuf};
use std::sync::Arc;

// Tab states and known programs are data: `ui.json` `programs` (`seesaw_config::Programs`); the marks we ship are
// `data/programs/marks.json` (`scripts/icons.py`).

/// What a menu row or header calls a program's sign: `@command` for its mark, else our glyph's name.
pub fn glyph(programs: &Programs, command: &str) -> SharedString {
    let p = programs.of(command);
    if p.mark.is_empty() {
        p.icon.clone().into()
    } else {
        format!("@{command}").into()
    }
}

/// A sign drawn one colour (`glyph`): a program's mark at `programs.markSize`, or our glyph.
pub fn sign(look: &Look, glyph: &str, colour: Hsla) -> AnyElement {
    let mark = glyph
        .strip_prefix('@')
        .and_then(|c| look.ui.programs.of(c).svg());
    match mark {
        Some(mark) => svg()
            .data(mark.as_bytes())
            .flex_none()
            .size(look.g(look.ui.programs.mark_size))
            .text_color(colour)
            .into_any_element(),
        None => icon(SharedString::from(glyph.to_owned()))
            .color(colour)
            .into_any_element(),
    }
}

/// The tile a pane wears in its tab: its state; else the program's own icon (`app_icon`), its mark on its brand
/// colour, or our glyph on its colour role. `ping` names a pinging state's loop.
pub fn tile(
    look: &Look,
    command: &str,
    state: Option<&State>,
    own: Option<Arc<Image>>,
    ping: impl Into<ElementId>,
) -> Div {
    let (r, tb, programs) = (&look.roles, &look.ui.tabs, &look.ui.programs);
    let program = programs.of(command);
    let colour = state.map_or(&program.colour, |s| &s.colour);
    let brand = Rgb::parse(colour);
    // A brand colour keeps `tileContrast` against the ground, so a black or ground-coloured one still shows.
    let fill = brand.map_or_else(
        || r.named(colour),
        |c| {
            legible(
                c,
                r.ground,
                r.ink,
                programs.tile_contrast,
                look.ui.derive.walk,
            )
        },
    );
    let ink = match (state, brand) {
        (None, Some(_)) => [programs.mark_light, r.ground, r.ink]
            .into_iter()
            .max_by(|a, b| contrast(*a, fill).total_cmp(&contrast(*b, fill)))
            .unwrap_or(r.ground),
        (None, None) if program.icon == programs.shell.icon => r.ink2,
        _ => r.ground,
    };
    let inner = match state {
        Some(s) if !s.icon.is_empty() => icon(SharedString::from(s.icon.clone()))
            .color(hsla(ink))
            .into_any_element(),
        Some(s) => div()
            .relative()
            .size(px(tb.dot))
            .when(s.pings, |d| {
                d.child(
                    div()
                        .absolute()
                        .inset_0()
                        .rounded_full()
                        .bg(hsla(ink))
                        .animate(ping)
                        .animate_loop(&PING),
                )
            })
            .child(div().relative().size_full().rounded_full().bg(hsla(ink)))
            .into_any_element(),
        None => sign(look, &glyph(programs, command), hsla(ink)),
    };
    div()
        .relative()
        .flex_none()
        .size(look.g(tb.tile))
        .rounded(look.g(tb.tile_radius))
        .corner_shape(CornerShape::Continuous)
        .bg(hsla(fill))
        .flex()
        .items_center()
        .justify_center()
        .map(|d| match own.filter(|_| state.is_none()) {
            Some(image) => d
                .bg(transparent_black())
                .child(img(image).size_full().object_fit(ObjectFit::Contain)),
            None => d.child(inner),
        })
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
