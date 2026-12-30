//! What the keys do in a panel that has them: every key by its name in `ui.json` `keys`, where a name's first part
//! (`film.back`) is the kind of thing it works in.

use super::media::Act;
use super::picture::Look as At;
use super::web::Turn;
use super::{Do, Scroll};
use crate::shell::ACTIONS;
use scute_config::{Chord, InlayUi, place};

/// What a shown thing has a use for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Takes {
    /// No keys: they are the terminal's.
    Nothing,
    Film,
    Picture,
    Pdf,
    /// A table, a folder or a text.
    Rows,
    /// A web page: every key but the app's own.
    Page,
}

impl Takes {
    /// The first part of its keys' names. A page has none: its keys are its own.
    fn place(self) -> Option<&'static str> {
        match self {
            Takes::Film => Some("film"),
            Takes::Picture => Some("picture"),
            Takes::Pdf => Some("pdf"),
            Takes::Rows => Some("rows"),
            Takes::Nothing | Takes::Page => None,
        }
    }
}

/// Gives the keys back, in every kind with keys of its own.
const LEAVE: &str = "panel.leave";

/// Each key's name in `ui.json` `keys`, whether holding it goes on doing it, and what it does. Add a row, its binding
/// and its place in a shortcut group (`settings.json`) to add a key.
const KEYS: &[(&str, bool, fn(&InlayUi) -> Do)] = &[
    ("film.play", false, |_| Do::Media(Act::Play)),
    ("film.back", true, |ui| Do::Media(Act::Skip(-ui.skip))),
    ("film.ahead", true, |ui| Do::Media(Act::Skip(ui.skip))),
    ("film.backLess", true, |ui| {
        Do::Media(Act::Skip(-ui.skip_less))
    }),
    ("film.aheadLess", true, |ui| {
        Do::Media(Act::Skip(ui.skip_less))
    }),
    ("film.louder", true, |ui| {
        Do::Media(Act::Volume(ui.volume_step))
    }),
    ("film.quieter", true, |ui| {
        Do::Media(Act::Volume(-ui.volume_step))
    }),
    ("film.mute", false, |_| Do::Media(Act::Sound)),
    ("film.start", false, |_| Do::Media(Act::Part(0.))),
    ("film.end", false, |_| Do::Media(Act::Part(1.))),
    ("film.0", false, |_| Do::Media(Act::Part(0.0))),
    ("film.1", false, |_| Do::Media(Act::Part(0.1))),
    ("film.2", false, |_| Do::Media(Act::Part(0.2))),
    ("film.3", false, |_| Do::Media(Act::Part(0.3))),
    ("film.4", false, |_| Do::Media(Act::Part(0.4))),
    ("film.5", false, |_| Do::Media(Act::Part(0.5))),
    ("film.6", false, |_| Do::Media(Act::Part(0.6))),
    ("film.7", false, |_| Do::Media(Act::Part(0.7))),
    ("film.8", false, |_| Do::Media(Act::Part(0.8))),
    ("film.9", false, |_| Do::Media(Act::Part(0.9))),
    ("picture.closer", true, |ui| {
        Do::Look(At::Zoom(ui.zoom_step))
    }),
    ("picture.wider", true, |ui| {
        Do::Look(At::Zoom(1. / ui.zoom_step))
    }),
    ("picture.fit", false, |_| Do::Look(At::Fit)),
    ("picture.left", true, |ui| {
        Do::Look(At::Pan(-ui.pan_step, 0.))
    }),
    ("picture.right", true, |ui| {
        Do::Look(At::Pan(ui.pan_step, 0.))
    }),
    ("picture.up", true, |ui| Do::Look(At::Pan(0., -ui.pan_step))),
    ("picture.down", true, |ui| {
        Do::Look(At::Pan(0., ui.pan_step))
    }),
    ("pdf.next", true, |_| Do::Page(Turn::By(1))),
    ("pdf.prev", true, |_| Do::Page(Turn::By(-1))),
    ("pdf.start", false, |_| Do::Page(Turn::First)),
    ("pdf.end", false, |_| Do::Page(Turn::Last)),
    ("rows.up", true, |_| Do::Scroll(Scroll::Rows(-1.))),
    ("rows.down", true, |_| Do::Scroll(Scroll::Rows(1.))),
    ("rows.pageUp", true, |_| Do::Scroll(Scroll::Pages(-1.))),
    ("rows.pageDown", true, |_| Do::Scroll(Scroll::Pages(1.))),
    ("rows.start", false, |_| Do::Scroll(Scroll::Start)),
    ("rows.end", false, |_| Do::Scroll(Scroll::End)),
];

/// What a key in the panel is.
#[derive(Clone, Debug, PartialEq)]
pub enum Heard {
    /// `releaseKeys`, or `panel.leave` where the panel has keys of its own.
    Leave,
    /// An app shortcut, by its action.
    App(&'static str),
    /// One of the shown thing's own.
    Does(Do),
    /// Its own too, but holding it does no more.
    Kept,
    /// Nobody's yet: what is shown may use it, else it is the terminal's.
    Left,
}

/// What `press` is in a panel whose thing takes `takes`. The app's shortcuts come first, so none can be lost to one of
/// these.
pub fn hear(
    chords: &[(String, Chord)],
    ui: &InlayUi,
    takes: Takes,
    press: &Chord,
    held: bool,
) -> Heard {
    let hits = || (chords.iter()).filter_map(|(name, c)| (c == press).then_some(name.as_str()));
    if hits().any(|n| n == "releaseKeys" || n == LEAVE && takes.place().is_some()) {
        return Heard::Leave;
    }
    if let Some((name, ..)) = hits().find_map(|n| ACTIONS.iter().find(|(a, ..)| *a == n)) {
        return Heard::App(name);
    }
    let own = hits().filter(|n| takes.place().is_some() && place(n) == takes.place());
    match own
        .filter_map(|n| KEYS.iter().find(|(k, ..)| *k == n))
        .next()
    {
        Some((_, false, _)) if held => Heard::Kept,
        Some((_, _, does)) => Heard::Does(does(ui)),
        None => Heard::Left,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use scute_config::{Design, Platform};

    #[test]
    fn a_key_in_the_panel_is_heard_by_its_table() {
        let ui = Design::defaults().unwrap().ui;
        let (chords, bad) = ui.chords(Platform::Other);
        assert!(bad.is_empty(), "{bad:?}");
        let film = |a| Heard::Does(Do::Media(a));
        let look = |a| Heard::Does(Do::Look(a));
        let page = |t| Heard::Does(Do::Page(t));
        let rows = |s| Heard::Does(Do::Scroll(s));
        let i = &ui.inlay;
        use Takes::*;
        // what is shown, the key, held down, what it is
        let table = [
            (Film, "space", false, film(Act::Play)),
            (Film, "k", false, film(Act::Play)),
            (Film, "space", true, Heard::Kept),
            (Film, "left", false, film(Act::Skip(-i.skip))),
            (Film, "j", true, film(Act::Skip(-i.skip))),
            (Film, "right", true, film(Act::Skip(i.skip))),
            (Film, "l", false, film(Act::Skip(i.skip))),
            (Film, "shift+left", false, film(Act::Skip(-i.skip_less))),
            (Film, "shift+right", false, film(Act::Skip(i.skip_less))),
            (Film, "up", true, film(Act::Volume(i.volume_step))),
            (Film, "down", false, film(Act::Volume(-i.volume_step))),
            (Film, "m", false, film(Act::Sound)),
            (Film, "home", false, film(Act::Part(0.))),
            (Film, "end", false, film(Act::Part(1.))),
            (Film, "0", false, film(Act::Part(0.))),
            (Film, "7", false, film(Act::Part(0.7))),
            (Film, "escape", false, Heard::Leave),
            (Film, "x", false, Heard::Left),
            (Film, "ctrl+c", false, Heard::Left),
            (Film, "ctrl+left", false, Heard::Left),
            (Film, "mod+t", false, Heard::App("newTab")),
            (Film, "releaseKeys", false, Heard::Leave),
            (Picture, "+", false, look(At::Zoom(i.zoom_step))),
            (Picture, "=", true, look(At::Zoom(i.zoom_step))),
            (Picture, "-", false, look(At::Zoom(1. / i.zoom_step))),
            (Picture, "0", false, look(At::Fit)),
            (Picture, "left", false, look(At::Pan(-i.pan_step, 0.))),
            (Picture, "right", false, look(At::Pan(i.pan_step, 0.))),
            (Picture, "up", false, look(At::Pan(0., -i.pan_step))),
            (Picture, "down", false, look(At::Pan(0., i.pan_step))),
            (Picture, "escape", false, Heard::Leave),
            (Picture, "space", false, Heard::Left),
            (Pdf, "right", true, page(Turn::By(1))),
            (Pdf, "down", false, page(Turn::By(1))),
            (Pdf, "pagedown", false, page(Turn::By(1))),
            (Pdf, "left", false, page(Turn::By(-1))),
            (Pdf, "up", false, page(Turn::By(-1))),
            (Pdf, "pageup", false, page(Turn::By(-1))),
            (Pdf, "home", false, page(Turn::First)),
            (Pdf, "end", false, page(Turn::Last)),
            (Pdf, "escape", false, Heard::Leave),
            // The document's own zoom and copy.
            (Pdf, "ctrl+=", false, Heard::Left),
            (Pdf, "ctrl+c", false, Heard::Left),
            (Rows, "up", true, rows(Scroll::Rows(-1.))),
            (Rows, "down", false, rows(Scroll::Rows(1.))),
            (Rows, "pageup", false, rows(Scroll::Pages(-1.))),
            (Rows, "pagedown", false, rows(Scroll::Pages(1.))),
            (Rows, "home", false, rows(Scroll::Start)),
            (Rows, "end", false, rows(Scroll::End)),
            (Rows, "escape", false, Heard::Leave),
            (Rows, "a", false, Heard::Left),
            // A page has every key but the app's.
            (Page, "space", false, Heard::Left),
            (Page, "escape", false, Heard::Left),
            (Page, "ctrl+c", false, Heard::Left),
            (Page, "mod+t", false, Heard::App("newTab")),
            (Page, "releaseKeys", false, Heard::Leave),
            (Nothing, "space", false, Heard::Left),
            (Nothing, "escape", false, Heard::Left),
            (Nothing, "mod+t", false, Heard::App("newTab")),
        ];
        for (takes, key, held, want) in table {
            let press = match key {
                "+" => Chord {
                    key: "+".into(),
                    ..Chord::default()
                }
                .by_key(),
                // Another key on Windows, where Ctrl+Shift+Escape is the Task Manager's.
                "releaseKeys" => {
                    let bound = chords.iter().find(|(name, _)| name == key);
                    bound.unwrap().1.clone()
                }
                spec => Chord::parse(spec, Platform::Other).unwrap(),
            };
            let got = hear(&chords, i, takes, &press, held);
            assert_eq!(got, want, "{takes:?}: {key}, held: {held}");
        }
        // Every row is bound, and every bound name with a place does something.
        for (name, ..) in KEYS {
            assert!(ui.keys.contains_key(*name), "{name} has no binding");
        }
        for name in ui.keys.keys().filter(|n| place(n).is_some()) {
            assert!(
                name == LEAVE || KEYS.iter().any(|(k, ..)| k == name),
                "{name} does nothing"
            );
        }
    }
}
