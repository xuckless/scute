//! The app's icon in the theme's colours. scripts/brand.py draws it once with its colours open (`scute-cook.svg`), and
//! `cook` fills them in. The theme Scute comes with keeps the brand's own colours. It shows in the welcome and the
//! about page, and while Scute runs in a Mac's Dock (the file in Applications is signed, so it is never changed) and in
//! Windows' taskbar (`taskbar`).

#[cfg(windows)]
mod taskbar;

use crate::live::{self, Live};
#[cfg(windows)]
use parallax::gpui::Window;
use parallax::gpui::{App, Global, Image, ImageFormat, Img, Task, img};
use scute_config::{Design, Rgb, Theme, mix};
use std::sync::{Arc, LazyLock};
use std::time::Duration;

const BRAND: &str = include_str!("../../../assets/brand/scute.svg");
const OPEN: &str = include_str!("../../../assets/brand/scute-cook.svg");

/// How long the theme rests before the icon follows: a colour held changes it many times a second.
const REST: Duration = Duration::from_millis(300);

/// A colour of the theme.
type Pick = fn(&Theme) -> Rgb;

/// Each open colour of the drawing: the one it starts from, the one it goes toward, and how far.
const SLOTS: &[(&str, Pick, Pick, f64)] = &[
    ("{top}", |t| t.ground, |_| Rgb([255; 3]), 0.07),
    ("{bottom}", |t| t.ground, |_| Rgb([0; 3]), 0.12),
    ("{first}", |t| t.accent, |t| t.ink, 0.25),
    ("{second}", |t| t.accent, |t| t.accent, 0.),
    ("{third}", |t| t.accent, |t| t.magenta, 0.7),
    ("{cursor}", |t| t.ink, |t| t.ink, 0.),
];

fn cook(theme: &Theme) -> String {
    SLOTS
        .iter()
        .fold(OPEN.to_owned(), |svg, (slot, from, to, far)| {
            svg.replace(slot, &mix(from(theme), to(theme), *far).hex())
        })
}

/// The theme the icon is cooked in; none for the brand's own colours.
fn wears<'a>(design: &'a Design, shipped: Option<&Theme>) -> Option<&'a Theme> {
    let theme = design.theme(&design.ui.theme)?;
    (design.ui.app_icon.theme && Some(theme) != shipped).then_some(theme)
}

/// The icon as it is now.
struct Worn {
    theme: Option<Theme>,
    image: Arc<Image>,
    /// What the windows wear in the taskbar; none for the program's own icon.
    #[cfg(windows)]
    icons: Option<taskbar::Icons>,
    _rest: Task<()>,
}
impl Global for Worn {}

fn image(svg: String) -> Arc<Image> {
    Arc::new(Image::from_bytes(ImageFormat::SVG, svg.into_bytes()))
}

/// The icon, sharp at any size.
pub fn shown(cx: &App) -> Img {
    static SHIPPED: LazyLock<Arc<Image>> = LazyLock::new(|| image(BRAND.to_owned()));
    img(cx
        .try_global::<Worn>()
        .map_or_else(|| SHIPPED.clone(), |w| w.image.clone()))
}

/// Keeps the icon in step with the theme.
pub fn follow(cx: &mut App) {
    cx.set_global(Worn {
        theme: None,
        image: image(BRAND.to_owned()),
        #[cfg(windows)]
        icons: None,
        _rest: Task::ready(()),
    });
    wear(cx);
    cx.observe_global::<Live>(|cx| {
        let rest = cx.background_executor().timer(REST);
        let task = cx.spawn(async move |cx| {
            rest.await;
            cx.update(wear)
        });
        cx.global_mut::<Worn>()._rest = task;
    })
    .detach();
}

fn wear(cx: &mut App) {
    static SHIPPED: LazyLock<Option<Theme>> =
        LazyLock::new(|| Design::defaults().ok()?.themes.into_iter().next());
    let theme = wears(live::design(cx), SHIPPED.as_ref()).cloned();
    if cx.global::<Worn>().theme == theme {
        return;
    }
    let svg = theme.as_ref().map(cook);
    #[cfg(target_os = "macos")]
    dock(svg.as_deref());
    #[cfg(windows)]
    wear_taskbar(svg.as_deref(), cx);
    let worn = cx.global_mut::<Worn>();
    worn.image = image(svg.unwrap_or_else(|| BRAND.to_owned()));
    worn.theme = theme;
    cx.refresh_windows();
}

/// Gives every window the icon in the taskbar; none for the program's own.
#[cfg(windows)]
fn wear_taskbar(svg: Option<&str>, cx: &mut App) {
    let icons = svg.and_then(|svg| taskbar::Icons::drawn(svg, cx));
    // The ones before go only once no window wears them.
    let _before = std::mem::replace(&mut cx.global_mut::<Worn>().icons, icons);
    for window in cx.windows() {
        let _ = window.update(cx, |_, window, cx| dress(window, cx));
    }
}

/// Gives a window the icon as it is now.
#[cfg(windows)]
pub fn dress(window: &Window, cx: &App) {
    taskbar::put(cx.global::<Worn>().icons.as_ref(), window);
}

/// Shows the icon in the Dock until Scute quits; none for the app's own.
#[cfg(target_os = "macos")]
fn dock(svg: Option<&str>) {
    use objc2::{AnyThread, MainThreadMarker};
    use objc2_app_kit::{NSApplication, NSImage};
    use objc2_foundation::NSData;

    /// The drawing's own box, and the Mac's: the icon fills 824 of 1024, see-through around it. Twice the size a Dock
    /// draws at most, and no more: macOS keeps the pixels, 64 MB of them at 1024 points.
    const BOX: &str = r#"viewBox="0 0 256 256" width="256" height="256""#;
    const MAC: &str = r#"viewBox="-31.068 -31.068 318.136 318.136" width="256" height="256""#;

    let Some(main) = MainThreadMarker::new() else {
        return;
    };
    let image = svg.and_then(|svg| {
        let data = NSData::with_bytes(svg.replacen(BOX, MAC, 1).as_bytes());
        NSImage::initWithData(NSImage::alloc(), &data)
    });
    // SAFETY: AppKit documents that no image gives the app its own icon back.
    unsafe { NSApplication::sharedApplication(main).setApplicationIconImage(image.as_deref()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every theme fills every open colour; only another theme than Scute's own, and only when asked, is cooked.
    #[test]
    fn the_icon_wears_the_theme() -> Result<(), serde_json::Error> {
        let mut design = Design::defaults()?;
        let shipped = design.themes.first().cloned();
        for theme in &design.themes {
            let svg = cook(theme);
            assert!(!svg.contains('{'), "{}", theme.name);
            assert!(svg.contains(&theme.accent.hex()), "{}", theme.name);
        }
        let other = design.themes[1].name.clone();
        let own = design.themes[0].name.clone();
        for (what, name, follows, cooked) in [
            ("Scute's own", &own, true, false),
            ("another", &other, true, true),
            ("another, not asked", &other, false, false),
        ] {
            design.ui.theme = name.clone();
            design.ui.app_icon.theme = follows;
            assert_eq!(wears(&design, shipped.as_ref()).is_some(), cooked, "{what}");
        }
        design.themes[0].accent = design.themes[1].accent;
        (design.ui.theme, design.ui.app_icon.theme) = (own, true);
        let changed = wears(&design, shipped.as_ref());
        assert!(changed.is_some(), "its own with another accent");
        Ok(())
    }
}
