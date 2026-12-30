//! Something new, tried on a small stage in the welcome: a tab held onto another, or a web link pressed. It behaves as
//! the window's own does, with its times and its settings; nothing outside the stage changes.

use super::Settings;
use super::themes::picture;
use crate::controls::{glyph, reach};
use crate::look::{Look, hsla};
use parallax::gpui::prelude::FluentBuilder as _;
use parallax::gpui::{
    AnyElement, AppContext as _, Context, CornerShape, Div, DragMoveEvent, InteractiveElement,
    IntoElement, ParentElement, Render, Role, SharedString, StatefulInteractiveElement, Styled,
    Window, div, px,
};
use parallax::icons::icon;
use parallax::motion::curves::Cubic;
use parallax::motion::{AnimateExt as _, Chain as _};
use scute_config::LinksIn;
use scute_config::walk::{Sheet, Trial};
use std::time::{Duration, Instant};

/// How far the practice has come.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) enum Practice {
    /// The first sheet alone.
    #[default]
    Apart,
    /// The second one's tab is over the first's since then.
    Over { since: Instant },
    /// It has rested there: let go, the two join.
    Rested,
    /// The two side by side.
    Beside,
}

/// What a hand did to it.
#[derive(Clone, Copy, Debug)]
pub(super) enum Did {
    /// The dragged tab moved over the other one.
    Over(Instant),
    /// It moved anywhere else.
    Off,
    /// The time to rest is over for the one there since then.
    Waited(Instant),
    /// It was let go over the other one.
    LetGo,
    /// The second sheet was asked for: its link pressed, or its tab let go over the terminal.
    Open,
    /// It was sent away, or the step was left.
    Leave,
}

impl Practice {
    fn next(self, did: Did) -> Practice {
        match (self, did) {
            (_, Did::Open) => Practice::Beside,
            (_, Did::Leave) => Practice::Apart,
            (Practice::Apart, Did::Over(now)) => Practice::Over { since: now },
            (Practice::Over { since }, Did::Waited(then)) if since == then => Practice::Rested,
            (Practice::Rested, Did::LetGo) => Practice::Beside,
            (Practice::Over { .. }, Did::Off | Did::LetGo) | (Practice::Rested, Did::Off) => {
                Practice::Apart
            }
            (Practice::Apart, Did::Off | Did::Waited(_) | Did::LetGo)
            | (Practice::Over { .. }, Did::Over(_) | Did::Waited(_))
            | (Practice::Rested, Did::Over(_) | Did::Waited(_))
            | (Practice::Beside, Did::Over(_) | Did::Off | Did::Waited(_) | Did::LetGo) => self,
        }
    }
}

/// The tab being dragged, as it hangs from the pointer.
struct Dragged(Look, Sheet);

impl Render for Dragged {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        tab(&self.0, &self.1)
            .bg(self.0.solid(self.0.raised()))
            .shadow(self.0.shadows().md)
    }
}

/// A tab, as the window's bar has them.
fn tab(look: &Look, sheet: &Sheet) -> Div {
    let tb = &look.ui.tabs;
    div()
        .relative()
        .flex_none()
        .h(look.g(tb.height))
        .min_w(look.g(tb.min_width))
        .px(look.g(tb.pad[0] * 2.))
        .flex()
        .items_center()
        .gap(look.g(tb.gap))
        .rounded(look.g(tb.radius))
        .corner_shape(CornerShape::Continuous)
        .font_family(SharedString::from(look.ui.kind.text.clone()))
        .text_size(look.text())
        .text_color(hsla(look.roles.ink))
        .child(icon(SharedString::from(sheet.icon.clone())))
        .child(sheet.name.clone())
}

impl Settings {
    /// The one place the practice changes.
    pub(super) fn practise(&mut self, did: Did, cx: &mut Context<Self>) {
        let next = self.practice.next(did);
        if next == self.practice {
            return;
        }
        self.practice = next;
        // A pointer at rest says nothing: the time does.
        if let Practice::Over { since } = next {
            let rest = Duration::from_millis(self.look.ui.tabs.join_ms);
            cx.spawn(async move |me, cx| {
                cx.background_executor().timer(rest).await;
                let _ = me.update(cx, |s, cx| s.practise(Did::Waited(since), cx));
            })
            .detach();
        }
        cx.notify()
    }

    /// The stage: the tabs, when they are what is tried, over one sheet or two.
    pub(super) fn stage(
        &self,
        trial: &Trial,
        [first, second]: &[Sheet; 2],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let look = &self.look;
        let gap = look.g(look.ui.settings.welcome.pad);
        let tabs = match trial {
            Trial::Tabs => Some(self.practice_tabs(first, second, cx)),
            Trial::Link(_) => None,
        };
        let link = match trial {
            Trial::Tabs => None,
            Trial::Link(to) => Some(self.practice_link(to, cx)),
        };
        let away = match trial {
            Trial::Tabs => "paneToTab",
            Trial::Link(_) => "closePane",
        };
        let left = self.sheet(first).id("practice-first").children(link).when(
            self.practice != Practice::Beside,
            |d| {
                let shade = hsla(look.roles.accent).opacity(look.ui.tabs.drop_tint);
                d.drag_over::<Sheet>(move |s, _, _, _| s.bg(shade))
                    .on_drop(cx.listener(|s, _: &Sheet, _, cx| s.practise(Did::Open, cx)))
            },
        );
        div()
            .flex_none()
            .h(look.g(look.ui.settings.welcome.practice))
            .mb(look.g(look.ui.settings.welcome.gap))
            .flex()
            .flex_col()
            .gap(gap)
            .children(tabs)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .gap(gap)
                    .child(left)
                    .when(self.practice == Practice::Beside, |d| {
                        d.child(self.second(second, away, cx))
                    }),
            )
            .into_any_element()
    }

    /// The first tab, which takes the second, and the second until it has joined it.
    fn practice_tabs(&self, first: &Sheet, second: &Sheet, cx: &mut Context<Self>) -> AnyElement {
        let look = &self.look;
        let tb = &look.ui.tabs;
        let held = (look.clone(), second.clone());
        let target = tab(look, first)
            .id("practice-target")
            .bg(look.raised())
            .shadow(look.shadows().sm)
            .on_drag_move(cx.listener(|s, ev: &DragMoveEvent<Sheet>, _, cx| {
                let over = ev.bounds.contains(&ev.event.position);
                let did = if over {
                    Did::Over(Instant::now())
                } else {
                    Did::Off
                };
                s.practise(did, cx)
            }))
            .on_drop(cx.listener(|s, _: &Sheet, _, cx| s.practise(Did::LetGo, cx)))
            .when(self.practice == Practice::Rested, |d| {
                d.child(
                    div()
                        .absolute()
                        .inset_0()
                        .rounded(look.g(tb.radius))
                        .corner_shape(CornerShape::Continuous)
                        .bg(hsla(look.roles.accent).opacity(tb.drop_tint)),
                )
            });
        let other = tab(look, second)
            .id("practice-tab")
            .cursor_grab()
            .bg(look.wash(look.ui.settings.row.hover))
            .hover(|d| d.bg(look.wash(tb.hover)))
            .on_drag(second.clone(), move |_, _, _, cx| {
                let (look, sheet) = held.clone();
                cx.new(|_| Dragged(look, sheet))
            });
        div()
            .flex_none()
            .flex()
            .gap(look.g(tb.gap))
            .child(target)
            .when(self.practice != Practice::Beside, |d| d.child(other))
            .into_any_element()
    }

    /// The web address in the first sheet: it opens where the person's links do.
    fn practice_link(&self, to: &str, cx: &mut Context<Self>) -> AnyElement {
        let look = &self.look;
        let url = to.to_owned();
        reach(div().id("practice-link"), look)
            .self_start()
            .cursor_pointer()
            .font(look.mono(false, false))
            .text_size(look.px(look.ui.kind.size))
            .line_height(look.px(look.ui.kind.row))
            .text_color(hsla(look.roles.accent))
            .underline()
            .role(Role::Link)
            .aria_label(SharedString::from(url.clone()))
            .child(url.clone())
            .on_click(cx.listener(move |s, _, _, cx| match s.look.ui.links.opens {
                LinksIn::Split => s.practise(Did::Open, cx),
                LinksIn::Browser => cx.open_url(&url),
            }))
            .into_any_element()
    }

    /// The second sheet as it comes in beside the first, with the button that sends it away (the action `away`'s).
    fn second(&self, sheet: &Sheet, away: &str, cx: &mut Context<Self>) -> AnyElement {
        let look = &self.look;
        let ui = &look.ui.settings.welcome;
        let [a, b, c, d] = look.moves.ease;
        let me = cx.entity().downgrade();
        let button = look.ui.actions.get(away).map(|act| {
            div()
                .absolute()
                .top(look.g(ui.pad / 2.))
                .right(look.g(ui.pad / 2.))
                .child(glyph(
                    "practice-away",
                    look,
                    act.icon.clone(),
                    act.label.clone(),
                    move |_, cx| {
                        let _ = me.update(cx, |s, cx| s.practise(Did::Leave, cx));
                    },
                ))
        });
        self.sheet(sheet)
            .children(button)
            .animate("practice second")
            .fade_in()
            .duration(Duration::from_millis(look.moves.pop as u64))
            .curve(Cubic::new(a, b, c, d))
            .move_x(look.g(ui.gutter), px(0.))
            .into_any_element()
    }

    /// A small terminal with the sheet's lines.
    fn sheet(&self, sheet: &Sheet) -> Div {
        let look = &self.look;
        let (ui, kind) = (&look.ui.settings, &look.ui.kind);
        let text = (look.px(kind.size), look.px(kind.row));
        picture(look, &sheet.lines, &look.roles, text)
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .p(look.g(ui.welcome.pad))
            .rounded(look.g(ui.page.card_radius))
            .shadow(look.shadows().sm)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_practice_goes_as_the_window_does() {
        let now = Instant::now();
        let later = now + Duration::from_secs(1);
        let over = Practice::Over { since: now };
        use Practice::{Apart, Beside, Rested};
        // (before, [over it, off it, waited, waited since another time, let go, open, leave])
        let table = [
            (
                Apart,
                [
                    Practice::Over { since: later },
                    Apart,
                    Apart,
                    Apart,
                    Apart,
                    Beside,
                    Apart,
                ],
            ),
            (over, [over, Apart, Rested, over, Apart, Beside, Apart]),
            (
                Rested,
                [Rested, Apart, Rested, Rested, Beside, Beside, Apart],
            ),
            (
                Beside,
                [Beside, Beside, Beside, Beside, Beside, Beside, Apart],
            ),
        ];
        let did = [
            Did::Over(later),
            Did::Off,
            Did::Waited(now),
            Did::Waited(later),
            Did::LetGo,
            Did::Open,
            Did::Leave,
        ];
        for (was, want) in table {
            for (did, want) in did.into_iter().zip(want) {
                assert_eq!(was.next(did), want, "{was:?} {did:?}");
            }
        }
    }
}
