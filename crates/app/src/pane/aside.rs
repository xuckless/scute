//! What a pane's `scee` shows in a split beside its terminal, and which of the two has the keys.

use super::{PaneEvent, TermPane};
use crate::inlay::keys::{Heard, Takes, hear};
use crate::inlay::media::Act;
use crate::inlay::{Do, Shown, Stands};
use crate::look::pressed;
use crate::settings::MODIFIERS;
use crate::shell::Axis;
use parallax::gpui::{
    App, AppContext as _, Context, ElementInputHandler, Entity, FocusHandle, IntoElement,
    KeyDownEvent, ParentElement, Render, Styled, Task, WeakEntity, Window, canvas, div,
};
use parallax::prelude::*;
use scute_config::Platform;
use std::time::Duration;

/// A split beside a terminal with what its `scee` shows. It is the pane's own, no pane of the tab: it goes where its
/// terminal goes and closes with it, and Rex, which has no such thing, never hears of it.
pub(crate) struct Aside {
    pub shown: Shown,
    pub axis: Axis,
    /// The terminal's share of the two.
    pub share: f32,
    pub view: Entity<Viewer>,
    /// Which of the two has the keys, or gets them back with the pane.
    keys: Keys,
    /// The panel's own: a page or document in it has one of its own inside this.
    focus: FocusHandle,
    /// Where the keys took a film, on its way into the command once they rest.
    _say: Option<Task<()>>,
}

/// Who has a pane's keys: its terminal, or the panel beside it. A pane without a panel is its terminal's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Keys {
    Terminal,
    Panel,
}

/// What moves the keys between a terminal and its panel. A tab switch, a menu and the settings don't: they come back to
/// the half that had them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Reach {
    /// This half was pressed, or a pane shortcut came to it.
    To(Keys),
    /// Another pane of the tab was pressed or reached, whichever of its halves.
    Elsewhere,
    /// `releaseKeys`, Escape, or a key that nothing in the panel has a use for.
    Back,
    /// The panel was drawn: what it shows may be another thing than before.
    Drawn,
}

impl Keys {
    /// Every (who has them, what happened) pair, written out; `takes` is whether what the panel shows has a use for
    /// keys now. A new way for the keys to move is a new `Reach` with its row here, never a focus moved elsewhere.
    fn next(self, reach: Reach, takes: bool) -> Keys {
        let panel = match takes {
            true => Keys::Panel,
            false => Keys::Terminal,
        };
        match (self, reach) {
            (Keys::Terminal | Keys::Panel, Reach::To(Keys::Panel)) => panel,
            (Keys::Terminal | Keys::Panel, Reach::To(Keys::Terminal)) => Keys::Terminal,
            (Keys::Terminal | Keys::Panel, Reach::Elsewhere | Reach::Back) => Keys::Terminal,
            (Keys::Terminal, Reach::Drawn) => Keys::Terminal,
            (Keys::Panel, Reach::Drawn) => panel,
        }
    }
}

/// Draws a pane's `Aside`.
pub struct Viewer {
    pane: WeakEntity<TermPane>,
}

impl Render for Viewer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let drawn = self.pane.update(cx, |p, cx| {
            let (remote, me) = (p.remote().cloned(), cx.entity().downgrade());
            let shown = &mut p.aside.as_mut()?.shown;
            let (stands, remote) = (Stands::Pane, remote.as_ref());
            let drawn =
                crate::inlay::draw(shown, stands, p.cell_size, &p.look, &me, remote, window, cx);
            p.reach(Reach::Drawn, cx);
            p.settle_focus(window, cx);
            let a = p.aside.as_ref()?;
            // A page's typing is its own: none of it may end in the terminal.
            let typing = (a.shown.takes() != Takes::Page).then(|| cx.entity());
            Some((drawn, a.focus.clone(), typing))
        });
        let (capture, bubble) = (self.pane.clone(), self.pane.clone());
        div()
            .relative()
            .size_full()
            .key_context(CONTEXT)
            .children(drawn.ok().flatten().map(|(drawn, focus, typing)| {
                let keys = focus.clone();
                div()
                    .size_full()
                    .track_focus(&focus)
                    .capture_key_down(move |ev, window, cx| {
                        let _ = capture.update(cx, |p, cx| p.panel_key(ev, window, cx));
                    })
                    .on_key_down(move |ev, window, cx| {
                        let _ = bubble.update(cx, |p, cx| p.stray_key(ev, window, cx));
                    })
                    .child(drawn)
                    // The terminal's text input stands ready here too: the key that goes back to it (`stray_key`) may
                    // begin an accent, which only the input method can finish.
                    .children(typing.map(|pane| {
                        canvas(
                            |_, _, _| (),
                            move |bounds, _, window, cx| {
                                // The panel's own, or that of a thing in it.
                                if let Some(at) = window.focused(cx)
                                    && keys.contains(&at, window)
                                {
                                    let text = ElementInputHandler::new(bounds, pane);
                                    window.handle_input(&at, text, cx)
                                }
                            },
                        )
                        .absolute()
                        .size_full()
                    }))
            }))
    }
}

/// The panel's key context: the window's own keys (Tab, to the next control) are off in it (`bind`).
const CONTEXT: &str = "Panel";

/// Tab is the terminal's program's, what the panel shows' own, or the settings' (which walk their own controls with it),
/// never a way out to the window's next control (which the widgets make it).
pub fn bind(cx: &mut App) {
    use parallax::gpui::{KeyBinding, NoAction};
    for context in ["Terminal", CONTEXT, crate::settings::CONTEXT] {
        cx.bind_keys(["tab", "shift-tab"].map(|k| KeyBinding::new(k, NoAction, Some(context))));
    }
}

impl TermPane {
    /// Which of its halves has the keys.
    pub(crate) fn keys(&self) -> Keys {
        self.aside.as_ref().map_or(Keys::Terminal, |a| a.keys)
    }

    /// Where its keys go in the window.
    pub(crate) fn hears(&self) -> FocusHandle {
        match (&self.aside, self.keys()) {
            (Some(a), Keys::Panel) => a.focus.clone(),
            (Some(_) | None, Keys::Terminal) | (None, Keys::Panel) => self.focus.clone(),
        }
    }

    /// Whether the window's keys go to either half.
    pub(crate) fn has_focus(&self, window: &Window, cx: &App) -> bool {
        let aside = self.aside.as_ref();
        self.focus.is_focused(window) || aside.is_some_and(|a| a.focus.contains_focused(window, cx))
    }

    /// Whether its panel, if it has one, shows something with a use for keys.
    pub(crate) fn panel_takes(&self) -> bool {
        (self.aside.as_ref()).is_some_and(|a| a.shown.takes() != Takes::Nothing)
    }

    /// The one place the keys' owner changes: `Keys::next` decides. The window's focus follows it (`hears`).
    pub(crate) fn reach(&mut self, reach: Reach, cx: &mut Context<Self>) {
        let next = self.keys().next(reach, self.panel_takes());
        if reach == Reach::Elsewhere {
            self.hand_keys = None;
        }
        if let Some(a) = &mut self.aside
            && a.keys != next
        {
            a.keys = next;
            cx.notify();
        }
    }

    /// Lays the window's focus where `keys` says, when it is in the panel: back to the terminal once the panel has no
    /// use for it, and into a page or document, whose native view has a focus of its own.
    fn settle_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(a) = &self.aside else {
            return;
        };
        if !a.focus.contains_focused(window, cx) {
            return;
        }
        match (a.keys, a.shown.takes()) {
            (Keys::Terminal, _) => window.focus(&self.focus, cx),
            (Keys::Panel, Takes::Page | Takes::Pdf) if a.focus.is_focused(window) => {
                // The view is the first stop inside; until it is there the next one is somebody else's.
                window.focus_next(cx);
                if !a.focus.contains_focused(window, cx) {
                    window.focus(&a.focus, cx);
                }
            }
            (
                Keys::Panel,
                Takes::Page
                | Takes::Pdf
                | Takes::Film
                | Takes::Picture
                | Takes::Rows
                | Takes::Nothing,
            ) => {}
        }
    }

    /// Shows a thing in the split beside this terminal, which keeps the keys: the one already there keeps its size, a
    /// new one takes the longer side.
    pub(super) fn show_aside(&mut self, shown: Shown, cx: &mut Context<Self>) {
        match &mut self.aside {
            Some(aside) => {
                aside.shown = shown;
                // The view that had the window's focus may go with what was there.
                if aside.keys == Keys::Panel {
                    self.hand_keys = Some(aside.focus.clone());
                }
            }
            None => {
                let pane = cx.entity().downgrade();
                self.aside = Some(Aside {
                    shown,
                    axis: match self.area.width >= self.area.height {
                        true => Axis::Across,
                        false => Axis::Down,
                    },
                    share: self.look.ui.inlay.share,
                    view: cx.new(|_| Viewer { pane }),
                    keys: Keys::Terminal,
                    focus: cx.focus_handle(),
                    _say: None,
                });
            }
        }
    }

    /// Takes the panel away; keys it had go back to the terminal.
    pub(crate) fn shut_aside(&mut self, cx: &mut Context<Self>) {
        if self.keys() == Keys::Panel {
            self.hand_keys = Some(self.focus.clone());
        }
        self.aside = None;
        cx.notify();
    }

    /// A key in the panel, before anything in it hears it: the app's shortcuts and the keys of what it shows.
    fn panel_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(a) = &self.aside else {
            return;
        };
        let (id, ui) = (a.shown.id, &self.look.ui);
        let (chords, _) = ui.chords(Platform::current());
        let press = pressed(&ev.keystroke);
        // Escape closes our own menu first, over a page too, as it does in the terminal.
        if ev.keystroke.key == "escape" && !ev.keystroke.modifiers.modified() && a.shown.menu_open()
        {
            self.inlay(id, Do::Close, cx);
            return cx.stop_propagation();
        }
        match hear(&chords, &ui.inlay, a.shown.takes(), &press, ev.is_held) {
            Heard::Left => return,
            Heard::Kept => {}
            Heard::Leave => {
                self.reach(Reach::Back, cx);
                window.focus(&self.focus, cx);
            }
            Heard::App(name) => cx.emit(PaneEvent::Action(name)),
            Heard::Does(what) => {
                let moves = matches!(what, Do::Media(Act::Skip(_) | Act::Part(_)));
                self.inlay(id, what, cx);
                if moves {
                    self.say_later(id, cx);
                }
            }
        }
        cx.stop_propagation();
    }

    /// The command says where the keys took a film once they rest, as it does when a drag ends.
    fn say_later(&mut self, id: u64, cx: &mut Context<Self>) {
        let rest = Duration::from_millis(self.look.ui.inlay.keys_rest);
        let Some(a) = &mut self.aside else {
            return;
        };
        a._say = a.shown.at().map(|at| {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(rest).await;
                let _ = this.update(cx, |p, cx| p.inlay(id, Do::Media(Act::Say(at)), cx));
            })
        });
    }

    /// A key nothing in the panel used is the terminal's, and the keys after it: typing is never lost.
    fn stray_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let page = (self.aside.as_ref()).is_some_and(|a| a.shown.takes() == Takes::Page);
        if page || MODIFIERS.contains(&ev.keystroke.key.as_str()) {
            return;
        }
        // Text goes on to the input method, and the keys follow it once it is whole (`typed_in_panel`): an accent is two
        // keys, and leaving between them would end it.
        if self.types(&ev.keystroke) {
            return;
        }
        self.take_keys(window, cx);
        self.key_down(ev, cx);
        cx.stop_propagation();
    }

    /// Text was put in: from the panel, the keys after it are the terminal's too.
    pub(super) fn typed_in_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if (self.aside.as_ref()).is_some_and(|a| a.focus.contains_focused(window, cx)) {
            self.take_keys(window, cx);
        }
    }

    fn take_keys(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.reach(Reach::Back, cx);
        window.focus(&self.focus, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_keys_move_by_their_table() {
        use Keys::{Panel, Terminal};
        // who has them, what happened, the panel has a use for keys, who has them then
        let rows = [
            (Terminal, Reach::To(Panel), true, Panel),
            (Terminal, Reach::To(Panel), false, Terminal),
            (Terminal, Reach::To(Terminal), true, Terminal),
            (Terminal, Reach::To(Terminal), false, Terminal),
            (Terminal, Reach::Elsewhere, true, Terminal),
            (Terminal, Reach::Elsewhere, false, Terminal),
            (Terminal, Reach::Back, true, Terminal),
            (Terminal, Reach::Back, false, Terminal),
            // Opening something never takes the keys.
            (Terminal, Reach::Drawn, true, Terminal),
            (Terminal, Reach::Drawn, false, Terminal),
            (Panel, Reach::To(Panel), true, Panel),
            (Panel, Reach::To(Panel), false, Terminal),
            (Panel, Reach::To(Terminal), true, Terminal),
            (Panel, Reach::To(Terminal), false, Terminal),
            (Panel, Reach::Elsewhere, true, Terminal),
            (Panel, Reach::Elsewhere, false, Terminal),
            (Panel, Reach::Back, true, Terminal),
            (Panel, Reach::Back, false, Terminal),
            (Panel, Reach::Drawn, true, Panel),
            // It failed, or another thing came that is still loading.
            (Panel, Reach::Drawn, false, Terminal),
        ];
        for (keys, reach, takes, want) in rows {
            assert_eq!(
                keys.next(reach, takes),
                want,
                "{keys:?} + {reach:?}, takes keys: {takes}"
            );
        }
    }
}
