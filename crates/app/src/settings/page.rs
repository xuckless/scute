//! The pane as drawn: the welcome, or a header over the rail and the rows.

use super::mode::{Event, Mode};
use super::rail::{Rail, rail};
use super::row::Tip;
use super::view::View;
use super::{SHORTCUTS, Settings, SettingsEvent, toggle, under};
use crate::card::Cards;
use crate::controls::glyph;
use crate::live;
use crate::look::{Look, Screen, hsla, keycaps, room};
use parallax::gpui::prelude::FluentBuilder as _;
use parallax::gpui::{
    AnyElement, AnyView, App, AppContext as _, Context, CornerShape, Div, InteractiveElement,
    IntoElement, MouseButton, MouseMoveEvent, ParentElement, Render, Role, SharedString,
    StatefulInteractiveElement, Styled, Window, div, px,
};
use parallax::icons::icon;
use scute_config::Chord;
use scute_config::walk::{Kind, Row, join, words};
use serde_json::Value;

/// A quiet heading over the rows below it, as the menus' heads.
pub(super) fn head(look: &Look, words: String) -> AnyElement {
    div()
        .h(look.g(8.))
        .pl(look.g(3.))
        .pt(look.g(2.))
        .flex()
        .items_center()
        .text_size(look.small())
        .text_color(hsla(look.roles.ink3))
        .child(words)
        .into_any_element()
}

impl Render for Settings {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Sized for the screen the window is on now, laid out for the window's room and lie.
        let screen = Screen::of(window, cx);
        if self.look.screen != screen {
            self.relook(screen, cx);
        }
        self.room = room(
            window.viewport_size().map(f32::from),
            self.look.ui.grid,
            &self.look.ui.fit,
        );
        let shape = rail(self.room);
        let look = self.look.clone();
        let r = &look.roles;
        let ui = &look.ui;
        let all = self.rows_of(cx);
        let me = cx.entity().downgrade();
        let fold = {
            let me = me.clone();
            move |name: String, cx: &mut App| {
                let _ = me.update(cx, |s, cx| {
                    toggle(&mut s.shut, &name);
                    cx.notify()
                });
            }
        };
        let tip = {
            let look = look.clone();
            move |help: String, cx: &mut App| -> AnyView {
                cx.new(|_| Tip(help.into(), look.clone())).into()
            }
        };
        let inside: Vec<AnyElement> = match &self.view {
            View::Welcome(id) => self.welcome(id, shape, &all, fold, tip, cx),
            View::Section(_) | View::Search { .. } | View::Found { .. } => {
                self.sections(shape, &all, fold, tip, cx)
            }
        };
        div()
            .id("settings")
            .key_context("Settings")
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .rounded(px(ui.pane.radius))
            .corner_shape(CornerShape::Continuous)
            .bg(hsla(r.ground))
            .overflow_hidden()
            .font_family(SharedString::from(ui.kind.text.clone()))
            .text_size(look.text())
            .text_color(hsla(r.ink))
            .role(Role::Dialog)
            .aria_label("Settings")
            .on_key_down(cx.listener(Self::key))
            .on_mouse_move(cx.listener(|s, ev: &MouseMoveEvent, _, cx| {
                s.go(
                    Event::Move {
                        x: f32::from(ev.position.x),
                        left: ev.pressed_button == Some(MouseButton::Left),
                    },
                    cx,
                )
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|s, _, _, cx| s.go(Event::Up, cx)),
            )
            .children(inside)
    }
}

impl Settings {
    /// A section, a search or what a chord is bound to: the header over the rail and the rows.
    fn sections(
        &self,
        shape: Rail,
        all: &[(Row, Value, Option<Value>)],
        fold: impl Fn(String, &mut App) + Clone + 'static,
        tip: impl Fn(String, &mut App) -> AnyView + Clone + 'static,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let look = self.look.clone();
        // What the view shows: a section (`shown`), a search (`query`), or what a chord is bound to (`found`).
        let query = self.view.query().trim().to_lowercase();
        let (shown, found) = match &self.view {
            View::Section(s) => (Some(s.as_str()), None),
            View::Search { .. } => (None, None),
            View::Found { chord, .. } => (None, Some(chord)),
            // Drawn in its own arm above.
            View::Welcome(_) => (None, None),
        };
        let rail = self.rail_column(shape, shown, all, cx);
        let body = self.section_rows(&query, (shown, found), all, fold, tip, cx);
        let header = self.header(shown, found, cx);
        vec![
            header.into_any_element(),
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .map(|d| match shape {
                    Rail::Named | Rail::Icons => d.flex_row(),
                    Rail::Top => d.flex_col(),
                })
                .child(rail)
                .child(
                    div()
                        .id("settings-rows")
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .px(look.g(2.))
                        .pb(look.g(3.))
                        .overflow_y_scroll()
                        .track_scroll(&self.scroll)
                        .flex()
                        .flex_col()
                        .children(body),
                )
                .into_any_element(),
        ]
    }

    /// The rows: this section's, or every match of the search across all of them.
    fn section_rows(
        &self,
        query: &str,
        (shown, found): (Option<&str>, Option<&Chord>),
        all: &[(Row, Value, Option<Value>)],
        fold: impl Fn(String, &mut App) + Clone + 'static,
        tip: impl Fn(String, &mut App) -> AnyView + Clone + 'static,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let look = self.look.clone();
        let r = &look.roles;
        let searching = !query.is_empty();
        let mut body: Vec<AnyElement> = Vec::new();
        if let Mode::Import(typing) = &self.mode {
            body.push(
                div()
                    .p(look.g(2.))
                    .child(typing.field.clone())
                    .into_any_element(),
            );
        }
        if let Some(n) = self.notes.get("import") {
            body.push(
                div()
                    .px(look.g(3.))
                    .text_color(hsla(r.red))
                    .child(n.clone())
                    .into_any_element(),
            );
        }
        let show_keys = searching || found.is_some() || shown == Some(SHORTCUTS);
        if shown == Some(crate::choices::CHOICES) {
            body.extend(crate::choices::rows(
                &self.meta.choices,
                &self.shut,
                &look,
                fold.clone(),
                cx,
            ));
        }
        if shown == Some(crate::update::UPDATES) {
            body.extend(crate::update::rows(&look, self.label(), cx));
        }
        if shown == Some(crate::card::RECOMMEND) {
            let every: Vec<String> = (live::design(cx).shell.recommend.iter())
                .map(|r| r.tool.clone())
                .collect();
            body.extend(crate::card::recommendations(
                &look,
                self.label(),
                tip.clone(),
                Cards::Tools(&every),
                cx,
            ));
        }
        if found.is_none() {
            body.extend(self.matching_rows(query, shown, all, cx));
        }
        if show_keys {
            let keys = self.shortcuts(query, cx);
            if searching && !keys.is_empty() && self.view.back() != Some(SHORTCUTS) {
                body.push(head(&look, "Shortcuts".into()));
            }
            body.extend(keys);
        }
        if body.is_empty() {
            body.push(
                div()
                    .p(look.g(3.))
                    .text_color(hsla(r.ink3))
                    .child("Nothing matches")
                    .into_any_element(),
            );
        }
        body
    }

    /// The settings' own rows: the shown section's, or the search's hits under their sections' heads.
    fn matching_rows(
        &self,
        query: &str,
        shown: Option<&str>,
        all: &[(Row, Value, Option<Value>)],
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let look = self.look.clone();
        let searching = !query.is_empty();
        let mut body: Vec<AnyElement> = Vec::new();
        let mut last_section = String::new();
        let mut folded: Option<String> = None;
        for (i, (row, now, shipped)) in all.iter().enumerate() {
            // Inside a group still folded: shown only by a search.
            if !searching
                && folded
                    .as_ref()
                    .is_some_and(|f| row.path.starts_with(&format!("{f}/")))
            {
                continue;
            }
            folded =
                (row.meta.folded && !self.unfolded.contains(&row.path)).then(|| row.path.clone());
            let (section, prefix) = self.meta.section(&row.path);
            let (section, prefix) = (section.to_owned(), prefix.to_owned());
            if section == SHORTCUTS || row.path == section {
                continue;
            }
            let hit = if searching {
                !matches!(row.kind, Kind::Group | Kind::List)
                    && (row.name.to_lowercase().contains(query)
                        || words(row.path.rsplit('/').next().unwrap_or_default())
                            .to_lowercase()
                            .contains(query))
            } else {
                shown == Some(section.as_str())
            };
            if !hit {
                continue;
            }
            if searching && section != last_section {
                let name = self
                    .meta
                    .sections
                    .iter()
                    .find(|s| s.path == section)
                    .map_or(words(&section), |s| s.name.clone());
                body.push(head(&look, name));
                last_section = section.clone();
            }
            let base = prefix.matches('/').count() + 1;
            let depth = if searching {
                0
            } else {
                row.path.matches('/').count().saturating_sub(base)
            };
            // The row it is inside: a list's items move and go; a map's keys go.
            let parent = row.path.rsplit_once('/').and_then(|(p, _)| {
                all.iter()
                    .take(i)
                    .rev()
                    .find(|(r, ..)| r.path == p)
                    .map(|(r, ..)| (r.kind, r.meta.map))
            });
            body.push(self.row(row, now, shipped.as_ref(), depth, parent, cx));
        }
        body
    }

    /// The title, the search, find by key, the section's reset and close.
    fn header(&self, shown: Option<&str>, found: Option<&Chord>, cx: &mut Context<Self>) -> Div {
        let look = self.look.clone();
        let r = &look.roles;
        let me = cx.entity().downgrade();
        let title = match found {
            Some(c) => format!("Bound to {}", keycaps(c).join(" ")),
            None => self
                .meta
                .sections
                .iter()
                .find(|s| Some(s.path.as_str()) == self.view.back())
                .map_or("Settings".into(), |s| s.name.clone()),
        };
        let finding = matches!(self.mode, Mode::FindKey);
        // Only a section on its own, and one the files hold, can go back to as shipped: never a search, a find, or
        // a section drawn from elsewhere (Your choices, Recommendations).
        // What the reset puts back: the section's own path and its `also` paths. One that holds other sections
        // too (Interface's `ui` holds most of them) goes back key by key, leaving theirs.
        let back: Vec<String> = (self.meta.sections.iter())
            .filter(|s| Some(s.path.as_str()) == shown)
            .flat_map(|s| s.also.iter().chain([&s.path]))
            .flat_map(|root| match live::value(cx, root).1 {
                Some(Value::Object(keys))
                    if (self.meta.sections.iter())
                        .filter(|o| Some(o.path.as_str()) != shown)
                        .flat_map(|o| o.also.iter().chain([&o.path]))
                        .any(|p| under(p, root)) =>
                {
                    (keys.keys().map(|k| join(root, k)))
                        .filter(|p| Some(self.meta.section(p).0) == shown)
                        .collect()
                }
                Some(_) => vec![root.clone()],
                None => Vec::new(),
            })
            .collect();
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap(look.g(2.))
            .h(look.g(9.))
            .pl(look.g(3.))
            .pr(look.g(1.))
            .child(icon("sliders").color(hsla(r.ink3)))
            .child(
                div()
                    .flex_none()
                    .w(look.g(self.label() / 2.))
                    .truncate()
                    .child(if finding {
                        "Press the keys to find".into()
                    } else {
                        title
                    }),
            )
            .child(div().w(look.g(64.)).child(self.search.clone()))
            .child(glyph("find-key", &look, "keyboard", "Find by key", {
                let me = me.clone();
                move |window, cx| {
                    let _ = me.update(cx, |s, cx| {
                        window.focus(&s.focus, cx);
                        s.go(Event::Open(Mode::FindKey), cx)
                    });
                }
            }))
            .children((!back.is_empty()).then(|| {
                let me = me.clone();
                glyph(
                    "reset-section",
                    &look,
                    "reset",
                    "Reset this section",
                    move |_, cx| {
                        let _ =
                            me.update(cx, |s, cx| back.iter().for_each(|path| s.reset(path, cx)));
                    },
                )
            }))
            .child(glyph(
                "close-settings",
                &look,
                "x",
                "Close settings",
                move |_, cx| {
                    let _ = me.update(cx, |_, cx| cx.emit(SettingsEvent::Close));
                },
            ))
    }
}
