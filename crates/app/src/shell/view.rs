//! Drawing the window: the tabs, the bar and its buttons, the rail, what hangs over the window, the body and its
//! drags, the frame's field and the wallpaper.

use super::tabdrag::{Shown, shown};
use super::{ACTIONS, Ask, Drag, MENUS, Menu, Over, Scute, Shut, Split, Spot, Tab, state_of};
use crate::look::{Room, Screen, hsla, room};
use crate::menu::Place;
use crate::programs::{app_icon, tile};
use crate::wallpaper;
use parallax::gpui::{
    Anchor, AnyElement, App, Context, CornerShape, CustomMaterial, Div, ExternalPaths, FontWeight,
    InteractiveElement, IntoElement, KeyDownEvent, MouseButton, MouseMoveEvent, ParentElement,
    Render, Role, SharedString, Stateful, StatefulInteractiveElement, Styled, StyledTransform,
    Window, canvas, div, px,
};
use parallax::gpui::{ImageSource, img};
use parallax::icons::icon;
use parallax::motion::curves::Cubic;
use parallax::motion::{Timing, Transition};
use parallax::prelude::*;
use parallax::widgets::Scaffold;
use parallax_style::layout_id::LayoutIdExt as _;
use parallax_style::transition::{Props, TransitionExt as _};
use scute_config::{Rgb, Side, mix};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

/// What a bar button does when pressed: an action, or a menu hung from a corner.
#[derive(Clone, Copy)]
enum Press {
    Act(&'static str),
    Open(Menu),
}

fn tone(c: Rgb, a: f32) -> [f32; 4] {
    let [r, g, b, _] = rgba(c);
    [r, g, b, a]
}

fn rgba(c: Rgb) -> [f32; 4] {
    [
        f32::from(c.0[0]) / 255.,
        f32::from(c.0[1]) / 255.,
        f32::from(c.0[2]) / 255.,
        1.,
    ]
}

/// Where things landed on screen, by slot (`SEEN_*`), as (x, y, w, h) in window px: the frame's shader casts the
/// shadows of what it can see, so it needs their real places. A change draws one more frame.
fn measure(seen: &Rc<Cell<[[f32; 4]; 3]>>, slot: usize) -> impl IntoElement {
    let seen = seen.clone();
    canvas(
        |_, _, _| (),
        move |b, _, window, _| {
            let at = [
                b.origin.x.into(),
                b.origin.y.into(),
                b.size.width.into(),
                b.size.height.into(),
            ];
            let mut all = seen.get();
            if all[slot] != at {
                all[slot] = at;
                seen.set(all);
                window.refresh();
            }
        },
    )
    .absolute()
    .inset_0()
}
/// Where a pane or a run landed, kept in `spots` by its `Spot`.
pub(super) fn spot(spots: &Rc<RefCell<HashMap<Spot, [f32; 4]>>>, key: Spot) -> impl IntoElement {
    let spots = spots.clone();
    canvas(
        |_, _, _| (),
        move |b, _, _, _| {
            let at = [
                b.origin.x.into(),
                b.origin.y.into(),
                b.size.width.into(),
                b.size.height.into(),
            ];
            spots.borrow_mut().insert(key.clone(), at);
        },
    )
    .absolute()
    .inset_0()
}
const SEEN_BODY: usize = 0;
const SEEN_SHEET: usize = 1;
const SEEN_PILL: usize = 2;

impl Render for Scute {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The chrome is sized for the screen the window is on: another density or width (another monitor, an OS
        // zoom) sizes it again, icons and all.
        if self.look.screen != Screen::of(window, cx) {
            self.wear(window, cx);
        }
        self.drop_stale_drag();
        let mut tabs = self.tabs_view(window, cx);
        let bar = self.bar(&mut tabs, cx);
        let rail = self.rail(tabs, cx);
        // The rail's edge: the gap beside it, dragged to make it wider or narrower.
        let edge = (self.side != Side::Top && self.tabs_open).then(|| {
            div()
                .id("rail-edge")
                .flex_none()
                .w(self.look.g(self.look.ui.tabs.rail_edge))
                .h_full()
                .cursor_col_resize()
                .role(Role::Splitter)
                .aria_label("Tab list width")
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|s, _, window, cx| s.start_drag(Drag::Rail, window, cx)),
                )
        });
        let palette = self.overlay(window, cx);
        // The window is called what its active tab is.
        let title = self
            .tabs
            .get(self.active)
            .map(|t| self.tab_name(t, cx))
            .unwrap_or_default();
        if title != self.title {
            window.set_window_title(&title);
            self.title = title;
        }

        // The active tab's sheets, or only its focused pane while zoomed.
        let pages = self.tabs.get(self.active).map(|t| {
            let focused = t.focused.entity_id();
            let zoomed = Split::Pane(t.focused.clone());
            let shown = if t.zoomed { &zoomed } else { &t.root };
            self.sheets(shown, Vec::new(), focused, cx)
        });
        let pages = div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .child(measure(&self.seen, SEEN_SHEET))
            .map(|d| match &self.settings {
                Some((s, _)) => d.child(s.clone()),
                None => d.children(pages),
            });
        let body = self
            .body(cx)
            .children(palette)
            .children(rail)
            .children(edge)
            .child(pages);
        let scaffold = self.scaffold(bar, body, window, cx);
        let picture = self.picture(window);
        let me = cx.entity().downgrade();
        let toast = crate::toast::layer(&self.look, &self.toast, move |_, cx| {
            let _ = me.update(cx, |s, cx| s.toasted(crate::toast::Event::Dismiss, cx));
        });
        div()
            .id("scute-wallpaper")
            .size_full()
            .children(picture)
            .child(scaffold)
            .children(self.ghost(cx))
            .children(self.follow_tab(cx))
            .children(toast)
            .on_drop(cx.listener(|_, paths: &ExternalPaths, _, cx| {
                wallpaper::take(paths.paths().to_vec(), cx)
            }))
    }
}

impl Scute {
    /// The tabs. Along the top: a row in a frosted well, each a coloured tile and the title, short. Down the side: a
    /// list straight on the field. Either way the active one wears the milky pill, which slides between them.
    fn tabs_view(&mut self, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        for t in &self.tabs {
            let command = t.focused.read(cx).program();
            if self.app_icons.contains_key(&command) {
                continue;
            }
            // Looked for off this thread, as it reads every desktop entry there is; our glyph stands in until then.
            self.app_icons.insert(command.clone(), None);
            cx.spawn(async move |this, cx| {
                let name = command.clone();
                let found = cx
                    .background_executor()
                    .spawn(async move { app_icon(&name) });
                if let icon @ Some(_) = found.await {
                    let _ = this.update(cx, |s, cx| {
                        s.app_icons.insert(command, icon);
                        cx.notify()
                    });
                }
            })
            .detach();
        }
        let ui = &self.look.ui;
        let (room, _) = room(window.viewport_size().map(f32::from), ui.grid, &ui.fit);
        // In a tight window a tab along the top may narrow to its icon.
        let tab_least = match room {
            Room::Tight => ui.tabs.min_width_tight,
            Room::Regular | Room::Wide => ui.tabs.min_width,
        };
        (self.tabs.iter().enumerate())
            .map(|(i, t)| self.tab(i, t, tab_least, cx))
            .collect()
    }

    /// Tab `t`, the `i`th: its tile, its name (typed in place while renamed), the menus hung under it and its close
    /// button; the active one wears the pill.
    fn tab(&self, i: usize, t: &Tab, tab_least: f32, cx: &mut Context<Self>) -> AnyElement {
        let (r, ui) = (&self.look.roles, &self.look.ui);
        let tb = &ui.tabs;
        let g = |n: f32| self.look.g(n);
        let hover = cx.theme().motion.hover.clone();
        let squircle = CornerShape::Continuous;
        let top = self.side == Side::Top;
        let round = SharedString::from(ui.kind.round.clone());
        let on = i == self.active;
        let tile = self.tab_tile(i, t, cx);
        let tid = t.id;
        let hung = self.tab_menu(tid, cx);
        let renaming = if let Over::Rename { tab, text } = &self.over
            && *tab == tid
        {
            Some(text.clone())
        } else {
            None
        };
        let label = renaming.clone().unwrap_or_else(|| self.tab_name(t, cx));
        let caret = renaming.map(|_| {
            div()
                .flex_none()
                .w(px(ui.palette.caret))
                .h(g(ui.menu.icon))
                .bg(hsla(r.accent))
        });
        let moving = self.moving(i, t.id);
        let landed = match &self.drag {
            Some(Drag::Landing { tab, by }) if *tab == tid => Some(by[self.along()]),
            Some(
                Drag::Landing { .. } | Drag::Tab(_) | Drag::Rail | Drag::Gap(..) | Drag::Aside(_),
            )
            | None => None,
        };
        let tab = div()
            .id(("tab", tid))
            .group("tab")
            .relative()
            .size_full()
            .flex()
            .items_center()
            .gap(g(tb.gap))
            .map(|d| {
                let [l, r] = if top { tb.pad } else { tb.side_pad };
                d.pl(g(l)).pr(g(r))
            })
            .rounded(g(tb.radius))
            .corner_shape(squircle)
            .cursor_pointer()
            .font_family(round)
            // Every tab stands on frost of its own, so it reads over the busiest field: quiet ones lightly,
            // lifting under the pointer; the active one wears the milky pill.
            .when(!on, |d| {
                d.backdrop(self.look.milk(tb.milk))
                    .hover(|d| d.bg(self.look.wash(tb.hover)))
                    .active(|d| d.bg(self.look.wash(tb.press)))
            })
            .role(Role::Tab)
            .aria_label(SharedString::from(label.clone()))
            .aria_selected(on)
            .map(|d| Self::tab_moves(d, tid, cx))
            .child(spot(&self.spots, Spot::Tab(tid)))
            .when(on, |d| d.child(self.pill(cx)))
            .child(tile)
            .child(
                div()
                    .relative()
                    // Named in place, the caret follows the words.
                    .map(|d| {
                        if caret.is_some() {
                            d.flex_none()
                        } else {
                            d.flex_1()
                        }
                    })
                    .min_w_0()
                    .truncate()
                    .text_color(hsla(r.ink).opacity(if on { 1. } else { tb.quiet }))
                    .font_weight(if on {
                        FontWeight::MEDIUM
                    } else {
                        FontWeight::NORMAL
                    })
                    .child(label),
            )
            .children(caret)
            .children(hung)
            .child(self.tab_close(i, tid, cx))
            // Let go, it is drawn as lifted as the copy that carried it, then settles as a hover does.
            .when(landed.is_some(), |d| d.scale(tb.lift))
            .transition(
                Props::COLORS | Props::SCALE,
                if landed.is_some() { self.now() } else { hover },
            )
            .starting_style(|s| s.opacity(0.));
        // Its place in the row: as wide as a tab gets along the top, narrowing together when the row is full (the
        // strip is then as wide as its tabs and cuts none of them). Dragging slides it here, not in the layout, so
        // the pill's own glide (a layout id) is left alone. The dragged one is drawn by its copy over everything
        // (`ghost`): its place only moves along, unseen, so a click still finds it.
        let (offset, gone) = match moving {
            Shown::Still => (0., false),
            Shown::Slid(by) => (by, false),
            Shown::Lifted(by) => (by, true),
            Shown::Gone => (0., true),
        };
        let offset = px(offset + landed.unwrap_or(0.));
        div()
            .id(("tab-place", tid))
            .relative()
            .when(top, |d| {
                d.flex_none()
                    .flex_shrink(1.)
                    .w(g(tb.max_width))
                    .min_w(g(tab_least))
                    .h(g(tb.height))
                    .translate_x(offset)
            })
            .when(!top, |d| d.h(g(tb.side_height)).translate_y(offset))
            .opacity(if gone { 0. } else { 1. })
            .child(tab)
            .transition(Props::TRANSLATE | Props::OPACITY, self.tab_motion(tid, cx))
            .into_any_element()
    }

    /// A tab's coloured tile: its program's icon, or its mark, pinging when it wants attention.
    fn tab_tile(&self, i: usize, t: &Tab, cx: &App) -> impl IntoElement + use<> {
        let p = t.focused.read(cx);
        let command = p.program();
        let own = self.app_icons.get(&command).cloned().flatten();
        tile(
            &self.look,
            &command,
            self.look.ui.programs.state(state_of(p)),
            own,
            ("ping", i),
        )
    }

    /// How tab `i` (`tid`) sits in the row while a tab is dragged (`tabdrag::shown`).
    fn moving(&self, i: usize, tid: u64) -> Shown {
        match &self.drag {
            Some(Drag::Tab(d)) => {
                let along = self.along();
                let moved = d.at[along] - d.press[along];
                debug_assert_eq!(d.tab == tid, d.from == i);
                shown(i, d.from, &d.aim, moved, &d.rests, along)
            }
            Some(Drag::Landing { .. } | Drag::Rail | Drag::Gap(..) | Drag::Aside(_)) | None => {
                Shown::Still
            }
        }
    }

    /// How a tab's place moves: the dragged one with the pointer, at once; on landing, everything at once for one
    /// frame (the row is new, each tab drawn where it was); else gliding, as the others make room and it eases in.
    fn tab_motion(&self, tid: u64, cx: &App) -> Transition {
        match &self.drag {
            Some(Drag::Tab(d)) if d.tab == tid => self.now(),
            Some(Drag::Landing { .. }) => self.now(),
            Some(Drag::Tab(_) | Drag::Rail | Drag::Gap(..) | Drag::Aside(_)) | None => {
                cx.theme().motion.fast_spatial.clone()
            }
        }
    }

    /// A transition that is no transition: the value is drawn where it is set, this frame.
    fn now(&self) -> Transition {
        Transition::from(Timing::new(Duration::ZERO, Cubic::new(0., 0., 1., 1.)))
    }

    /// The dragged tab, drawn over everything: lifted milky frost with its tile and name, as big as it was in the row;
    /// along the row while it would land there, under the pointer once it has left it (beside a pane, or away).
    pub(super) fn ghost(&self, cx: &App) -> Option<impl IntoElement + use<>> {
        let Some(Drag::Tab(d)) = &self.drag else {
            return None;
        };
        let (t, [x, y, w, h]) = (self.tabs.get(d.from)?, *d.rests.get(d.from)?);
        let along = self.along();
        let moved = d.at[along] - d.press[along];
        let [left, top] = match shown(d.from, d.from, &d.aim, moved, &d.rests, along) {
            Shown::Lifted(by) => {
                let mut o = [x, y];
                o[along] += by;
                o
            }
            Shown::Gone => [d.at[0] - d.press[0] + x, d.at[1] - d.press[1] + y],
            Shown::Still | Shown::Slid(_) => return None,
        };
        let (r, ui) = (&self.look.roles, &self.look.ui);
        let tb = &ui.tabs;
        let g = |n: f32| self.look.g(n);
        let [l, rr] = if self.side == Side::Top {
            tb.pad
        } else {
            tb.side_pad
        };
        Some(
            div()
                .id("tab-ghost")
                .absolute()
                .left(px(left))
                .top(px(top))
                .w(px(w))
                .h(px(h))
                .flex()
                .items_center()
                .gap(g(tb.gap))
                .pl(g(l))
                .pr(g(rr))
                .rounded(g(tb.radius))
                .corner_shape(CornerShape::Continuous)
                .font_family(SharedString::from(ui.kind.round.clone()))
                .backdrop(self.look.milk(tb.pill).fallback(hsla(r.raised_hover)))
                .text_color(hsla(r.ink))
                .font_weight(FontWeight::MEDIUM)
                .child(self.tab_tile(d.from, t, cx))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(self.tab_name(t, cx)),
                )
                .scale(tb.lift)
                // Lifts off as it starts to move.
                .transition(Props::SCALE, cx.theme().motion.hover.clone())
                .starting_style(|s| s.scale(1.)),
        )
    }

    /// The milky pill the active tab wears; it slides from tab to tab.
    fn pill(&self, cx: &App) -> impl IntoElement + use<> {
        let tb = &self.look.ui.tabs;
        div()
            .absolute()
            .inset_0()
            .rounded(self.look.g(tb.radius))
            .corner_shape(CornerShape::Continuous)
            .backdrop(
                self.look
                    .milk(tb.pill)
                    .fallback(hsla(self.look.roles.raised_hover)),
            )
            .child(measure(&self.seen, SEEN_PILL))
            .layout_id("tab-pill")
            .with_transition(cx.theme().motion.fast_spatial.clone())
    }

    /// What a tab does under the pointer. In the bar a press on a tab picks it; it doesn't move the window. Twice
    /// names it in place; the middle button closes it; the right one opens its menu; dragged, it takes another tab's
    /// place.
    fn tab_moves(d: Stateful<Div>, tid: u64, cx: &Context<Self>) -> Stateful<Div> {
        d.on_mouse_down(
            MouseButton::Left,
            cx.listener(move |s, ev: &parallax::gpui::MouseDownEvent, window, cx| {
                window.prevent_default();
                s.press_tab(tid, ev.position, cx)
            }),
        )
        .on_click(
            cx.listener(move |s, ev: &parallax::gpui::ClickEvent, window, cx| {
                cx.stop_propagation();
                // By id: a drag may have moved it since it was drawn, or taken it away.
                let Some(i) = s.tabs.iter().position(|t| t.id == tid) else {
                    return;
                };
                s.select(i, window, cx);
                if ev.click_count() == 2 {
                    s.rename(tid, window, cx)
                }
            }),
        )
        .on_aux_click(
            cx.listener(move |s, ev: &parallax::gpui::ClickEvent, window, cx| {
                if ev.is_middle_click() {
                    cx.stop_propagation();
                    s.shut(Shut::Tab(tid), true, window, cx)
                }
            }),
        )
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |s, _, window, cx| {
                cx.stop_propagation();
                window.prevent_default();
                s.open(Over::Tab(tid), window, cx)
            }),
        )
    }

    /// The tab's own menus hang under it: its right-click menu, and the question before closing.
    fn tab_menu(&self, tid: u64, cx: &mut Context<Self>) -> Option<Div> {
        match self.menu() {
            Some(m @ Menu::Tab(id)) if id == tid => Some(m),
            Some(m @ Menu::Confirm(Shut::Tab(id) | Shut::Others(id))) if id == tid => Some(m),
            Some(
                Menu::Tab(_)
                | Menu::Confirm(_)
                | Menu::Sessions
                | Menu::Activity
                | Menu::Commands
                | Menu::Prompt,
            )
            | None => None,
        }
        .map(|m| {
            div()
                .absolute()
                .top(self.look.g(9.))
                .left_0()
                .child(self.menu_panel(self.menu_rows(m, cx), Place::Hang(Anchor::TopLeft), cx))
        })
    }

    /// The cross that closes tab `tid`, shown while the pointer is over its tab.
    fn tab_close(&self, i: usize, tid: u64, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (r, tb) = (&self.look.roles, &self.look.ui.tabs);
        let g = |n: f32| self.look.g(n);
        let close_tab = cx.listener(move |s, _, window, cx| {
            cx.stop_propagation();
            s.shut(Shut::Tab(tid), true, window, cx)
        });
        div()
            .id(("close", i))
            .relative()
            .flex_none()
            .size(g(tb.close))
            .flex()
            .items_center()
            .justify_center()
            .rounded(g(tb.tile_radius))
            .corner_shape(CornerShape::Continuous)
            .opacity(0.)
            .group_hover("tab", |d| d.opacity(1.))
            .hover(|d| d.bg(self.look.wash(tb.close_hover)))
            .role(Role::Button)
            .aria_label("Close tab")
            .on_click(close_tab)
            .child(icon("x").color(hsla(r.ink3)))
            .transition(
                Props::OPACITY | Props::COLORS,
                cx.theme().motion.hover.clone(),
            )
    }

    /// The bar: its buttons as `ui.json` `bar.buttons` lists them; the tabs (or, down the side, the space) go in at
    /// `bar.stripAt`, the rest at the right end. A menu hangs from under its button. Along the top the tabs are taken
    /// from `tabs` into the strip.
    fn bar(&self, tabs: &mut Vec<AnyElement>, cx: &mut Context<Self>) -> Div {
        let (ui, top) = (&self.look.ui, self.side == Side::Top);
        let (tb, bar_ui) = (&ui.tabs, &ui.bar);
        let g = |n: f32| self.look.g(n);
        let mut buttons: Vec<AnyElement> = Vec::new();
        for (i, b) in bar_ui.buttons.iter().enumerate() {
            let menu = b.menu.as_ref().map(|m| MENUS.iter().find(|(n, _)| n == m));
            let act = ACTIONS.iter().find(|(n, ..)| *n == b.act).map(|(n, ..)| *n);
            let press = match (menu, act) {
                (Some(Some((_, m))), _) => Press::Open(*m),
                (None, Some(name)) => Press::Act(name),
                _ => {
                    log::warn!("bar button {}: no such action or menu", b.label);
                    continue;
                }
            };
            // Showing or hiding the tabs is for the side rail; along the top they're always there.
            if top && b.act == "tabs" {
                continue;
            }
            buttons.push(self.bar_button(i, &b.icon, &b.label, press, cx));
        }
        let strip_at = buttons.len().min(
            bar_ui
                .buttons
                .iter()
                .take(bar_ui.strip_at)
                .filter(|b| !(top && b.act == "tabs"))
                .count(),
        );
        let after = buttons.split_off(strip_at);

        let strip = div()
            .id("tab-strip")
            .flex_initial()
            .min_w_0()
            // More tabs than fit scroll along the row (and down the rail).
            .overflow_x_scroll()
            .h(g(tb.strip))
            .flex()
            .items_center()
            .gap(g(tb.strip_gap))
            .role(Role::TabList)
            .aria_label("Tabs");
        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .items_center()
            .gap(g(bar_ui.gap))
            // The same room at the bar's end as at its start (`chrome::bar_end`).
            .pr(crate::chrome::bar_end(&ui.bar))
            .children(buttons)
            .map(|d| {
                if top {
                    d.child(strip.children(tabs.drain(..)))
                } else {
                    d
                }
            })
            // The rest keep one place, at the right end, however many tabs there are.
            .child(div().flex_1())
            .children(after)
    }

    /// One of the bar's buttons, our own: on a little frost of its own, so it reads over the busy field. A press on
    /// it is its own: it neither moves the window nor, pressed twice, zooms it (the bar zooms on any double click
    /// that reaches it). A menu's button stays lit while its menu is open, and the menu hangs from it.
    fn bar_button(
        &self,
        i: usize,
        glyph: &str,
        label: &str,
        press: Press,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (r, bar_ui) = (&self.look.roles, &self.look.ui.bar);
        let g = |n: f32| self.look.g(n);
        // Rex's questions hang from the sessions button.
        let shown = match (press, self.menu()) {
            (Press::Open(Menu::Sessions), Some(Menu::Prompt)) => Some(Menu::Prompt),
            (Press::Open(m), Some(o)) if m == o => Some(o),
            _ => None,
        };
        let open = shown.is_some();
        let menu = match (press, shown) {
            (Press::Open(_), Some(m)) => {
                Some(self.menu_panel(self.menu_rows(m, cx), Place::Hang(Anchor::TopLeft), cx))
            }
            _ => None,
        };
        div()
            .id(("bar-button", i))
            .relative()
            .flex_none()
            .size(g(bar_ui.button))
            .flex()
            .items_center()
            .justify_center()
            .rounded(g(bar_ui.radius))
            .corner_shape(CornerShape::Continuous)
            .backdrop(self.look.milk(bar_ui.milk))
            .cursor_pointer()
            .when(open, |d| d.bg(self.look.wash(bar_ui.lit)))
            .hover(|d| d.bg(self.look.wash(bar_ui.hover)))
            .active(|d| d.bg(self.look.wash(bar_ui.press)))
            .role(Role::Button)
            .aria_label(SharedString::from(label.to_owned()))
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .on_click(cx.listener(move |s, _, window, cx| {
                cx.stop_propagation();
                match press {
                    Press::Act(name) => s.act(name, window, cx),
                    // The same press in the same place shuts what it opened.
                    Press::Open(m) if s.menu() == Some(m) => s.open(Over::None, window, cx),
                    Press::Open(Menu::Sessions) => s.ask(Ask::Filter, "", window, cx),
                    Press::Open(Menu::Activity) => {
                        let query = String::new();
                        s.open(Over::Activity { query }, window, cx)
                    }
                    Press::Open(Menu::Commands) => s.open(Over::Commands, window, cx),
                    // Hung from a tab or raised by Rex, never from a button of the bar.
                    Press::Open(Menu::Tab(_) | Menu::Confirm(_) | Menu::Prompt) => {}
                }
            }))
            .child(icon(SharedString::from(glyph.to_owned())).color(hsla(r.ink)))
            .children(menu.map(|m| div().absolute().top(g(bar_ui.drop)).left_0().child(m)))
            .transition(Props::COLORS, cx.theme().motion.hover.clone())
            .into_any_element()
    }

    /// Down the side: the tabs on the field, the rail sliding open and shut; what it holds keeps its width, so
    /// nothing reflows while it moves. Along the top there is none.
    fn rail(&self, tabs: Vec<AnyElement>, cx: &App) -> Option<impl IntoElement + use<>> {
        let rail_w = self.rail_w;
        (self.side != Side::Top).then(|| {
            div()
                .id("rail")
                .flex_none()
                .h_full()
                .overflow_hidden()
                .w(if self.tabs_open { rail_w } else { px(0.) })
                .opacity(if self.tabs_open { 1. } else { 0. })
                .role(Role::TabList)
                .aria_label("Tabs")
                .child(
                    div()
                        .id("rail-tabs")
                        .w(rail_w)
                        .h_full()
                        .overflow_y_scroll()
                        .flex()
                        .flex_col()
                        .gap(self.look.g(self.look.ui.tabs.rail_gap))
                        .children(tabs),
                )
                // Following the pointer while it's dragged; easing only when it opens or shuts.
                .transition(
                    Props::OPACITY | Props::SIZE,
                    if self.drag == Some(Drag::Rail) {
                        Transition::from(Timing::new(Duration::ZERO, Cubic::new(0., 0., 1., 1.)))
                    } else {
                        cx.theme().motion.fast_spatial.clone()
                    },
                )
        })
    }

    /// What hangs over the window outside the bar and the tabs: the palette, a menu with a field on top, across the
    /// middle near the top; and the question before the window closes, where the pointer was.
    fn overlay(&self, window: &Window, cx: &mut Context<Self>) -> Option<Div> {
        match &self.over {
            Over::Palette { step, query, lit } => {
                let rows = self.palette_menu(*step, query, *lit, cx);
                let top = window.viewport_size().height * self.look.ui.palette.top;
                // The wheel moves the lit row through every match.
                let wheel = cx.listener(|s, ev: &parallax::gpui::ScrollEvent, window, cx| {
                    let dy = f32::from(
                        ev.delta
                            .pixel_delta(window.line_height(), window.viewport_size())
                            .y,
                    );
                    if dy != 0. {
                        cx.stop_propagation();
                        s.move_lit(if dy < 0. { 1 } else { -1 }, cx);
                        cx.notify()
                    }
                });
                Some(
                    div()
                        .absolute()
                        .top(top)
                        .left_1_2()
                        .on_scroll(wheel)
                        .child(self.menu_panel(rows, Place::Hang(Anchor::TopCenter), cx)),
                )
            }
            Over::Quit(at) => Some(div().absolute().top_0().left_0().child(self.menu_panel(
                self.menu_rows(Menu::Confirm(Shut::Window), cx),
                Place::At(*at),
                cx,
            ))),
            Over::None
            | Over::Rename { .. }
            | Over::Activity { .. }
            | Over::Sessions { .. }
            | Over::Commands
            | Over::Tab(_)
            | Over::Confirm(_)
            | Over::Prompt { .. } => None,
        }
    }

    /// The body under the bar: the keys, the system's menu bar, the drags of the rail's edge and a split's gap, and
    /// the typing while something is open over the window.
    fn body(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let ui = &self.look.ui;
        div()
            .id("scute")
            .relative()
            .size_full()
            .flex()
            .when(self.side == Side::Right, |d| d.flex_row_reverse())
            .px(self.look.g(ui.window.inset))
            .pb(self.look.g(ui.window.inset))
            .font_family(SharedString::from(ui.kind.text.clone()))
            .text_color(hsla(self.look.roles.ink))
            .on_key_down(cx.listener(|s, ev: &KeyDownEvent, window, cx| s.key(ev, window, cx)))
            // A pick from the system's menu bar is the same action a key or our own menu runs.
            .on_action(
                cx.listener(|s, run: &crate::chrome::Run, window, cx| s.act(run.0, window, cx)),
            )
            .on_mouse_move(
                cx.listener(|s, ev: &MouseMoveEvent, window, cx| s.dragged(ev, window, cx)),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|s, _, window, cx| s.drag_ended(window, cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|s, _, window, cx| s.drag_ended(window, cx)),
            )
            // While typing (the palette, a tab's name) or with a menu open, the typing keys come here first.
            .capture_key_down(cx.listener(|s, ev: &KeyDownEvent, window, cx| {
                if !matches!(s.over, Over::None) {
                    s.typed(ev, window, cx)
                }
            }))
            .child(measure(&self.seen, SEEN_BODY))
    }

    /// The pointer moved over the body: a split's gap or the rail's edge being dragged follows it.
    fn dragged(&mut self, ev: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        // A release outside the window never arrives: a move with no button down ends the drag, as a release does.
        match (
            self.drag.clone(),
            ev.pressed_button == Some(MouseButton::Left),
        ) {
            (Some(Drag::Rail | Drag::Gap(..) | Drag::Aside(_)), false) => {
                return self.drag_ended(window, cx);
            }
            (Some(Drag::Rail), true) => {}
            (Some(Drag::Gap(path, i)), true) => return self.drag_gap(&path, i, ev, cx),
            (Some(Drag::Aside(pane)), true) => return self.drag_aside(pane, ev, cx),
            // A tab follows the pointer wherever it goes (`follow_tab`), not only over the body.
            (Some(Drag::Tab(_) | Drag::Landing { .. }) | None, _) => return,
        }
        // From the body's edge on the rail's side to the pointer, less the inset and half the edge.
        let [x, _, w, _] = self.seen.get()[SEEN_BODY];
        let (inset, t) = (self.look.ui.window.inset, &self.look.ui.tabs);
        let at = f32::from(ev.position.x);
        let off = f32::from(self.look.g(inset + t.rail_edge / 2.));
        let width = if self.side == Side::Right {
            x + w - at - off
        } else {
            at - x - off
        };
        let (lo, hi) = (self.look.g(t.rail_min), self.look.g(t.rail_max));
        self.rail_w = px(width).clamp(lo.min(hi), lo.max(hi));
        cx.notify()
    }

    /// The button let go, in the window or out of it: a drag ends, and what it changed is kept.
    fn drag_ended(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.drag {
            Some(Drag::Rail | Drag::Gap(..) | Drag::Aside(_)) => {
                self.drag = None;
                self.keep_sizes(cx);
                self.save(window, cx);
            }
            // A tab is let go where `follow_tab` hears it, over the bar or out of the window too.
            Some(Drag::Tab(_) | Drag::Landing { .. }) | None => {}
        }
        cx.notify()
    }

    /// The window's frame around the bar and the body: the field (shaders/frame.wgsl) under everything, casting the
    /// traced shadows of the sheets and the pill.
    fn scaffold(&self, bar: Div, body: Stateful<Div>, window: &Window, cx: &App) -> Scaffold {
        let ui = &self.look.ui;
        let frame = self.frame(window, cx);
        // The Scaffold's own ground would cover the field (a backdrop draws under its element's background).
        Scaffold::new("scute-frame")
            .window_chrome(crate::chrome::CHROME)
            .fixed()
            .bg(parallax::gpui::transparent_black())
            .when_some(frame.map(|m| m.reach(ui.wallpaper.blur)), |s, m| {
                s.backdrop(m)
            })
            .map(|s| match crate::chrome::CHROME.draws_bar(window) {
                // Our bar is the window's title bar.
                true => s.title_bar_child(bar).child(body),
                // The system drew its own title bar (Windows): its menu bar goes on the window, and our bar is the
                // first row under them.
                false => s.child(
                    div()
                        .size_full()
                        .flex()
                        .flex_col()
                        .child(parallax_system::AppMenuBar::new())
                        .child(
                            div()
                                .flex_none()
                                .h(px(ui.bar.height))
                                .px(px(ui.bar.inset))
                                .flex()
                                .items_center()
                                .child(bar),
                        )
                        .child(div().flex_1().min_h_0().child(body)),
                ),
            })
    }

    /// The field's material, from the theme and where the body, the sheets and the pill landed; `None` while its
    /// shader is not registered.
    fn frame(&self, window: &Window, cx: &App) -> Option<CustomMaterial> {
        let (r, light, ui) = (&self.look.roles, self.look.light, &self.look.ui);
        let b = &ui.backdrop;
        let unit = window.scale_factor().round().max(1.);
        let seen = self.seen.get();
        let bar_h = f32::from(cx.theme().layout.scaffold.title_bar_height);
        let (ox, oy) = (seen[SEEN_BODY][0], seen[SEEN_BODY][1] - bar_h);
        let local = |s: usize| {
            let [x, y, w, h] = seen[s];
            if w > 0. {
                [x - ox, y - oy, w, h]
            } else {
                [-1e4, -1e4, 0., 0.]
            }
        };
        let side = |[l, d]: [f32; 2]| if light { l } else { d };
        let light_vignette = [side(b.glow), side(b.vignette)];
        self.frame_shader.map(|id| {
            let top_colour = r.frame;
            let bottom = mix(r.frame, r.ground, b.bottom);
            let [t0, t1, t2, _] = rgba(top_colour);
            let [b0, b1, b2, _] = rgba(bottom);
            CustomMaterial::new(id, hsla(top_colour))
                .param(0, [t0, t1, t2, unit])
                .param(1, [b0, b1, b2, 1. / b.size.max(1.)])
                .param(2, [light_vignette[0], light_vignette[1], b.fps, b.drift])
                // One ink, one grid (the owner's portfolio): dots in the theme's accent, glyphs in its ink.
                .param(
                    3,
                    tone(mix(top_colour, r.accent, b.dot_tone), b.dot_strength),
                )
                .param(4, tone(r.ink, b.glyph_strength))
                .param(5, [b.dots, b.glyphs, ui.pane.radius, b.shadow])
                .param(6, local(SEEN_SHEET))
                .param(7, local(SEEN_PILL))
        })
    }

    /// The wallpaper lies under it all, on the frame colour (where a contained picture leaves room); the frame's
    /// shader reads it as its ground. Pictures dropped on the frame (not on a pane) become the wallpaper.
    fn picture(&self, window: &Window) -> Option<Div> {
        let frame_on_show = self.film.as_ref().and_then(|(_, f)| f.clone());
        match &self.wallpaper {
            wallpaper::Shown::Picture(file, px_size) | wallpaper::Shown::Film(_, file, px_size) => {
                let area = window.viewport_size();
                let places = wallpaper::place(
                    &self.look.ui.wallpaper,
                    *px_size,
                    area,
                    window.scale_factor(),
                );
                let file: std::sync::Arc<std::path::Path> = file.as_path().into();
                Some(
                    div()
                        .absolute()
                        .size_full()
                        .bg(hsla(self.look.roles.frame))
                        .children(places.into_iter().map(move |b| {
                            let source: ImageSource = match &frame_on_show {
                                Some(f) => f.clone().into(),
                                None => file.clone().into(),
                            };
                            img(source)
                                .absolute()
                                .left(b.origin.x)
                                .top(b.origin.y)
                                .w(b.size.width)
                                .h(b.size.height)
                        })),
                )
            }
            _ => None,
        }
    }
}
