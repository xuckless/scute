//! Every app action by name (`ACTIONS`), the bar's menus by name (`MENUS`) and the keys that work only while typing
//! (`TYPING`): the tables keys, menus, the palette and Rex run actions from.

use super::{Ask, Axis, End, Menu, Over, Scute, Shut, next_theme, session_of, window_for};
use crate::live;
use crate::palette::Step;
use crate::restore::State;
use crate::settings::Open;
use crate::wallpaper;
use parallax::gpui::{Context, Window};
use scute_config::place;
use scute_vt::Scroll;

pub(crate) type Action = fn(&mut Scute, &mut Window, &mut Context<Scute>);

/// Every app action by its name in `ui.json`'s `keys`: (name, what the command menu calls it, its icon, what it does).
/// Add a row and a key binding to add one; it shows in the command menu by itself.
pub(crate) const ACTIONS: &[(&str, &str, &str, Action)] = &[
    ("palette", "Find a command", "search", |s, w, cx| {
        s.palette(Step::Commands, String::new(), w, cx)
    }),
    ("goToFolder", "Go to folder", "terminal", |s, w, cx| {
        s.palette(Step::Folder, String::new(), w, cx)
    }),
    ("newBlock", "New Rex block", "split-right", |s, w, cx| {
        s.new_block(w, cx)
    }),
    ("moveTabLeft", "Move tab left", "", |s, w, cx| {
        s.reorder(s.active, s.active.saturating_sub(1), w, cx)
    }),
    ("moveTabRight", "Move tab right", "", |s, w, cx| {
        s.reorder(s.active, s.active + 1, w, cx)
    }),
    ("muteTab", "Mute tab", "", |s, _, cx| {
        if let Some(t) = s.tabs.get_mut(s.active) {
            t.muted = !t.muted;
        }
        cx.notify()
    }),
    ("markUnread", "Mark as unread", "", |s, _, cx| {
        if let Some(t) = s.tabs.get(s.active) {
            t.focused.update(cx, |p, cx| {
                p.unread = true;
                cx.notify()
            });
        }
    }),
    ("find", "Find", "search", |s, w, cx| {
        s.with_pane(w, cx, |p, cx| p.open_find(cx))
    }),
    ("findNext", "Find older", "chevron-up", |s, w, cx| {
        s.with_pane(w, cx, |p, cx| p.find_step(true, cx))
    }),
    ("findPrev", "Find newer", "chevron-down", |s, w, cx| {
        s.with_pane(w, cx, |p, cx| p.find_step(false, cx))
    }),
    ("findClose", "Close find", "x", |s, w, cx| {
        s.with_pane(w, cx, |p, cx| p.close_find(cx))
    }),
    ("promptPrev", "Previous prompt", "chevron-up", |s, w, cx| {
        s.with_pane(w, cx, |p, cx| p.view(Scroll::Prompts(-1), cx))
    }),
    ("promptNext", "Next prompt", "chevron-down", |s, w, cx| {
        s.with_pane(w, cx, |p, cx| p.view(Scroll::Prompts(1), cx))
    }),
    ("scrollTop", "Scroll to top", "", |s, w, cx| {
        s.with_pane(w, cx, |p, cx| p.view(Scroll::Top, cx))
    }),
    ("scrollBottom", "Scroll to bottom", "", |s, w, cx| {
        s.with_pane(w, cx, |p, cx| p.view(Scroll::Bottom, cx))
    }),
    ("pageUp", "Page up", "", |s, w, cx| {
        s.with_pane(w, cx, |p, cx| {
            p.view(Scroll::Rows(-isize::from(p.grid.1 as i16)), cx)
        })
    }),
    ("pageDown", "Page down", "", |s, w, cx| {
        s.with_pane(w, cx, |p, cx| {
            p.view(Scroll::Rows(isize::from(p.grid.1 as i16)), cx)
        })
    }),
    ("selectAll", "Select all", "", |s, w, cx| {
        s.with_pane(w, cx, |p, cx| p.select_all(cx))
    }),
    ("copyOutput", "Copy last output", "copy", |s, w, cx| {
        s.with_pane(w, cx, |p, cx| p.copy_output(cx))
    }),
    // Ctrl+U, which every shell's line editor takes so.
    ("eraseLine", "Erase the line", "", |s, w, cx| {
        s.with_pane(w, cx, |p, cx| p.put("\u{15}", cx))
    }),
    ("clear", "Clear", "", |s, w, cx| {
        s.with_pane(w, cx, |p, cx| p.clear(cx))
    }),
    ("reset", "Reset terminal", "", |s, w, cx| {
        s.with_pane(w, cx, |p, cx| p.reset(cx))
    }),
    ("openLink", "Open link", "globe", |s, w, cx| {
        s.with_pane(w, cx, |p, cx| p.link_act("openLink", None, cx))
    }),
    ("copyLink", "Copy link", "copy", |s, w, cx| {
        s.with_pane(w, cx, |p, cx| p.link_act("copyLink", None, cx))
    }),
    ("copyPath", "Copy path", "copy", |s, w, cx| {
        s.with_pane(w, cx, |p, cx| p.link_act("copyPath", None, cx))
    }),
    ("showHere", "Show here", "eye", |s, w, cx| {
        s.with_pane(w, cx, |p, cx| p.link_act("showHere", None, cx))
    }),
    ("newTab", "New tab", "plus", |s, w, cx| {
        s.new_tab(None, w, cx)
    }),
    ("newSession", "New session", "sessions", |s, w, cx| {
        let at = s.server(cx).map(|socket| (socket, String::new(), None));
        s.new_tab(at, w, cx)
    }),
    ("changeSession", "Change session", "sessions", |s, w, cx| {
        s.ask(Ask::Filter, "", w, cx)
    }),
    ("renameSession", "Rename session", "pen", |s, w, cx| {
        let r = s.focused(w, cx).and_then(|p| p.read(cx).remote().cloned());
        if let Some(r) = r {
            let label = (s.rex.iter())
                .filter(|(link, _)| link.socket() == r.link.socket())
                .flat_map(|(_, rows)| rows)
                .find(|x| x.id == r.at.session)
                .map(|x| x.label.clone());
            s.ask(
                Ask::RenameSession(session_of(&r)),
                &label.unwrap_or_default(),
                w,
                cx,
            )
        }
    }),
    ("addHost", "Add remote host", "globe", |s, w, cx| {
        s.ask(Ask::AddHost, "", w, cx)
    }),
    ("session1", "Session 1", "", |s, w, cx| {
        s.go_session(0, w, cx)
    }),
    ("session2", "Session 2", "", |s, w, cx| {
        s.go_session(1, w, cx)
    }),
    ("session3", "Session 3", "", |s, w, cx| {
        s.go_session(2, w, cx)
    }),
    ("session4", "Session 4", "", |s, w, cx| {
        s.go_session(3, w, cx)
    }),
    ("session5", "Session 5", "", |s, w, cx| {
        s.go_session(4, w, cx)
    }),
    ("session6", "Session 6", "", |s, w, cx| {
        s.go_session(5, w, cx)
    }),
    ("session7", "Session 7", "", |s, w, cx| {
        s.go_session(6, w, cx)
    }),
    ("session8", "Session 8", "", |s, w, cx| {
        s.go_session(7, w, cx)
    }),
    ("session9", "Session 9", "", |s, w, cx| {
        s.go_session(8, w, cx)
    }),
    ("closeTab", "Close tab", "x", |s, w, cx| {
        if let Some(t) = s.tabs.get(s.active) {
            s.shut(Shut::Tab(t.id), true, w, cx)
        }
    }),
    ("reopenTab", "Reopen closed tab", "plus", |s, w, cx| {
        s.reopen(w, cx)
    }),
    ("renameTab", "Rename tab", "pen", |s, w, cx| {
        if let Some(id) = s.tabs.get(s.active).map(|t| t.id) {
            s.rename(id, w, cx)
        }
    }),
    ("duplicateTab", "Duplicate tab", "copy", |s, w, cx| {
        if let Some(id) = s.tabs.get(s.active).map(|t| t.id) {
            s.duplicate(id, w, cx)
        }
    }),
    ("endSession", "Delete this session", "x", |s, w, cx| {
        let on = (s.tabs.get(s.active)).and_then(|t| t.focused.read(cx).remote().cloned());
        let shut = match on {
            Some(r) => Some(Shut::Session(session_of(&r))),
            None => s.tabs.get(s.active).map(|t| Shut::Tab(t.id)),
        };
        if let Some(shut) = shut {
            s.shut(shut, true, w, cx)
        }
    }),
    ("closeOthers", "Close other tabs", "x", |s, w, cx| {
        if let Some(t) = s.tabs.get(s.active) {
            s.shut(Shut::Others(t.id), true, w, cx)
        }
    }),
    ("answer", "Next agent waiting", "sparkle", |s, w, cx| {
        s.answer_next(w, cx)
    }),
    ("tab1", "Tab 1", "", |s, w, cx| s.jump(0, w, cx)),
    ("tab2", "Tab 2", "", |s, w, cx| s.jump(1, w, cx)),
    ("tab3", "Tab 3", "", |s, w, cx| s.jump(2, w, cx)),
    ("tab4", "Tab 4", "", |s, w, cx| s.jump(3, w, cx)),
    ("tab5", "Tab 5", "", |s, w, cx| s.jump(4, w, cx)),
    ("tab6", "Tab 6", "", |s, w, cx| s.jump(5, w, cx)),
    ("tab7", "Tab 7", "", |s, w, cx| s.jump(6, w, cx)),
    ("tab8", "Tab 8", "", |s, w, cx| s.jump(7, w, cx)),
    ("tab9", "Last tab", "", |s, w, cx| {
        s.select(s.tabs.len().saturating_sub(1), w, cx)
    }),
    ("nextTab", "Next tab", "", |s, w, cx| {
        s.select(s.active + 1, w, cx)
    }),
    ("prevTab", "Previous tab", "", |s, w, cx| {
        s.select(s.active + s.tabs.len().saturating_sub(1), w, cx)
    }),
    ("splitRight", "Split right", "split-right", |s, w, cx| {
        s.split(Axis::Across, End::After, None, w, cx)
    }),
    ("splitLeft", "Split left", "", |s, w, cx| {
        s.split(Axis::Across, End::Before, None, w, cx)
    }),
    ("splitDown", "Split down", "split-down", |s, w, cx| {
        s.split(Axis::Down, End::After, None, w, cx)
    }),
    ("splitUp", "Split up", "", |s, w, cx| {
        s.split(Axis::Down, End::Before, None, w, cx)
    }),
    ("nextPane", "Next pane", "", |s, w, cx| s.next_pane(w, cx)),
    ("focusLeft", "Pane on the left", "", |s, w, cx| {
        s.focus_toward(-1., 0., w, cx)
    }),
    ("focusRight", "Pane on the right", "", |s, w, cx| {
        s.focus_toward(1., 0., w, cx)
    }),
    ("focusUp", "Pane above", "", |s, w, cx| {
        s.focus_toward(0., -1., w, cx)
    }),
    ("focusDown", "Pane below", "", |s, w, cx| {
        s.focus_toward(0., 1., w, cx)
    }),
    ("growLeft", "Widen pane to the left", "", |s, w, cx| {
        s.grow_pane(Axis::Across, -1, w, cx)
    }),
    ("growRight", "Widen pane to the right", "", |s, w, cx| {
        s.grow_pane(Axis::Across, 1, w, cx)
    }),
    ("growUp", "Grow pane upward", "", |s, w, cx| {
        s.grow_pane(Axis::Down, -1, w, cx)
    }),
    ("growDown", "Grow pane downward", "", |s, w, cx| {
        s.grow_pane(Axis::Down, 1, w, cx)
    }),
    ("equalize", "Even out panes", "", |s, _, cx| s.equalize(cx)),
    ("swapPane", "Swap panes", "", |s, w, cx| s.swap(w, cx)),
    ("closePane", "Close pane", "x", |s, w, cx| {
        s.close_pane(w, cx)
    }),
    ("paneToTab", "Open pane in new tab", "open", |s, w, cx| {
        s.pane_to_tab(w, cx)
    }),
    ("zoomPane", "Zoom pane", "maximize", |s, _, cx| {
        if let Some(t) = s.tabs.get_mut(s.active) {
            t.zoomed = !t.zoomed;
        }
        s.quiet_unseen(cx);
        s.keep_zoom(cx);
        cx.notify()
    }),
    ("newWindow", "New window", "window", |_, _, cx| {
        window_for(State::beside(), None, cx)
    }),
    (
        "moveToWindow",
        "Move tab to new window",
        "window",
        |s, w, cx| s.move_to_window(s.active, w, cx),
    ),
    ("fullscreen", "Full screen", "expand", |_, w, _| {
        w.toggle_fullscreen()
    }),
    ("tabs", "Show or hide tabs", "sidebar", |s, _, cx| {
        s.tabs_open = !s.tabs_open;
        cx.notify()
    }),
    ("tabsPlace", "Move the tabs", "tabs-top", |s, _, cx| {
        let places = &s.look.ui.menu.places;
        s.side = places
            .iter()
            .skip_while(|x| x.side != s.side)
            .nth(1)
            .or(places.first())
            .map_or(s.side, |p| p.side);
        s.tabs_open = true;
        cx.notify()
    }),
    ("theme", "Next theme", "contrast", |_, _, cx| next_theme(cx)),
    ("shuffle", "New background", "shuffle", |_, _, cx| {
        // A seed from the clock through std's random hasher, kept small enough to read and type.
        use std::hash::BuildHasher as _;
        let seed = std::collections::hash_map::RandomState::new()
            .hash_one(std::time::SystemTime::now())
            % 999_999
            + 1;
        if let Err(e) = live::set(cx, "ui/backdrop/seed", seed.into()) {
            log::warn!("background: {e}");
        }
    }),
    ("wallpaper", "Choose a wallpaper", "picture", |_, w, cx| {
        wallpaper::choose(w, cx)
    }),
    ("nextWallpaper", "Next wallpaper", "shuffle", |_, _, cx| {
        wallpaper::next(cx)
    }),
    ("removeWallpaper", "Remove wallpaper", "x", |_, _, cx| {
        wallpaper::show(None, cx)
    }),
    ("interface", "Settings", "sliders", |s, w, cx| {
        s.settings(Open::Any, w, cx)
    }),
    ("shortcuts", "Keyboard shortcuts", "keyboard", |s, w, cx| {
        s.settings(Open::Page(crate::settings::SHORTCUTS), w, cx)
    }),
    ("welcome", "Show the welcome", "book", |s, w, cx| {
        s.settings(Open::Welcome, w, cx)
    }),
    ("news", "What's new", "sparkle", |s, w, cx| {
        s.settings(Open::News(""), w, cx)
    }),
    (
        "recommendations",
        "Recommendations",
        "package",
        |s, w, cx| s.settings(Open::Page(crate::card::RECOMMEND), w, cx),
    ),
    ("inspect", "Inspect layout", "search", |_, w, cx| {
        parallax::widgets::inspector::toggle(w, cx)
    }),
    ("copy", "Copy", "copy", |s, w, cx| {
        s.with_pane(w, cx, |p, cx| p.copy(cx))
    }),
    ("paste", "Paste", "paste", |s, w, cx| {
        s.with_pane(w, cx, |p, cx| p.paste(cx))
    }),
    ("zoomIn", "Bigger text", "", |s, w, cx| {
        let step = s.look.ui.pane.zoom;
        s.with_pane(w, cx, |p, cx| p.zoom(step, cx))
    }),
    ("zoomOut", "Smaller text", "", |s, w, cx| {
        let step = s.look.ui.pane.zoom;
        s.with_pane(w, cx, |p, cx| p.zoom(-step, cx))
    }),
    ("zoomReset", "Actual text size", "", |s, w, cx| {
        s.with_pane(w, cx, |p, cx| p.zoom(0.0, cx))
    }),
    ("shellSetup", "Set up the shell", "terminal", |_, _, cx| {
        crate::card::run(crate::card::Job::Kit, cx)
    }),
    ("shellRemove", "Remove the shell setup", "x", |_, _, cx| {
        crate::card::remove(cx)
    }),
    ("agentsSetup", "Set up agents", "sparkle", |_, _, cx| {
        crate::card::run(crate::card::Job::Agents, cx)
    }),
    ("agentsRemove", "Remove the agent setup", "x", |_, _, cx| {
        crate::card::run(crate::card::Job::RemoveAgents, cx)
    }),
];

/// Whether one chord can't be bound to both: whether both work in some one place. The typing keys and a panel's never
/// meet, nor do two kinds of panel; `panel.leave` works beside every kind's.
pub(crate) fn clash(a: &str, b: &str) -> bool {
    let typing = |name: &str| TYPING.iter().any(|(t, _)| *t == name);
    match (place(a), place(b)) {
        (None, None) => true,
        (Some(_), None) => !typing(b),
        (None, Some(_)) => !typing(a),
        (Some(x), Some(y)) => x == y || [x, y].contains(&"panel"),
    }
}

/// The bar's menus, by their names in `ui.json` `bar.buttons`.
pub(super) const MENUS: &[(&str, Menu)] = &[
    ("sessions", Menu::Sessions),
    ("activity", Menu::Activity),
    ("commands", Menu::Commands),
];

/// The keys that only mean something while typing in the palette or a tab's name (their bindings are in `ui.json`
/// `keys` too); while typing, no other key does anything.
pub(super) const TYPING: &[(&str, Action)] = &[
    ("paletteNext", |s, _, cx| s.move_lit(1, cx)),
    ("palettePrev", |s, _, cx| s.move_lit(-1, cx)),
    ("paletteShortcut", |s, w, cx| s.change_shortcut(w, cx)),
    ("paletteRun", |s, w, cx| s.run_typed(w, cx)),
    ("menuClose", |s, w, cx| s.open(Over::None, w, cx)),
    ("fieldErase", |s, _, _| {
        if let Some(text) = s.over.text() {
            text.pop();
        }
    }),
];

#[cfg(test)]
mod tests {
    use super::*;
    use scute_config::{Chord, Design, Platform};

    #[test]
    fn no_two_actions_share_a_chord_where_both_work() {
        // two actions, whether one chord for both is a clash
        let rows = [
            ("copy", "paste", true),
            ("copy", "paletteNext", true),
            ("film.back", "film.ahead", true),
            ("film.back", "picture.left", false),
            ("film.back", "panel.leave", true),
            ("film.quieter", "paletteNext", false),
            ("menuClose", "panel.leave", false),
            ("film.play", "fullscreen", true),
        ];
        for (a, b, want) in rows {
            assert_eq!((clash(a, b), clash(b, a)), (want, want), "{a} and {b}");
        }
        let ui = Design::defaults().unwrap().ui;
        for (system, platform) in [
            ("linux", Platform::Other),
            ("macos", Platform::Mac),
            ("windows", Platform::Other),
        ] {
            let mut taken: Vec<(Chord, &str)> = Vec::new();
            for (action, keys) in &ui.keys {
                for spec in keys.specs_on(system) {
                    let chord = Chord::parse(spec, platform).unwrap();
                    let other = (taken.iter()).find(|(c, a)| *c == chord && clash(a, action));
                    assert!(
                        other.is_none(),
                        "{system}: {spec} is {action} and {other:?}"
                    );
                    taken.push((chord, action));
                }
            }
        }
    }
}
