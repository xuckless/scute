//! What each system draws of the window, and where the app's menus live. macOS keeps its own traffic lights (the
//! bar leaves them an exact gap) and its menu bar at the top of the screen. Windows draws its own title bar, with
//! its own buttons and its menu bar under it, as every Windows app has them. Linux has our bar and our buttons.

use crate::live;
use crate::shell::ACTIONS;
use parallax::gpui::{
    Action, App, KeyBinding, Menu, MenuItem, OsAction, Pixels, Point, SystemMenuType, Window,
    WindowOptions, point, px,
};
use parallax::widgets::WindowChrome;
use scute_config::walk::{DEFAULT_SETTINGS, Settings as Meta};
use scute_config::{Bar, Lights};

/// Who draws the window's frame on this system.
pub const CHROME: WindowChrome = if cfg!(target_os = "windows") {
    WindowChrome::Native
} else {
    WindowChrome::Client
};

/// An app action picked from the system's menu bar, by its name in `ui.json` `keys`.
#[derive(Clone, PartialEq, Action)]
#[action(namespace = scute, no_json)]
pub struct Run(pub &'static str);

/// What a Mac app's menus do in every app, with the keys they have everywhere.
#[derive(Clone, Copy, Debug, PartialEq, Action)]
#[action(namespace = scute, no_json)]
enum Usual {
    Hide,
    HideOthers,
    ShowAll,
    Quit,
    Minimize,
    Zoom,
}

const USUAL_KEYS: &[(&str, Usual)] = &[
    ("cmd-h", Usual::Hide),
    ("alt-cmd-h", Usual::HideOthers),
    ("cmd-q", Usual::Quit),
    ("cmd-m", Usual::Minimize),
];

impl Usual {
    fn run(self, cx: &mut App) {
        match self {
            #[cfg(target_os = "macos")]
            Usual::Hide => cx.hide(),
            #[cfg(target_os = "macos")]
            Usual::HideOthers => cx.hide_other_apps(),
            #[cfg(target_os = "macos")]
            Usual::ShowAll => cx.unhide_other_apps(),
            // Only a Mac hides apps; elsewhere no menu bar offers it.
            #[cfg(not(target_os = "macos"))]
            Usual::Hide | Usual::HideOthers | Usual::ShowAll => {}
            Usual::Quit => cx.quit(),
            Usual::Minimize => Self::in_front(cx, |window| window.minimize_window()),
            Usual::Zoom => Self::in_front(cx, |window| window.zoom_window()),
        }
    }

    fn in_front(cx: &mut App, then: fn(&mut Window)) {
        if let Some(window) = cx.active_window() {
            let _ = window.update(cx, |_, window, _| then(window));
        }
    }
}

/// The menu macOS keeps its list of open windows in, by name.
const WINDOW_MENU: &str = "Window";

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

/// The app's menus for the system's menu bar: the app's own menu first (macOS names it after the app), then those of
/// `settings.json` `menuBar`, a line between the runs of each. The system shows them only where it has a menu bar of
/// its own.
pub fn menus(cx: &mut App) {
    let design = live::design(cx);
    let words = &design.ui.window.words;
    let bar = match Meta::parse(DEFAULT_SETTINGS) {
        Ok(meta) => meta.menu_bar,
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
    let usual = |label: &String, act| MenuItem::action(label.clone(), act);
    let app = lined(vec![
        item("interface").into_iter().collect(),
        vec![MenuItem::os_submenu(
            words.services.clone(),
            SystemMenuType::Services,
        )],
        vec![
            usual(&words.hide, Usual::Hide),
            usual(&words.hide_others, Usual::HideOthers),
            usual(&words.show_all, Usual::ShowAll),
        ],
        vec![usual(&words.quit, Usual::Quit)],
    ]);
    let rest = bar.into_iter().map(|(name, runs)| {
        let own = (name == WINDOW_MENU).then(|| {
            vec![
                usual(&words.minimize, Usual::Minimize),
                usual(&words.zoom, Usual::Zoom),
            ]
        });
        let runs = runs
            .iter()
            .map(|run| run.iter().filter_map(|n| item(n)).collect());
        Menu::new(name).items(lined(own.into_iter().chain(runs).collect()))
    });
    let menus: Vec<Menu> = std::iter::once(Menu::new(words.app.clone()).items(app))
        .chain(rest)
        .collect();
    // Bound first: a menu shows the keys its actions have by then.
    if cfg!(target_os = "macos") {
        cx.bind_keys(
            USUAL_KEYS
                .iter()
                .map(|(keys, act)| KeyBinding::new(keys, *act, None)),
        );
    }
    parallax_system::set_app_menus(cx, menus);
    cx.on_action(|usual: &Usual, cx| usual.run(cx));
}

/// The runs of a menu, a line between each two.
fn lined(runs: Vec<Vec<MenuItem>>) -> Vec<MenuItem> {
    let mut items = Vec::new();
    for run in runs {
        if !items.is_empty() {
            items.push(MenuItem::separator());
        }
        items.extend(run);
    }
    items
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_menu_bar_names_actions_once_each() {
        let bar = Meta::parse(DEFAULT_SETTINGS).unwrap().menu_bar;
        let names: Vec<String> = bar
            .into_iter()
            .flat_map(|(_, runs)| runs)
            .flatten()
            .collect();
        let known = |name: &String| ACTIONS.iter().any(|(n, ..)| n == name);
        let once = |name: &String| names.iter().filter(|n| *n == name).count() == 1;
        for name in &names {
            assert!(known(name) && once(name), "{name}");
        }
        assert!(names.iter().any(|n| n == "copy"));
    }

    #[test]
    fn the_lights_sit_in_the_bar() {
        let lights = |size, gap, after| Lights { size, gap, after };
        let design = scute_config::Design::defaults().unwrap();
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
