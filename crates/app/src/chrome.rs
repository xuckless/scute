//! What each system draws of the window, and where the app's menus live. macOS keeps its own traffic lights (the
//! bar leaves them an exact gap) and its menu bar at the top of the screen. Windows draws its own title bar, with
//! its own buttons and its menu bar under it, as every Windows app has them. Linux has our bar and our buttons.

use crate::live;
use crate::shell::ACTIONS;
use parallax::gpui::{
    Action, App, Menu, MenuItem, OsAction, Pixels, Point, SystemMenuType, WindowOptions, point, px,
};
use parallax::widgets::WindowChrome;
use seesaw_config::walk::{DEFAULT_SETTINGS, Settings as Meta};
use seesaw_config::{Bar, Lights};

/// Who draws the window's frame on this system.
pub const CHROME: WindowChrome = if cfg!(target_os = "windows") {
    WindowChrome::Native
} else {
    WindowChrome::Client
};

/// An app action picked from the system's menu bar, by its name in `ui.json` `keys`.
#[derive(Clone, PartialEq, Action)]
#[action(namespace = seesaw, no_json)]
pub struct Run(pub &'static str);

/// Ends the app, from the system's menu bar.
#[derive(Clone, PartialEq, Action)]
#[action(namespace = seesaw, no_json)]
pub struct Quit;

/// The actions the system knows by a name of its own, so its Edit menu and its keys treat them as it does anywhere.
const OS: &[(&str, OsAction)] = &[
    ("copy", OsAction::Copy),
    ("paste", OsAction::Paste),
    ("selectAll", OsAction::SelectAll),
];

/// Where the first traffic light goes: at the bar's inset, centred in the bar's height.
pub fn lights_at(lights: &Lights, bar: &Bar) -> Point<Pixels> {
    point(px(bar.inset), px(((bar.height - lights.size) / 2.).max(0.)))
}

/// How far from the window's edge the bar's own buttons start on macOS: past the three lights and the room after.
pub fn lights_room(lights: &Lights, bar: &Bar) -> Pixels {
    px(bar.inset + 3. * lights.size + 2. * lights.gap + lights.after)
}

/// The room our bar leaves at its end. Parallax's title bar pads its end only on Linux (where its own window buttons
/// sit); elsewhere the last button would touch the window's edge, so the bar pads itself by its inset.
pub fn bar_end(bar: &Bar) -> Pixels {
    match cfg!(target_os = "linux") {
        true => px(0.),
        false => px(bar.inset),
    }
}

/// This system's frame on a window's options: the traffic lights where the bar expects them.
pub fn options(options: WindowOptions, lights: &Lights, bar: &Bar) -> WindowOptions {
    let mut options = CHROME.options(options);
    if let Some(titlebar) = &mut options.titlebar {
        titlebar.traffic_light_position = Some(lights_at(lights, bar));
    }
    options
}

/// The app's menus for the system's menu bar: the app's own menu first (macOS names it after the app), then one per
/// shortcut group (`settings.json` `groups`) with that group's actions under their labels. The system shows it only
/// where it has a menu bar of its own.
pub fn menus(cx: &mut App) {
    let design = live::design(cx);
    let words = &design.ui.window.words;
    let groups = match Meta::parse(DEFAULT_SETTINGS) {
        Ok(meta) => meta.groups,
        Err(e) => {
            log::warn!("menu bar: {e}");
            Vec::new()
        }
    };
    let item = |name: &str| {
        let (name, label, ..) = ACTIONS.iter().find(|(n, ..)| *n == name)?;
        let label = (design.ui.actions.get(*name)).map_or((*label).to_owned(), |a| a.label.clone());
        Some(match OS.iter().find(|(n, _)| n == name) {
            Some((_, os)) => MenuItem::os_action(label, Run(name), *os),
            None => MenuItem::action(label, Run(name)),
        })
    };
    let app = Menu::new(words.app.clone()).items(
        [
            item("interface"),
            Some(MenuItem::separator()),
            Some(MenuItem::os_submenu(
                words.services.clone(),
                SystemMenuType::Services,
            )),
            Some(MenuItem::separator()),
            Some(MenuItem::action(words.quit.clone(), Quit)),
        ]
        .into_iter()
        .flatten(),
    );
    let rest = groups
        .into_iter()
        .map(|(group, names)| Menu::new(group).items(names.iter().filter_map(|n| item(n))));
    let menus: Vec<Menu> = std::iter::once(app).chain(rest).collect();
    parallax_system::set_app_menus(cx, menus);
    cx.on_action(|_: &Quit, cx| cx.quit());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lights_sit_in_the_bar() {
        let lights = |size, gap, after| Lights { size, gap, after };
        let design = seesaw_config::Design::defaults().unwrap();
        let bar = |height: f32, inset: f32| Bar {
            height,
            inset,
            ..design.ui.bar.clone()
        };
        // (name, lights, bar, where the first one goes, where the bar's buttons start)
        let rows = [
            (
                "the shipped bar",
                lights(12., 8., 12.),
                bar(40., 12.),
                (12., 14.),
                76.,
            ),
            (
                "a slim bar",
                lights(12., 8., 12.),
                bar(28., 8.),
                (8., 8.),
                72.,
            ),
            (
                "a bar shorter than a light",
                lights(12., 8., 12.),
                bar(10., 8.),
                (8., 0.),
                72.,
            ),
            (
                "bigger lights",
                lights(14., 9., 10.),
                bar(40., 12.),
                (12., 13.),
                82.,
            ),
        ];
        for (name, l, b, at, room) in rows {
            assert_eq!(lights_at(&l, &b), point(px(at.0), px(at.1)), "{name}");
            assert_eq!(lights_room(&l, &b), px(room), "{name}");
        }
    }
}
