//! A short word that something happened ("Copied"), in a corner of the window: it goes by itself after `toast.ms`, or
//! at a click. It never asks anything and never takes the keys. Its words, place and time are data (`ui.json` `toast`).

use crate::look::{Look, hsla};
use parallax::gpui::{
    AnyElement, App, ClipboardItem, ClipboardKind, CornerShape, Global, Role, SharedString, Window,
    deferred, div,
};
use parallax::icons::icon;
use parallax::prelude::*;
use scute_config::Corner;

/// What a window's toast is doing. `T` is the timer that takes it away (a test has none).
#[derive(Debug, PartialEq)]
pub enum Toast<T> {
    Quiet,
    /// Showing the words named `word` (`toast.words`); `said` tells this showing from the one before.
    Saying {
        said: u64,
        word: String,
        timer: T,
    },
}

/// What can happen to it.
#[derive(Debug, PartialEq)]
pub enum Event<T> {
    /// Something happened worth a word.
    Say { said: u64, word: String, timer: T },
    /// The time of the showing `said` is over.
    Over(u64),
    /// A click on it.
    Dismiss,
}

impl<T> Toast<T> {
    /// Every (toast, event) is a row here; add behaviour as a state, an event or a row.
    pub fn next(self, ev: Event<T>) -> Toast<T> {
        match (self, ev) {
            // A new word takes the place of the one showing, with its own time.
            (Toast::Quiet | Toast::Saying { .. }, Event::Say { said, word, timer }) => {
                Toast::Saying { said, word, timer }
            }
            (Toast::Quiet, Event::Over(_) | Event::Dismiss) => Toast::Quiet,
            // The timer of a word already replaced must not take the new one away.
            (Toast::Saying { said, word, timer }, Event::Over(over)) if said != over => {
                Toast::Saying { said, word, timer }
            }
            (Toast::Saying { .. }, Event::Over(_) | Event::Dismiss) => Toast::Quiet,
        }
    }
}

/// The last word said anywhere in the app and its count; the window in front shows it.
#[derive(Default)]
pub struct Said(pub u64, pub String);
impl Global for Said {}

/// Says the words named `word` (`toast.words`).
pub fn say(cx: &mut App, word: &str) {
    let said = cx.try_global::<Said>().map_or(0, |s| s.0) + 1;
    cx.set_global(Said(said, word.to_owned()));
}

/// Puts `item` on the clipboard and says so.
pub fn copy(cx: &mut App, item: ClipboardItem) {
    cx.write_clipboard(ClipboardKind::Standard, item);
    say(cx, "copied");
}

/// The toast over the window, in its corner; nothing when it is quiet or its word is not in the data.
pub fn layer<T>(
    look: &Look,
    toast: &Toast<T>,
    dismiss: impl Fn(&mut Window, &mut App) + 'static,
) -> Option<AnyElement> {
    let Toast::Saying { word, .. } = toast else {
        return None;
    };
    let (r, t, m) = (&look.roles, &look.ui.toast, &look.ui.menu);
    let words = t.words.get(word)?.clone();
    let g = |n: f32| look.g(n);
    // The menu's own frost, corner and row, so it reads as one of ours.
    let pill = div()
        .id("toast")
        .occlude()
        .cursor_pointer()
        .max_w(g(t.width))
        .h(g(m.row + 2. * m.pad))
        .px(g(m.pad + m.pad_x))
        .flex()
        .items_center()
        .gap(g(m.gap))
        .rounded(g(m.corner))
        .corner_shape(CornerShape::Continuous)
        .backdrop(look.milk(m.milk))
        .text_size(look.text())
        .text_color(hsla(r.ink))
        .role(Role::Status)
        .aria_label(SharedString::from(words.clone()))
        .child(icon("check").color(hsla(r.accent)))
        // One line, cut with an ellipsis: the words never leave the pill.
        .child(div().flex_1().min_w_0().truncate().child(words))
        .on_click(move |_, window, cx| dismiss(window, cx));
    let (down, right) = match t.corner {
        Corner::TopLeft => (false, false),
        Corner::TopRight => (false, true),
        Corner::BottomLeft => (true, false),
        Corner::BottomRight => (true, true),
    };
    let place = div()
        .absolute()
        .inset_0()
        .p(g(t.margin))
        .flex()
        .map(|d| if down { d.items_end() } else { d.items_start() })
        .map(|d| {
            if right {
                d.justify_end()
            } else {
                d.justify_start()
            }
        })
        .child(pill);
    Some(deferred(place).with_priority(3).into_any_element())
}

#[cfg(test)]
mod tests {
    use super::*;

    type T = Toast<()>;
    fn saying(said: u64, word: &str) -> T {
        Toast::Saying {
            said,
            word: word.to_owned(),
            timer: (),
        }
    }
    fn say(said: u64, word: &str) -> Event<()> {
        Event::Say {
            said,
            word: word.to_owned(),
            timer: (),
        }
    }

    #[test]
    fn every_toast_meets_every_event() {
        let rows = [
            (
                "quiet hears a word",
                T::Quiet,
                say(1, "copied"),
                saying(1, "copied"),
            ),
            ("quiet, a late timer", T::Quiet, Event::Over(1), T::Quiet),
            ("quiet, a click", T::Quiet, Event::Dismiss, T::Quiet),
            (
                "a new word takes the place",
                saying(1, "copied"),
                say(2, "picture"),
                saying(2, "picture"),
            ),
            (
                "the same word again starts its time again",
                saying(1, "copied"),
                say(2, "copied"),
                saying(2, "copied"),
            ),
            (
                "its time is over",
                saying(2, "copied"),
                Event::Over(2),
                T::Quiet,
            ),
            (
                "the time of the word before is over",
                saying(2, "copied"),
                Event::Over(1),
                saying(2, "copied"),
            ),
            ("a click", saying(2, "copied"), Event::Dismiss, T::Quiet),
        ];
        for (name, from, ev, to) in rows {
            assert_eq!(from.next(ev), to, "{name}");
        }
    }
}
