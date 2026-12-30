//! The welcome: a few steps over the same rows and cards, one column in the middle of the window.

use super::page::head;
use super::rail::Rail;
use super::values::Known;
use super::view::Go;
use super::{Settings, SettingsEvent};
use crate::card::Cards;
use crate::controls::{Dress, button, plain};
use crate::look::{Look, hsla};
use parallax::gpui::prelude::FluentBuilder as _;
use parallax::gpui::{
    AnyElement, AnyView, App, Context, CornerShape, Div, ElementId, FontWeight, InteractiveElement,
    IntoElement, ParentElement, Role, SharedString, Stateful, StatefulInteractiveElement, Styled,
    div, svg,
};
use parallax::icons::icon;
use parallax::prelude::ActiveTheme as _;
use parallax_style::transition::{Props, TransitionExt as _};
use scute_config::walk::{Body, Step};

/// A step in the row of steps, as a side tab: icon and name; the one shown wears the milky pill.
fn step_tab(
    look: &Look,
    rail: Rail,
    id: impl Into<ElementId>,
    glyph_name: &str,
    label: String,
    on: bool,
) -> Stateful<Div> {
    let r = &look.roles;
    // Icons alone still say their name to a screen reader.
    let name = match rail {
        Rail::Named => Some(label.clone()),
        Rail::Icons | Rail::Top => None,
    };
    div()
        .id(id)
        .aria_label(SharedString::from(label))
        .flex_none()
        .h(look.g(9.))
        .pl(look.g(2.))
        .pr(look.g(1.5))
        .flex()
        .items_center()
        .gap(look.g(2.))
        .rounded(look.g(2.5))
        .corner_shape(CornerShape::Continuous)
        .cursor_pointer()
        .font_family(SharedString::from(look.ui.kind.round.clone()))
        .map(|d| {
            if on {
                d.backdrop(look.milk(0.72).fallback(hsla(r.raised_hover)))
            } else {
                d.hover(|d| d.bg(look.wash(0.12)))
                    .active(|d| d.bg(look.wash(0.16)))
            }
        })
        .role(Role::Tab)
        .aria_selected(on)
        .child(
            icon(SharedString::from(glyph_name.to_owned())).color(hsla(if on {
                r.ink
            } else {
                r.ink2
            })),
        )
        .children(name.map(|name| {
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(hsla(r.ink).opacity(if on { 1. } else { 0.78 }))
                .font_weight(if on {
                    FontWeight::MEDIUM
                } else {
                    FontWeight::NORMAL
                })
                .child(name)
        }))
}

impl Settings {
    /// The welcome on the step `id`. One column, as wide as reads well and no wider than the window: the steps, the
    /// step's title and line, what it holds, then Back and Next right under it, where the hand already is.
    pub(super) fn welcome(
        &self,
        id: &str,
        shape: Rail,
        all: &[Known],
        fold: impl Fn(String, &mut App) + Clone + 'static,
        tip: impl Fn(String, &mut App) -> AnyView + Clone + 'static,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let look = self.look.clone();
        let r = &look.roles;
        let ui = &look.ui;
        let hover = cx.theme().motion.hover.clone();
        let w = &self.meta.welcome;
        let step = w.steps.iter().find(|s| s.id == *id);
        let first = w.steps.first().map(|s| s.id.as_str()) == Some(id);
        let last = w.steps.last().map(|s| s.id.as_str()) == Some(id);
        let steps = div()
            .flex()
            .flex_wrap()
            .gap(look.g(1.))
            .children(w.steps.iter().map(|st| {
                let to = st.id.clone();
                step_tab(
                    &look,
                    shape,
                    SharedString::from(format!("step {}", st.id)),
                    &st.icon,
                    st.name.clone(),
                    st.id == *id,
                )
                .on_click(cx.listener(move |me, _, _, cx| me.turn(Go::Step(to.clone()), cx)))
                .transition(Props::COLORS, hover.clone())
            }));
        let body = self.step_body(step, all, fold, tip, cx);
        let next = if last { &w.done } else { &w.next };
        let buttons = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(look.g(2.))
            .pl(look.g(3.))
            .pt(look.g(4.))
            .when(!first, |d| {
                d.child(
                    button("welcome-back", &look, w.back.clone(), false)
                        .on_click(cx.listener(|s, _, _, cx| s.turn(Go::Back, cx))),
                )
            })
            .child(
                button("welcome-next", &look, next.clone(), true)
                    .on_click(cx.listener(|s, _, _, cx| s.turn(Go::Next, cx))),
            )
            .child(
                plain("welcome-skip", &look, w.skip.clone(), false)
                    .ml(look.g(4.))
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(SettingsEvent::Close))),
            );
        vec![
            div()
                .id("welcome")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(&self.scroll)
                .flex()
                .flex_col()
                .items_center()
                .child(
                    div()
                        .w_full()
                        .max_w(look.g(ui.settings.welcome_width))
                        // In the middle of the window, up and down too; a step taller than the window
                        // starts at the top and scrolls.
                        .flex_none()
                        .my_auto()
                        .px(look.g(2.))
                        .py(look.g(3.))
                        .flex()
                        .flex_col()
                        .child(steps)
                        .children(step.map(|s| head(&look, s.title.clone())))
                        .children(step.map(|s| {
                            div()
                                .px(look.g(3.))
                                .pb(look.g(2.))
                                .text_color(hsla(r.ink2))
                                .child(s.about.clone())
                        }))
                        .children(body)
                        .child(buttons),
                )
                .into_any_element(),
        ]
    }

    /// What a step holds: the mark, rows of settings, or cards.
    fn step_body(
        &self,
        step: Option<&Step>,
        all: &[Known],
        fold: impl Fn(String, &mut App) + Clone + 'static,
        tip: impl Fn(String, &mut App) -> AnyView + Clone + 'static,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let look = self.look.clone();
        let r = &look.roles;
        let ui = &look.ui;
        match step.map(|s| &s.body) {
            Some(Body::Hello) => vec![
                div()
                    .px(look.g(3.))
                    .py(look.g(4.))
                    .child(
                        svg()
                            .data(crate::update::MARK)
                            .size(look.g(ui.settings.welcome_mark))
                            .text_color(hsla(r.accent)),
                    )
                    .into_any_element(),
            ],
            Some(Body::Rows { rows }) => rows
                .iter()
                .filter_map(|path| all.iter().find(|k| k.row.path == *path))
                .map(|k| self.row(&k.row, &k.now, k.shipped.as_ref(), 0, None, cx))
                .collect(),
            Some(Body::Tools { tools }) => crate::card::recommendations(
                &look,
                (Dress::Welcome, &self.row_ui()),
                tip.clone(),
                Cards::Tools(tools),
                cx,
            ),
            Some(Body::Agents) => crate::card::recommendations(
                &look,
                (Dress::Welcome, &self.row_ui()),
                tip.clone(),
                Cards::Agents,
                cx,
            ),
            Some(Body::Permission) => vec![crate::permission::row(
                &look,
                (Dress::Welcome, &self.row_ui()),
                tip.clone(),
                cx,
            )],
            Some(Body::Choices) => {
                crate::choices::rows(&self.meta.choices, &self.shut, &look, fold.clone(), cx)
            }
            None => Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use scute_config::store::FILES;
    use scute_config::walk::{DEFAULT_SETTINGS, Settings as Meta};
    use serde_json::Value;
    use std::collections::HashSet;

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
        let ids = meta.welcome.ids();
        assert!(!ids.is_empty(), "the welcome has no steps");
        assert_eq!(
            ids.len(),
            ids.iter().collect::<HashSet<_>>().len(),
            "two steps share an id"
        );
        for step in &meta.welcome.steps {
            assert!(
                icons["draw"].get(&step.icon).is_some(),
                "{}: no icon {}",
                step.id,
                step.icon
            );
            match &step.body {
                Body::Rows { rows } => {
                    for path in rows {
                        assert!(paths.contains(path), "{}: no setting {path}", step.id)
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
                Body::Hello | Body::Agents | Body::Permission | Body::Choices => {}
            }
        }
    }
}
