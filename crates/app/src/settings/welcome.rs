//! The welcome: a few steps over the same rows and cards, on a frosted panel in the middle of the window that keeps its
//! size, so that nothing moves from step to step but what a step holds.

use super::page::head;
use super::rail::Rail;
use super::values::Walked;
use super::view::Go;
use super::{Settings, SettingsEvent};
use crate::card::{Cards, recommendations};
use crate::controls::Dress;
use crate::look::hsla;
use parallax::gpui::prelude::FluentBuilder as _;
use parallax::gpui::{
    AnyElement, AnyView, App, Context, CornerShape, FontWeight, InteractiveElement, IntoElement,
    ParentElement, Pixels, SharedString, Size, StatefulInteractiveElement, Styled, div, px,
};
use parallax::icons::icon;
use parallax::motion::curves::Cubic;
use parallax::motion::{AnimateExt as _, Chain as _};
use parallax::prelude::ActiveTheme as _;
use parallax::widgets::{
    Button, ButtonPart, ButtonVariant, ControlSize, SegmentItem, SegmentedControl, SegmentedPart,
    State,
};
use scute_config::walk::{Body, Note, Step};
use std::rc::Rc;
use std::time::Duration;

/// The panel's size in a window of this size: `share` of it both ways, so that it has the window's proportions.
fn size(window: Size<f32>, [share, most, least]: [f32; 3]) -> Size<f32> {
    let k = share
        .min(most / window.width.max(1.))
        .max(least / window.height.max(1.))
        .min(1.);
    window.map(|n| n * k)
}

impl Settings {
    /// The welcome on the step `id`: the panel, with the steps and the buttons where they always are.
    pub(super) fn welcome(
        &self,
        id: &str,
        (shape, window): (Rail, Size<f32>),
        walked: &Rc<Walked>,
        tip: impl Fn(String, &mut App) -> AnyView + Clone + 'static,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let look = self.look.clone();
        let ui = &look.ui.settings.welcome;
        let g = |n: f32| look.g(n);
        let least = [ui.share, f32::from(g(ui.most)), f32::from(g(ui.least))];
        let Size { width, height } = size(window, least).map(px);
        let body = (self.tour.steps.iter())
            .find(|s| s.id == *id)
            .map(|step| self.shown(step, width, walked, tip, cx));
        let panel = div()
            .w(width)
            .h(height)
            .max_w_full()
            .max_h_full()
            .overflow_hidden()
            .flex()
            .flex_col()
            .rounded(g(ui.radius))
            .corner_shape(CornerShape::Continuous)
            .shadow(look.shadows().lg)
            .map(|d| match self.previews() {
                true => d
                    .backdrop(look.milk(look.ui.pane.frost))
                    .bg(hsla(look.roles.ground).opacity(look.ui.pane.opacity)),
                false => d.backdrop(look.stained()),
            })
            .child(
                div()
                    .flex_none()
                    .p(g(ui.pad))
                    .child(self.steps(id, shape, cx)),
            )
            // The one thing that changes.
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .px(g(ui.side))
                    .pt(g(ui.gap))
                    .children(body),
            )
            .child(self.foot(id, cx));
        vec![
            div()
                .size_full()
                .p(g(ui.margin))
                .flex()
                .items_center()
                .justify_center()
                .child(panel)
                .into_any_element(),
        ]
    }

    /// The steps by name, or by icon where names have no room; the lens slides to the one on show.
    fn steps(&self, id: &str, shape: Rail, cx: &mut Context<Self>) -> impl IntoElement {
        let (look, me) = (&self.look, cx.entity().downgrade());
        let steps = &self.tour.steps;
        let ids = self.tour.ids();
        let ui = &look.ui.settings.welcome;
        let (text, ink, thumb) = (look.text(), hsla(look.roles.ink), look.raised());
        // Parallel to the panel's own corner, as far in as the steps are.
        let corner = (cx.theme().radius).within(look.g(ui.radius), look.g(ui.pad));
        SegmentedControl::new("welcome-steps")
            .accessibility_label("Steps")
            .selected(steps.iter().position(|s| s.id == *id))
            .segments(steps.iter().map(|s| {
                let item = SegmentItem::new(s.name.clone());
                match shape {
                    Rail::Named => item,
                    Rail::Icons | Rail::Top => {
                        item.content(icon(SharedString::from(s.icon.clone())))
                    }
                }
            }))
            .on_change(move |i, _, cx| {
                let Some(id) = ids.get(i).cloned() else {
                    return;
                };
                let _ = me.update(cx, |s, cx| s.turn(Go::Step(id), cx));
            })
            .part(SegmentedPart::Track, |s| {
                s.h(look.g(ui.bar)).p_0().bg(look.wash(0.))
            })
            // One ink for all: the thumb is a wash, not the accent, so what lies on it is no lighter.
            .part(SegmentedPart::Label, |s| {
                s.text_size(text).font_weight(FontWeight::NORMAL)
            })
            .part_state(SegmentedPart::Label, State::Selected, |s| s.text_color(ink))
            .part(SegmentedPart::Thumb, |s| {
                s.bg(thumb)
                    .rounded(corner)
                    .corner_shape(CornerShape::Continuous)
            })
    }

    /// Skip under the words, Back and Next under what the step holds: Next is under the hand on every step.
    fn foot(&self, id: &str, cx: &mut Context<Self>) -> impl IntoElement {
        let (look, w) = (&self.look, &self.meta.welcome);
        let ui = &look.ui.settings;
        let steps = &self.tour.steps;
        let first = steps.first().is_some_and(|s| s.id == *id);
        let last = steps.last().is_some_and(|s| s.id == *id);
        let text = look.text();
        let press = |id: &'static str, label: &str, variant| {
            Button::new(id)
                .variant(variant)
                .size(ControlSize::Large)
                .label(label.to_owned())
                .part(ButtonPart::Label, |s| {
                    s.text_size(text).font_weight(FontWeight::NORMAL)
                })
        };
        let next = if last { &self.tour.done } else { &w.next };
        let words = cx.theme().size.control(ControlSize::Large).padding_x;
        div()
            .flex_none()
            .p(look.g(ui.welcome.side))
            .pt(look.g(ui.welcome.gap))
            .flex()
            .items_center()
            .gap(look.g(ui.button.gap))
            // Its word stands under the title's.
            .child(
                div().ml(-words).child(
                    press("welcome-skip", &w.skip, ButtonVariant::Ghost)
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(SettingsEvent::Close))),
                ),
            )
            .child(div().flex_1())
            .when(!first, |d| {
                d.child(
                    press("welcome-back", &w.back, ButtonVariant::Ghost)
                        .on_click(cx.listener(|s, _, _, cx| s.turn(Go::Back, cx))),
                )
            })
            .child(
                press("welcome-next", next, ButtonVariant::Primary)
                    .on_click(cx.listener(|s, _, _, cx| s.turn(Go::Next, cx))),
            )
    }

    /// One step: its words, and what it holds beside them, or under them where there is no room beside. It comes in
    /// once, as it is gone to.
    fn shown(
        &self,
        step: &Step,
        panel: Pixels,
        walked: &Rc<Walked>,
        tip: impl Fn(String, &mut App) -> AnyView + Clone + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let look = &self.look;
        let g = |n: f32| look.g(n);
        let (ui, moves) = (&look.ui.settings.welcome, &look.moves);
        let [a, b, c, d] = moves.ease;
        let words = div()
            .flex_none()
            .line_height(g(look.ui.settings.line))
            .child(
                div()
                    .text_size(g(ui.title))
                    .line_height(g(ui.line))
                    .font_weight(FontWeight::MEDIUM)
                    .child(step.title.clone()),
            )
            .child(
                div()
                    .pt(g(ui.gap / 2.))
                    .text_color(hsla(look.roles.ink2))
                    .child(step.about.clone()),
            );
        let held = div()
            .id("welcome")
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .rounded(g(look.ui.settings.page.card_radius))
            .children(self.step_body(&step.body, walked, tip, cx));
        div()
            .size_full()
            .flex()
            .map(
                |d| match panel >= g(ui.words + ui.gutter + ui.held + ui.side * 2.) {
                    true => d.flex_row().gap(g(ui.gutter)).child(words.w(g(ui.words))),
                    false => d.flex_col().gap(g(ui.gap)).child(words),
                },
            )
            .child(held)
            .animate(SharedString::from(format!("step {}", step.id)))
            .fade_in()
            .duration(Duration::from_millis(moves.pop as u64))
            .curve(Cubic::new(a, b, c, d))
            .move_y(g(ui.rise), px(0.))
            .into_any_element()
    }

    /// The rows of the settings at `paths`.
    fn rows_at(
        &self,
        paths: &[String],
        walked: &Rc<Walked>,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        (paths.iter())
            .filter_map(|path| walked.rows.iter().find(|k| k.row.path == *path))
            .map(|k| self.row(&k.row, &k.now, k.shipped.as_ref(), 0, None, cx))
            .collect()
    }

    /// One thing that is new: its name, and what it means under it.
    fn told(&self, note: &Note) -> AnyElement {
        let (look, ui) = (&self.look, &self.look.ui.settings);
        let glyph = icon(SharedString::from(note.icon.clone())).color(hsla(look.roles.accent));
        div()
            .flex()
            .gap(look.g(ui.welcome_row.gap))
            .px(look.g(ui.welcome_row.pad))
            .py(look.g(ui.welcome.gap / 2.))
            .child(
                div()
                    .flex_none()
                    .h(look.g(ui.line))
                    .flex()
                    .items_center()
                    .child(glyph),
            )
            .child(
                div()
                    .min_w_0()
                    .line_height(look.g(ui.line))
                    .child(note.name.clone()),
            )
            .into_any_element()
    }

    /// What a step holds: the mark, the themes with rows of settings, cards, or your choices.
    fn step_body(
        &self,
        body: &Body,
        walked: &Rc<Walked>,
        tip: impl Fn(String, &mut App) -> AnyView + Clone + 'static,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let look = self.look.clone();
        let ui = &look.ui.settings.welcome;
        let dress = (Dress::Welcome, &self.row_ui());
        let card = |rows| self.card(rows).max_w_full().into_any_element();
        match body {
            Body::Hello => vec![
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(crate::icon::shown(cx).size(look.g(ui.mark)))
                    .into_any_element(),
            ],
            Body::Looks { rows } => vec![
                div()
                    .flex_none()
                    .h(look.g(ui.themes))
                    .mb(look.g(ui.gap))
                    .flex()
                    .flex_col()
                    .child(self.theme_list(walked, cx))
                    .into_any_element(),
                card(self.rows_at(rows, walked, cx)),
            ],
            Body::Rows { rows } => vec![card(self.rows_at(rows, walked, cx))],
            Body::Practice {
                trial,
                sheets,
                rows,
            } => vec![
                self.stage(trial, sheets, cx),
                card(self.rows_at(rows, walked, cx)),
            ],
            Body::Notes { notes } => vec![card(notes.iter().map(|n| self.told(n)).collect())],
            Body::Tools { tools } => {
                vec![card(recommendations(
                    &look,
                    dress,
                    tip,
                    Cards::Tools(tools),
                    cx,
                ))]
            }
            Body::Rex => vec![card(crate::card::rex::rows(&look, dress, tip, None, cx))],
            Body::Agents => vec![card(recommendations(&look, dress, tip, Cards::Agents, cx))],
            Body::Permission => vec![card(vec![crate::permission::row(&look, dress.1, tip, cx)])],
            Body::Choices => (self.choice_cards().into_iter())
                .flat_map(|(name, rows)| {
                    let rows = rows.iter().map(|(_, row)| row(self, cx)).collect();
                    [head(&look, name), card(rows)]
                })
                .collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{Computer, here};
    use scute_config::store::FILES;
    use scute_config::walk::{DEFAULT_SETTINGS, Settings as Meta};
    use serde_json::Value;
    use std::collections::HashSet;

    #[test]
    fn the_panel_has_the_windows_proportions() {
        let limits = [0.8, 900., 450.];
        // (window, the panel)
        let table = [
            ([1000., 700.], [800., 560.]),
            // No wider than reads well, and still as the window is.
            ([1800., 1000.], [900., 500.]),
            // Low: as tall as it needs, wider with it.
            ([1000., 500.], [900., 450.]),
            // Lower than that: all of it, and it scrolls.
            ([800., 400.], [800., 400.]),
        ];
        for ([w, h], want) in table {
            let got = size(
                Size {
                    width: w,
                    height: h,
                },
                limits,
            );
            assert_eq!([got.width, got.height], want, "{w}x{h}");
        }
    }

    #[test]
    fn every_welcome_step_names_what_is_there() {
        let meta = Meta::parse(DEFAULT_SETTINGS).unwrap();
        let shell: scute_config::ShellKit =
            serde_json::from_str(scute_config::DEFAULT_SHELL).unwrap();
        let icons: Value = serde_json::from_str(scute_config::DEFAULT_ICONS).unwrap();
        let paths: HashSet<String> = FILES
            .iter()
            .flat_map(|(file, text)| meta.walk(file, &serde_json::from_str(text).unwrap()))
            .map(|row| row.path)
            .collect();
        let ids = meta.welcome.whole().ids();
        assert!(!ids.is_empty(), "the welcome has no steps");
        assert_eq!(
            ids.len(),
            ids.iter().collect::<HashSet<_>>().len(),
            "two steps share an id"
        );
        let news = meta.welcome.news.iter().flat_map(|n| &n.steps);
        for step in meta.welcome.steps.iter().chain(news) {
            assert!(
                icons["draw"].get(&step.icon).is_some(),
                "{}: no icon {}",
                step.id,
                step.icon
            );
            match &step.body {
                Body::Looks { rows } | Body::Rows { rows } => {
                    for path in rows {
                        assert!(paths.contains(path), "{}: no setting {path}", step.id)
                    }
                }
                Body::Practice { sheets, rows, .. } => {
                    for path in rows {
                        assert!(paths.contains(path), "{}: no setting {path}", step.id)
                    }
                    for sheet in sheets {
                        assert!(
                            icons["draw"].get(&sheet.icon).is_some(),
                            "{}: no icon {}",
                            step.id,
                            sheet.icon
                        )
                    }
                }
                Body::Tools { tools } => {
                    for tool in tools {
                        assert!(
                            shell.recommend.iter().any(|r| r.tool == *tool),
                            "{}: {tool} is not recommended",
                            step.id
                        )
                    }
                }
                Body::Notes { notes } => {
                    for note in notes {
                        assert!(
                            icons["draw"].get(&note.icon).is_some(),
                            "{}: no icon {}",
                            step.id,
                            note.icon
                        )
                    }
                }
                Body::Hello | Body::Rex | Body::Agents | Body::Permission | Body::Choices => {}
            }
        }
    }

    #[test]
    fn each_person_sees_the_steps_meant_for_them() {
        let welcome = Meta::parse(DEFAULT_SETTINGS).unwrap().welcome;
        let mac = |rex| Computer {
            rex,
            asks: true,
            windows: false,
        };
        let linux = Computer {
            rex: false,
            asks: false,
            windows: false,
        };
        let windows = Computer {
            windows: true,
            ..linux
        };
        let newcomer = |rex| here(welcome.whole(), mac(rex)).ids();
        let updater = |seen, on| here(welcome.since(seen), on).ids();
        // A new person always meets Rex; one who updates, only without it; one who has read the news, nothing.
        let table = [
            ("new, no Rex", newcomer(false).contains(&"rex".into()), true),
            ("new, Rex", newcomer(true).contains(&"rex".into()), true),
        ];
        for (who, got, want) in table {
            assert_eq!(got, want, "{who}");
        }
        let all = [
            "looks", "tabs", "links", "machines", "agents", "rex", "access",
        ];
        let table: [(&str, Vec<String>, &[&str]); 8] = [
            ("updated, no Rex", updater("", mac(false)), &all),
            (
                "updated, Rex",
                updater("", mac(true)),
                &["looks", "tabs", "links", "machines", "agents", "access"],
            ),
            (
                "updated, not a Mac",
                updater("", linux),
                &["looks", "tabs", "links", "machines", "agents", "rex"],
            ),
            (
                "updated from long ago, on Windows",
                updater("", windows),
                &[
                    "fixed", "looks", "tabs", "links", "machines", "agents", "rex",
                ],
            ),
            // 1.2.1 repaired Windows: nobody else hears of it.
            (
                "from 1.2.0, on Windows",
                updater("calm", windows),
                &["fixed"],
            ),
            ("from 1.2.0, on a Mac", updater("calm", mac(false)), &[]),
            ("from 1.2.0, on Linux", updater("calm", linux), &[]),
            ("has read it", updater(welcome.newest(), windows), &[]),
        ];
        for (who, got, want) in table {
            assert_eq!(got, want, "{who}");
        }
    }
}
