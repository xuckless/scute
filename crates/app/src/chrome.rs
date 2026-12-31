//! What each system draws of the window, and where the app's menus live. macOS keeps its own traffic lights (the
//! bar leaves them an exact gap) and its menu bar at the top of the screen. Linux and Windows have our bar and our
//! buttons; on Windows the system still owns what they do (`controls`).

use crate::live;
use crate::look::{Look, hsla};
use crate::shell::ACTIONS;
use parallax::gpui::{
    Action, App, Div, KeyBinding, Menu, MenuItem, MouseButton, OsAction, Pixels, Point, Role,
    SystemMenuType, Window, WindowControlArea, WindowOptions, div, point, px,
};
use parallax::icons::icon;
use parallax::prelude::*;
use parallax::widgets::WindowChrome;
use scute_config::{Bar, Lights};

/// Who draws the window's title bar, as Parallax is told. On Windows `Native` keeps Parallax from drawing its own:
/// the system's is switched off all the same (`options`), and the view lays our bar with `controls` at its end.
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
            Usual::Quit => crate::shell::quit(cx),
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

/// Whether the bar's last button is the cross that shuts the settings. Elsewhere the window's own cross stands right
/// beside it, so there the button only stays lit and the page has a cross in its corner.
pub const BAR_CROSS: bool = cfg!(target_os = "macos");

/// Where our bar starts, from where the Scaffold puts it: past the traffic lights, and in full screen, where macOS takes
/// them away, back at the bar's own inset.
pub fn bar_start(lights: &Lights, bar: &Bar, window: &Window) -> Pixels {
    match cfg!(target_os = "macos") && window.is_fullscreen() {
        true => px(bar.inset) - lights_room(lights, bar),
        false => px(0.),
    }
}

/// The room our bar leaves at its end. On macOS the window buttons are at the start, and the last button would touch
/// the window's edge, so the bar pads itself by its inset; on Windows ours follow as one more of the bar's buttons
/// would. On Linux the Scaffold spaces its own.
pub fn bar_end(look: &Look) -> Pixels {
    let bar = &look.ui.bar;
    match std::env::consts::OS {
        "macos" => px(bar.inset),
        "windows" => look.g(bar.gap),
        _ => px(0.),
    }
}

/// The least room beside the tabs to take hold of the window by, however full the bar is. Only Windows needs it: the
/// others move the window by the bar's buttons too.
pub fn bar_hold(look: &Look) -> Pixels {
    px(match cfg!(target_os = "windows") {
        true => look.ui.window.caption.width,
        false => 0.,
    })
}

/// Minimise, maximise or restore, and close as Windows 11 draws them, for the end of our bar there: as tall as the bar
/// and against the window's edge, so a throw into the corner closes; close red under the pointer, and
/// fainter while another window is in use. Windows does what they say itself (`window_control_area`), so its Snap
/// layouts open over maximise. None in full screen, as no Windows app shows them there.
pub fn controls(look: &Look, window: &Window) -> Option<Div> {
    let caption = &look.ui.window.caption;
    let ink = hsla(look.roles.ink);
    let plain = (look.wash(caption.hover), look.wash(caption.press), ink);
    let [red, on_red] = caption.close.map(hsla);
    let closing = (red, red.opacity(caption.close_press), on_red);
    // Named as Windows names them, for a screen reader.
    let buttons = [
        ("minus", WindowControlArea::Min, "Minimize", plain),
        match window.is_maximized() {
            true => ("minimize", WindowControlArea::Max, "Restore", plain),
            false => ("maximize", WindowControlArea::Max, "Maximize", plain),
        },
        ("x", WindowControlArea::Close, "Close", closing),
    ];
    let rest = match window.is_window_active() {
        true => ink,
        false => ink.opacity(caption.quiet),
    };
    (!window.is_fullscreen()).then(|| {
        div()
            .flex_none()
            .h_full()
            .flex()
            // On the frost of the bar's own buttons, or the field's dashes would read as glyphs.
            .child(
                div()
                    .h_full()
                    .flex()
                    .rounded_bl(look.g(look.ui.bar.radius))
                    .backdrop(look.milk(look.ui.bar.milk))
                    .children(buttons.map(|(glyph, area, label, (hover, press, lit))| {
                        div()
                            .id(label)
                            .flex()
                            .items_center()
                            .justify_center()
                            .w(px(caption.width))
                            .h_full()
                            .text_color(rest)
                            .hover(move |d| d.bg(hover).text_color(lit))
                            .active(move |d| d.bg(press).text_color(lit))
                            .window_control_area(area)
                            // The press is the button's: the frame under it must not take it for a window drag.
                            .on_mouse_down(MouseButton::Left, |_, window, _| {
                                window.prevent_default()
                            })
                            .role(Role::Button)
                            .aria_label(label)
                            .child(icon(glyph))
                    })),
            )
    })
}

/// This system's frame on a window's options: the traffic lights where the bar expects them.
pub fn options(options: WindowOptions, lights: &Lights, bar: &Bar) -> WindowOptions {
    let mut options = CHROME.options(options);
    if let Some(titlebar) = &mut options.titlebar {
        // Windows has no title bar of its own either (the others are told by `CHROME`).
        titlebar.appears_transparent = true;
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
    let bar = &crate::settings::meta().menu_bar;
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
    let rest = bar.iter().map(|(name, runs)| {
        let own = (name == WINDOW_MENU).then(|| {
            vec![
                usual(&words.minimize, Usual::Minimize),
                usual(&words.zoom, Usual::Zoom),
            ]
        });
        let runs = runs
            .iter()
            .map(|run| run.iter().filter_map(|n| item(n)).collect());
        Menu::new(name.clone()).items(lined(own.into_iter().chain(runs).collect()))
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
        let bar = &crate::settings::meta().menu_bar;
        let names: Vec<String> = bar
            .iter()
            .flat_map(|(_, runs)| runs.iter().flatten().cloned())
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
