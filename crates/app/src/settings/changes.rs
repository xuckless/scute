//! What acts on all the settings: import them, export them, open their folder, reset them.

use super::Settings;
use super::mode::{Event, Mode};
use super::rail::Rail;
use crate::controls::{Act, act};
use crate::field::FieldEvent;
use crate::live;
use crate::menu::Place;
use parallax::gpui::{
    Anchor, AnyElement, App, ClipboardItem, Context, CornerShape, InteractiveElement, IntoElement,
    ParentElement, Role, SharedString, StatefulInteractiveElement, Styled, StyledTransform as _,
    Window, div,
};
use parallax::prelude::ActiveTheme as _;
use parallax_style::transition::{Props, TransitionExt as _};
use scute_config::store::{FILES, config_dir, data_dir, diff, merge};
use scute_config::walk::Words;
use serde_json::Value;

/// The licences of Scute and of what it is made of, as NOTICE names them.
const LICENCES: &[(&str, &str)] = &[
    ("NOTICE.txt", include_str!("../../../../NOTICE")),
    ("LICENSE.txt", include_str!("../../../../LICENSE")),
    (
        "THIRD-PARTY.md",
        include_str!("../../../../licenses/THIRD-PARTY.md"),
    ),
    (
        "Ghostty-LICENSE.txt",
        include_str!("../../../../licenses/Ghostty-LICENSE.txt"),
    ),
    (
        "libghostty-rs-LICENSE.txt",
        include_str!("../../../../licenses/libghostty-rs-LICENSE.txt"),
    ),
    (
        "Starship-LICENSE.txt",
        include_str!("../../../../licenses/Starship-LICENSE.txt"),
    ),
    (
        "Sheldon-LICENSE-APACHE.txt",
        include_str!("../../../../licenses/Sheldon-LICENSE-APACHE.txt"),
    ),
    (
        "Sheldon-LICENSE-MIT.txt",
        include_str!("../../../../licenses/Sheldon-LICENSE-MIT.txt"),
    ),
    (
        "GeistPlus-OFL.txt",
        include_str!("../../../../assets/fonts/GeistPlus-OFL.txt"),
    ),
    (
        "GeistMono-OFL.txt",
        include_str!("../../../../assets/fonts/GeistMono-OFL.txt"),
    ),
    (
        "NerdFonts-Symbols-LICENSE.txt",
        include_str!("../../../../assets/fonts/NerdFonts-Symbols-LICENSE.txt"),
    ),
    (
        "ScuteEmoji-OFL.txt",
        include_str!("../../../../assets/fonts/ScuteEmoji-OFL.txt"),
    ),
];

/// Which of the settings' words a row says.
pub(super) type Say = fn(&Words) -> &String;

/// The rail's own rows, under its pages: what acts on all the settings.
pub(super) const WHOLE: &[(&str, Say, Whole)] = &[
    ("paste", |w| &w.import, Whole::Import),
    ("copy", |w| &w.export, Whole::Export),
    ("reset", |w| &w.reset, Whole::Reset),
];

#[derive(Clone, Copy)]
pub(super) enum Whole {
    Import,
    Export,
    Reset,
}

impl Settings {
    /// Everything the person changed, as one JSON object of patches by file.
    fn changes(cx: &App) -> Value {
        Value::Object(
            FILES
                .iter()
                .filter_map(|(file, _)| {
                    let (now, shipped) = live::value(cx, file);
                    Some(((*file).to_owned(), diff(shipped?, now?)?))
                })
                .collect(),
        )
    }

    /// Lays a patch of patches (`changes`) over the settings: from pasted text, or from the file it names.
    fn import(&mut self, text: &str, cx: &mut Context<Self>) {
        let text = match serde_json::from_str::<Value>(text) {
            Ok(_) => text.to_owned(),
            Err(_) => std::fs::read_to_string(text.trim()).unwrap_or_default(),
        };
        let Ok(Value::Object(files)) = serde_json::from_str::<Value>(&text) else {
            let refused = self.meta.words.refused.clone();
            self.notes.insert("import".into(), refused);
            return cx.notify();
        };
        self.notes.remove("import");
        for (file, patch) in files {
            let now = live::value(cx, &file).0.cloned().unwrap_or(Value::Null);
            self.change(&file, &file, merge(&now, &patch), cx);
            if let Some(e) = self.notes.get(&file).cloned() {
                self.notes.insert("import".into(), e);
            }
        }
    }

    /// What a press on one of the `WHOLE` rows does.
    pub(super) fn whole(&mut self, what: Whole, window: &mut Window, cx: &mut Context<Self>) {
        match what {
            Whole::Export => {
                let all = format!("{:#}", Settings::changes(cx));
                crate::toast::copy(cx, ClipboardItem::new_string(all))
            }
            Whole::Import => {
                let hint = self.meta.words.paste.clone();
                let typing = self.field(
                    "",
                    &hint,
                    |s, ev, text, cx| {
                        if *ev == FieldEvent::Submit {
                            s.import(text, cx)
                        }
                    },
                    cx,
                );
                self.go(Event::Open(Mode::Import(typing)), cx)
            }
            // The one question the settings ask; Keep them has the keyboard, so Enter alone changes nothing.
            Whole::Reset => {
                self.go(Event::Open(Mode::Reset), cx);
                window.focus(&self.answers[1], cx)
            }
        }
    }

    /// The question before everything goes back to how it shipped, right over the row that asks it, or under
    /// it in a rail along the top.
    pub(super) fn question(&self, shape: Rail, cx: &mut Context<Self>) -> Option<AnyElement> {
        match &self.mode {
            Mode::Reset => {}
            Mode::Idle
            | Mode::Edit { .. }
            | Mode::AddKey { .. }
            | Mode::Import(_)
            | Mode::Colour { .. }
            | Mode::Bezier(_)
            | Mode::Scrub { .. }
            | Mode::Record { .. }
            | Mode::Slide { .. }
            | Mode::Hold { .. }
            | Mode::FindKey => return None,
        }
        let (look, words) = (&self.look, &self.meta.words);
        let (ui, me) = (&look.ui.settings.ask, cx.entity().downgrade());
        let [yes, no] = &self.answers;
        let body = div()
            .id("reset-question")
            .occlude()
            .w(look.g(ui.width))
            .p(look.g(ui.pad))
            .line_height(look.g(look.ui.settings.line))
            .flex()
            .flex_col()
            .gap(look.g(ui.pad))
            .rounded(look.g(ui.radius))
            .corner_shape(CornerShape::Continuous)
            .backdrop(look.milk(look.ui.menu.milk))
            .shadow(look.shadows().lg)
            .role(Role::AlertDialog)
            .aria_modal(true)
            .aria_label(SharedString::from(words.ask.clone()))
            .child(words.ask.clone())
            .child(
                div()
                    .flex()
                    .gap(look.g(look.ui.settings.button.gap))
                    .child(
                        act(
                            "reset-yes",
                            look,
                            (None, words.yes.clone()),
                            Act::Red,
                            cx.listener(|s, _, _, cx| {
                                s.go(Event::Done, cx);
                                for (file, _) in FILES {
                                    s.reset(file, cx)
                                }
                            }),
                        )
                        .track_focus(yes),
                    )
                    .child(
                        act(
                            "reset-no",
                            look,
                            (None, words.no.clone()),
                            Act::Quiet,
                            cx.listener(|s, _, _, cx| s.go(Event::Done, cx)),
                        )
                        .track_focus(no),
                    ),
            )
            .transition(
                Props::OPACITY | Props::SCALE,
                cx.theme().motion.open.clone(),
            )
            .starting_style(|s| s.opacity(0.).scale(ui.from))
            .into_any_element();
        let at = div().absolute();
        let (corner, at) = match shape {
            Rail::Named | Rail::Icons => (Anchor::BottomLeft, at.left_0().top(look.g(-ui.gap))),
            Rail::Top => {
                let under = look.ui.settings.rail.row + ui.gap;
                (Anchor::TopRight, at.right_0().top(look.g(under)))
            }
        };
        let float = crate::menu::float(
            "reset-question-under",
            look,
            body,
            Place::Hang(corner),
            move |_, cx| {
                let _ = me.update(cx, |s, cx| s.go(Event::Done, cx));
            },
        );
        Some(at.child(float).into_any_element())
    }

    /// The other of the question's two answers takes the keyboard.
    pub(super) fn other_answer(&self, window: &mut Window, cx: &mut Context<Self>) {
        let [yes, no] = &self.answers;
        let to = if no.is_focused(window) { yes } else { no };
        window.focus(to, cx)
    }

    /// Opens the folder the settings are kept in.
    /// Writes the licences out beside Scute's data, where the app has them however it was installed, and shows them.
    pub(super) fn open_licences(cx: &mut App) {
        let Some(dir) = data_dir().map(|d| d.join("licences")) else {
            return;
        };
        cx.spawn(async move |cx| {
            let written = cx.background_executor().spawn(async move {
                std::fs::create_dir_all(&dir)?;
                LICENCES
                    .iter()
                    .try_for_each(|(name, text)| std::fs::write(dir.join(name), text))?;
                std::io::Result::Ok(dir)
            });
            match written.await {
                Ok(dir) => {
                    cx.update(|cx| cx.open_with_system(&dir));
                }
                Err(e) => log::warn!("licences: {e}"),
            }
        })
        .detach();
    }

    pub(super) fn open_folder(cx: &mut App) {
        if let Some(dir) = config_dir() {
            let _ = std::fs::create_dir_all(&dir);
            cx.open_with_system(&dir)
        }
    }
}
