//! Drawing the window: the tabs, the bar and its buttons, the rail, what hangs over the window, the body and its
//! drags, and the window's frame around them.

use super::frame::{BESIDE_SHEET, Frame, Ground, In, Shows, only};
use super::motion::{Move, Moving, ease};
use super::sheets::Stands;
use super::tabdrag::{Aim, Shown, shown};
use super::{ACTIONS, Ask, Drag, MENUS, Menu, Over, Scute, Shut, Split, Spot, Tab, state_of};
use crate::look::{Room, Screen, hsla, now, room};
use crate::menu::Place;
use crate::programs::{app_icon, tile};
use crate::settings::Ground as Under;
use crate::wallpaper;
use parallax::gpui::{
    Anchor, AnyElement, App, Context, CornerShape, CustomMaterial, Div, ExternalPaths, FontWeight,
    InteractiveElement, IntoElement, KeyDownEvent, MouseButton, MouseMoveEvent, ParentElement,
    Render, Role, SharedString, Stateful, StatefulInteractiveElement, StyleRefinement, Styled,
    StyledTransform, Window, canvas, div, px,
};
use parallax::icons::icon;
use parallax::motion::curves::Cubic;
use parallax::motion::{Timing, Transition};
use parallax::prelude::*;
use parallax::widgets::Scaffold;
use parallax_style::layout_id::LayoutIdExt as _;
use parallax_style::transition::{Props, TransitionExt as _};
use scute_config::{Rgb, Side};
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

pub(super) fn tone(c: Rgb, a: f32) -> [f32; 4] {
    let [r, g, b, _] = rgba(c);
    [r, g, b, a]
}

pub(super) fn rgba(c: Rgb) -> [f32; 4] {
    [
        f32::from(c.0[0]) / 255.,
        f32::from(c.0[1]) / 255.,
        f32::from(c.0[2]) / 255.,
        1.,
    ]
}

/// Where things landed on screen, by slot (`SEEN_*`), as (x, y, w, h) in window px: the frame's shader
/// leaves out what a sheet covers, so it needs their real places. A change draws one more frame.
fn measure(seen: &Rc<Cell<[[f32; 4]; 2]>>, slot: usize) -> impl IntoElement {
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

/// Where a pane or a run landed, kept in `spots` by its `Spot`. Another width draws again: a header has fewer buttons in
/// a narrow pane.
pub(super) fn spot(spots: &Rc<RefCell<HashMap<Spot, [f32; 4]>>>, key: Spot) -> impl IntoElement {
    let spots = spots.clone();
    canvas(
        |_, _, _| (),
        move |b, _, window, _| {
            let at = [
                b.origin.x.into(),
                b.origin.y.into(),
                b.size.width.into(),
                b.size.height.into(),
            ];
            let was = spots.borrow_mut().insert(key.clone(), at);
            if was.is_none_or(|was| was[2] != at[2]) {
                window.refresh();
            }
        },
    )
    .absolute()
    .inset_0()
}
pub(super) const SEEN_BODY: usize = 0;
pub(super) const SEEN_SHEET: usize = 1;

impl Render for Scute {
    /// The frame, and on it the bar and the body, which are kept as they were drawn while only the frame changes.
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The chrome is sized for the screen the window is on: another density or width (another monitor, an OS
        // zoom) sizes it again, icons and all.
        if self.look.screen != Screen::of(window, cx) {
            self.wear(window, cx);
        }
        self.drop_stale_drag();
        let fps = self.look.ui.backdrop.fps;
        self.time = match fps > 0. {
            true => self.steps(fps).floor() as f32 / fps,
            false => 0.,
        };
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

        let (field, under, over) = match self.ground(window, cx) {
            Ground::Bare => (None, None, None),
            Ground::Whole(field) => (Some(field), Some(self.frame.clone()), None),
            Ground::Around(_) => (None, Some(self.frame.clone()), None),
            Ground::Beside { field, .. } => {
                let beside = only(field, BESIDE_SHEET);
                (Some(beside), None, Some(self.frame.clone()))
            }
        };
        let bar = StyleRefinement::default().flex_1().min_w_0().h_full();
        let bar = self.bar.clone().cached(bar);
        let body = match self.keeps_still(cx) {
            true => (self.body.clone())
                .cached(StyleRefinement::default().size_full())
                .into_any_element(),
            false => self.body.clone().into_any_element(),
        };
        let scaffold = self.scaffold(bar, over, body, field, window);
        let picture = self.picture(window);
        let me = cx.entity().downgrade();
        let toast = crate::toast::layer(&self.look, &self.toast, move |_, cx| {
            let _ = me.update(cx, |s, cx| s.toasted(crate::toast::Event::Dismiss, cx));
        });
        div()
            .id("scute-wallpaper")
            .size_full()
            .children(picture)
            .children(under)
            .child(scaffold)
            .children(self.ghost(cx))
            .children(self.follow_tab(cx))
            .children(toast)
            .on_drop(cx.listener(|_, paths: &ExternalPaths, _, cx| {
                wallpaper::take(paths.paths().to_vec(), cx)
            }))
    }
}

/// An end of the row of tabs.
#[derive(Clone, Copy)]
enum End {
    First,
    Last,
}

impl Scute {
    /// Whether the body's last drawing holds until it is told otherwise: every pane on show keeps still.
    fn keeps_still(&self, cx: &App) -> bool {
        let shown = self
            .tabs
            .get(self.active)
            .filter(|_| self.settings.is_none());
        shown.is_none_or(|t| t.root.panes().iter().all(|p| p.read(cx).keeps_still()))
    }

    /// The bar's part: its buttons, and along the top the tabs.
    pub(super) fn draw_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let mut tabs = match self.side {
            Side::Top => self.tabs_view(window, cx),
            Side::Left | Side::Right => Vec::new(),
        };
        let from = crate::chrome::bar_start(&self.look.ui.window.lights, &self.look.ui.bar, window);
        let bar = self.bar(&mut tabs, cx);
        div()
            .relative()
            .size_full()
            .child(bar.absolute().inset_0().left(from).w_auto())
            .into_any_element()
    }

    /// The body's part: down the side the tabs, the sheets, and what hangs over the window.
    pub(super) fn draw_body(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let tabs = match self.side {
            Side::Top => Vec::new(),
            Side::Left | Side::Right => self.tabs_view(window, cx),
        };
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
        let settings = self.settings.as_ref().map(|(s, _)| s.clone());
        let pages = div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .child(measure(&self.seen, SEEN_SHEET))
            // Down the side the tabs slide up and down, never over the bar.
            .when(self.side != Side::Top, |d| d.overflow_hidden())
            .map(|d| match settings {
                Some(s) => {
                    self.stage.borrow_mut().hide();
                    let ground = s.read(cx).ground();
                    let shows = match ground {
                        Under::Terminal => Shows::Blur,
                        Under::Solid => Shows::Nothing,
                        Under::Field => Shows::Field,
                    };
                    d.child(s.clone())
                        .child(self.covers(s.entity_id(), shows))
                        .children((ground == Under::Terminal).then(|| self.glass(In::Body)))
                }
                None => d.children(self.pages(cx)),
            });
        self.body(cx)
            .children(palette)
            .children(rail)
            .children(edge)
            .child(pages)
            .into_any_element()
    }
}

impl Scute {
    /// The tab on show's panes on their sheets, with those just closed going away under them; while tabs slide, the
    /// ones still in sight beside it.
    fn pages(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let held = self.drag.is_some();
        (self.stage.borrow_mut()).see(&self.look, &self.tabs, self.active, held, cx);
        let (leaving, sliding) = {
            let stage = self.stage.borrow();
            (stage.leaving(), stage.sliding())
        };
        let mut pages: Vec<AnyElement> = Vec::new();
        for pane in leaving {
            let sheet = self.sheets(
                &Split::Pane(pane.clone()),
                Vec::new(),
                pane.entity_id(),
                Stands::Closed,
                cx,
            );
            // It takes no presses on its way out.
            let gone = div().id(("closed", pane.entity_id())).absolute().inset_0();
            pages.push(
                gone.child(sheet)
                    .child(div().absolute().inset_0().occlude())
                    .into_any_element(),
            );
        }
        // The one on show last: it is over the one it takes over from.
        let others = (0..self.tabs.len()).filter(|i| *i != self.active);
        for i in others.chain([self.active]) {
            let Some(t) = self.tabs.get(i) else { continue };
            let on = i == self.active;
            let away = self.stage.borrow().away(i, self.active);
            if !on && !(sliding && away.abs() < 1.) {
                continue;
            }
            // Its sheets, or only its focused pane while zoomed.
            let zoomed = Split::Pane(t.focused.clone());
            let (tid, focused) = (t.id, t.focused.entity_id());
            let shown = if t.zoomed { &zoomed } else { &t.root };
            let stands = if on { Stands::On } else { Stands::Off };
            let sheets = self.sheets(shown, Vec::new(), focused, stands, cx);
            let page = div()
                .id(("page", tid))
                .relative()
                .size_full()
                .flex()
                .child(sheets)
                .when(!on, |d| d.child(div().absolute().inset_0().occlude()));
            let what = Moving::Page {
                away,
                down: self.side != Side::Top,
                sliding,
            };
            pages.push(
                div()
                    .absolute()
                    .inset_0()
                    .child(Move::new(&self.stage, what, Rc::default(), page))
                    .into_any_element(),
            );
        }
        pages
    }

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
        let label = self.tab_name(t, cx);
        let field = match &self.over {
            Over::Rename { tab, field, .. } => (*tab == tid).then_some(field),
            Over::None
            | Over::Palette { .. }
            | Over::Activity { .. }
            | Over::Sessions { .. }
            | Over::Commands
            | Over::Tab(_)
            | Over::Confirm(..)
            | Over::Prompt { .. } => None,
        };
        let naming = field.is_some();
        let named = if let Some(field) = field {
            // A press in the name is the field's: it neither goes to the tab nor drags it.
            div()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_down_out(cx.listener(|s, _, window, cx| s.take_name(window, cx)))
                .child(field.clone())
        } else {
            div().truncate().child(label.clone())
        };
        let moving = self.moving(i, t.id);
        let landed = match &self.drag {
            Some(Drag::Landing { tab, by }) if *tab == tid => Some(by[self.along()]),
            Some(
                Drag::Landing { .. }
                | Drag::Tab(_)
                | Drag::Window
                | Drag::Rail
                | Drag::Gap(..)
                | Drag::Aside(_),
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
                    .shadow(self.look.shadows().sm)
                    .hover(|d| d.bg(self.look.wash(tb.hover)))
                    .active(|d| d.bg(self.look.wash(tb.press)))
            })
            .role(Role::Tab)
            .aria_label(SharedString::from(label.clone()))
            .aria_selected(on)
            .map(|d| Self::tab_moves(d, tid, cx))
            .child(spot(&self.spots, Spot::Tab(tid)))
            .when(on, |d| d.child(self.pill()))
            .children(self.joining(tid))
            .child(tile)
            .child(
                named
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .text_color(hsla(r.ink).opacity(if on { 1. } else { tb.quiet }))
                    .font_weight(if on {
                        FontWeight::MEDIUM
                    } else {
                        FontWeight::NORMAL
                    }),
            )
            .children(hung)
            // While its name is typed the tab is a text field alone: nothing to close by a slip.
            .children((!naming).then(|| self.tab_close(i, tid, cx)))
            // Let go, it is drawn as lifted as the copy that carried it, then settles as a hover does.
            .when(landed.is_some(), |d| d.scale(tb.lift))
            .transition(
                Props::COLORS | Props::SCALE,
                if landed.is_some() { now() } else { hover },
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
            .when(!top, |d| {
                d.flex_none().h(g(tb.side_height)).translate_y(offset)
            })
            .opacity(if gone { 0. } else { 1. })
            .child(tab)
            .transition(Props::TRANSLATE | Props::OPACITY, self.tab_motion(tid, cx))
            .into_any_element()
    }

    /// A tab's coloured tile: its program's icon, or its mark, pinging when it wants attention. The ping draws the
    /// window again on every frame, for as long as an agent works: it rests while the app isn't in front.
    fn tab_tile(&self, i: usize, t: &Tab, cx: &App) -> impl IntoElement + use<> {
        let p = t.focused.read(cx);
        let command = p.program();
        let own = self.app_icons.get(&command).cloned().flatten();
        tile(
            &self.look,
            &command,
            self.look.ui.programs.state(state_of(p)),
            own,
            cx.active_window().map(|_| ("ping", i).into()),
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
            Some(
                Drag::Landing { .. } | Drag::Window | Drag::Rail | Drag::Gap(..) | Drag::Aside(_),
            )
            | None => Shown::Still,
        }
    }

    /// How a tab's place moves: the dragged one with the pointer, at once; on landing, everything at once for one
    /// frame (the row is new, each tab drawn where it was); else gliding, as the others make room and it eases in.
    fn tab_motion(&self, tid: u64, cx: &App) -> Transition {
        match &self.drag {
            Some(Drag::Tab(d)) if d.tab == tid => now(),
            Some(Drag::Landing { .. }) => now(),
            Some(Drag::Tab(_) | Drag::Window | Drag::Rail | Drag::Gap(..) | Drag::Aside(_))
            | None => cx.theme().motion.fast_spatial.clone(),
        }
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
        let sits = shown(d.from, d.from, &d.aim, moved, &d.rests, along);
        let [left, top, w, h] = match (sits, &d.aim) {
            // Over the half of the tab it would join, as its splits will stand.
            (Shown::Gone, Aim::Onto(on)) => {
                let [x, y, w, h] = *d.rests.get(*on)?;
                [x + w / 2., y, w / 2., h]
            }
            (Shown::Lifted(by), _) => {
                let mut o = [x, y, w, h];
                o[along] += by;
                o
            }
            (Shown::Gone, _) => [d.at[0] - d.press[0] + x, d.at[1] - d.press[1] + y, w, h],
            (Shown::Still | Shown::Slid(_), _) => return None,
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
                .backdrop(self.look.milk(tb.pill))
                .shadow(self.look.shadows().md)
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

    /// The shade over tab `tid` while the dragged one would join it, as over a pane it would land beside.
    fn joining(&self, tid: u64) -> Option<impl IntoElement + use<>> {
        let onto = match &self.drag {
            Some(Drag::Tab(d)) => d.onto(),
            Some(
                Drag::Landing { .. } | Drag::Window | Drag::Rail | Drag::Gap(..) | Drag::Aside(_),
            )
            | None => None,
        };
        let tb = &self.look.ui.tabs;
        (onto == Some(tid)).then(|| {
            div()
                .absolute()
                .inset_0()
                .rounded(self.look.g(tb.radius))
                .corner_shape(CornerShape::Continuous)
                .bg(hsla(self.look.roles.accent).opacity(tb.drop_tint))
        })
    }

    /// The milky pill the active tab wears; it slides from tab to tab.
    fn pill(&self) -> impl IntoElement + use<> {
        let tb = &self.look.ui.tabs;
        div()
            .absolute()
            .inset_0()
            .rounded(self.look.g(tb.radius))
            .corner_shape(CornerShape::Continuous)
            .backdrop(self.look.milk(tb.pill))
            .shadow(self.look.shadows().sm)
            // It glides over everything, so not where the tabs scroll: it would run out of their row.
            .map(|d| match self.tabs_scroll() {
                true => d.into_any_element(),
                false => (d.layout_id("tab-pill"))
                    .with_transition(ease(self.look.moves.pill, self.look.moves.ease))
                    .into_any_element(),
            })
    }

    /// Brings the active tab in sight when another one is, when tabs come, go or move, and when their room changes: the
    /// window's, or by the arrows' coming. Where the wheel took the row it stays otherwise.
    fn in_sight(&self) -> impl IntoElement + use<> {
        let (strip, seen, active) = (self.strip.clone(), self.strip_room.clone(), self.active);
        let (tab, tabs) = (self.tabs.get(active).map(|t| t.id), self.tabs.len());
        canvas(
            move |b, window, _| {
                let now = Some((b.size, tab, active, tabs));
                if seen.replace(now) != now {
                    strip.scroll_to_item(active);
                    window.refresh()
                }
            },
            |_, _, _, _| (),
        )
        .absolute()
        .inset_0()
    }

    /// Whether more tabs are there than fit.
    fn tabs_scroll(&self) -> bool {
        let most = self.strip.max_offset();
        match self.side {
            Side::Top => most.x >= px(1.),
            Side::Left | Side::Right => most.y >= px(1.),
        }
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

    /// The tab the question on show hangs under.
    fn asked_tab(&self) -> Option<u64> {
        match &self.over {
            Over::Confirm(shut, _) => self.asked_under(shut),
            Over::None
            | Over::Palette { .. }
            | Over::Rename { .. }
            | Over::Activity { .. }
            | Over::Sessions { .. }
            | Over::Commands
            | Over::Tab(_)
            | Over::Prompt { .. } => None,
        }
    }

    /// The tab's own menus hang under it: its right-click menu, and the question before closing.
    fn tab_menu(&self, tid: u64, cx: &mut Context<Self>) -> Option<Div> {
        match self.menu() {
            Some(m @ Menu::Tab(id)) if id == tid => Some(m),
            Some(m @ Menu::Confirm) if self.asked_tab() == Some(tid) => Some(m),
            Some(
                Menu::Tab(_)
                | Menu::Confirm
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
        // A second quick click on it lands on the next tab, slid under the pointer: it is still about the first.
        let close_tab = cx.listener(move |s, ev: &ClickEvent, window, cx| {
            cx.stop_propagation();
            if ev.click_count() < 2 {
                s.shut(Shut::Tab(tid), true, window, cx)
            }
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
            .track_scroll(&self.strip)
            .h(g(tb.strip))
            .flex()
            .items_center()
            .gap(g(tb.strip_gap))
            .role(Role::TabList)
            .aria_label("Tabs");
        div()
            .size_full()
            .flex()
            .items_center()
            .text_size(self.look.text())
            .gap(g(bar_ui.gap))
            // The same room at the bar's end as at its start (`chrome::bar_end`).
            .pr(crate::chrome::bar_end(&ui.bar))
            .child(self.uncover(In::Bar))
            .children(buttons)
            .map(|d| {
                if top {
                    // The strip's glass is said around it: inside, the tabs scroll and slide.
                    d.child(
                        div()
                            .relative()
                            .flex()
                            .flex_initial()
                            .min_w_0()
                            .items_center()
                            .gap(g(tb.strip_gap))
                            .child(self.glass(In::Bar))
                            .children(self.more_tabs(End::First, cx))
                            .child(strip.children(tabs.drain(..)).child(self.in_sight()))
                            .children(self.more_tabs(End::Last, cx)),
                    )
                } else {
                    d
                }
            })
            // The rest keep one place, at the right end, however many tabs there are. The room before them is the
            // window's title bar: Parallax leaves a double click on anything put in the bar to what was put there.
            .child(
                div()
                    .id("bar-room")
                    .flex_1()
                    .h_full()
                    // Windows takes hold of the window here itself; the others read the press.
                    .window_control_area(parallax::gpui::WindowControlArea::Drag)
                    .on_click(|ev: &parallax::gpui::ClickEvent, window, _| {
                        match (ev.click_count(), std::env::consts::OS) {
                            (2, "macos") => window.titlebar_double_click(),
                            (2, "linux") => window.zoom_window(),
                            _ => {}
                        }
                    }),
            )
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
        // The settings and the welcome fill the window under the bar: the command menu's button is their cross.
        let leaves = (self.settings.as_ref())
            .filter(|_| matches!(press, Press::Open(Menu::Commands)))
            .map(|(settings, _)| settings.read(cx).leave().to_owned());
        let open = shown.is_some() || leaves.is_some();
        let cross = shown.is_some() || (leaves.is_some() && crate::chrome::BAR_CROSS);
        let label = leaves.unwrap_or_else(|| label.to_owned());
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
            .shadow(self.look.shadows().sm)
            .child(self.glass(In::Bar))
            .cursor_pointer()
            .when(open, |d| d.bg(self.look.wash(bar_ui.lit)))
            .hover(|d| d.bg(self.look.wash(bar_ui.hover)))
            .active(|d| d.bg(self.look.wash(bar_ui.press)))
            .role(Role::Button)
            .aria_label(SharedString::from(label))
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .on_click(cx.listener(move |s, _, window, cx| {
                cx.stop_propagation();
                match press {
                    Press::Act(name) => s.act(name, window, cx),
                    // The same press in the same place shuts what it opened.
                    Press::Open(m) if s.menu() == Some(m) => s.open(Over::None, window, cx),
                    Press::Open(Menu::Commands) if s.settings.is_some() => {
                        s.open(Over::None, window, cx)
                    }
                    Press::Open(Menu::Sessions) => s.ask(Ask::Filter, "", window, cx),
                    Press::Open(Menu::Activity) => {
                        let query = String::new();
                        s.open(Over::Activity { query }, window, cx)
                    }
                    Press::Open(Menu::Commands) => s.open(Over::Commands, window, cx),
                    // Hung from a tab or raised by Rex, never from a button of the bar.
                    Press::Open(Menu::Tab(_) | Menu::Confirm | Menu::Prompt) => {}
                }
            }))
            // While its menu is open it says what a second press does.
            .child(
                icon(SharedString::from(
                    if cross { "x" } else { glyph }.to_owned(),
                ))
                .morphs(("bar-glyph", i))
                .color(hsla(r.ink)),
            )
            .children(menu.map(|m| div().absolute().top(g(bar_ui.drop)).left_0().child(m)))
            .transition(Props::COLORS, cx.theme().motion.hover.clone())
            .into_any_element()
    }

    /// The arrow at one end of the tabs, there while they are more than fit: lit where tabs wait beyond it, and a press
    /// goes on by what is in view. Both keep their place, so nothing shifts as the tabs scroll.
    fn more_tabs(&self, end: End, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.tabs_scroll() {
            return None;
        }
        let (at, most) = (self.strip.offset(), self.strip.max_offset());
        let top = self.side == Side::Top;
        let (at, most) = match top {
            true => (-at.x, most.x),
            false => (-at.y, most.y),
        };
        let (look, bar) = (&self.look, &self.look.ui.bar);
        let (id, glyph, label, waits) = match (end, top) {
            (End::First, true) => ("tabs-first", "chevron-left", "Earlier tabs", at >= px(1.)),
            (End::First, false) => ("tabs-first", "chevron-up", "Earlier tabs", at >= px(1.)),
            (End::Last, true) => (
                "tabs-last",
                "chevron-right",
                "More tabs",
                most - at >= px(1.),
            ),
            (End::Last, false) => (
                "tabs-last",
                "chevron-down",
                "More tabs",
                most - at >= px(1.),
            ),
        };
        let tb = &look.ui.tabs;
        let ink = if waits {
            look.roles.ink
        } else {
            look.roles.ink3
        };
        Some(
            div()
                .id(id)
                .flex_none()
                .map(|d| match top {
                    true => d.w(look.g(tb.more)).h(look.g(tb.height)),
                    false => d.h(look.g(tb.more)).w_full(),
                })
                .flex()
                .items_center()
                .justify_center()
                .rounded(look.g(tb.radius))
                .corner_shape(CornerShape::Continuous)
                .when(waits, |d| {
                    d.cursor_pointer()
                        .backdrop(look.milk(bar.milk))
                        .shadow(look.shadows().sm)
                        .hover(|d| d.bg(look.wash(bar.hover)))
                        .active(|d| d.bg(look.wash(bar.press)))
                })
                .role(Role::Button)
                .aria_label(label)
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                .on_click(cx.listener(move |s, _, _, cx| {
                    cx.stop_propagation();
                    s.page_tabs(end);
                    cx.notify()
                }))
                .child(icon(glyph).color(hsla(ink)))
                .into_any_element(),
        )
    }

    /// Scrolls the tabs on, or back, by as many as are in view.
    fn page_tabs(&self, end: End) {
        let (mut at, most) = (self.strip.offset(), self.strip.max_offset());
        let seen = self.strip.bounds().size;
        let (at_, most, seen) = match self.side {
            Side::Top => (&mut at.x, most.x, seen.width),
            Side::Left | Side::Right => (&mut at.y, most.y, seen.height),
        };
        *at_ = match end {
            End::First => *at_ + seen,
            End::Last => *at_ - seen,
        }
        .clamp(-most, px(0.));
        self.strip.set_offset(at);
    }

    /// Down the side: the tabs on the field, the rail sliding open and shut; what it holds keeps its width, so
    /// nothing reflows while it moves. Along the top there is none.
    fn rail(
        &self,
        tabs: Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let rail_w = self.rail_w;
        (self.side != Side::Top).then(|| {
            div()
                .id("rail")
                .relative()
                .flex_none()
                .h_full()
                .overflow_hidden()
                .w(if self.tabs_open { rail_w } else { px(0.) })
                .opacity(if self.tabs_open { 1. } else { 0. })
                .role(Role::TabList)
                .aria_label("Tabs")
                .child(self.glass(In::Body))
                .child(
                    div()
                        .w(rail_w)
                        .h_full()
                        .flex()
                        .flex_col()
                        .gap(self.look.g(self.look.ui.tabs.rail_gap))
                        .children(self.more_tabs(End::First, cx))
                        .child(
                            div()
                                .id("rail-tabs")
                                .flex_initial()
                                .min_h_0()
                                .overflow_y_scroll()
                                .track_scroll(&self.strip)
                                .flex()
                                .flex_col()
                                .gap(self.look.g(self.look.ui.tabs.rail_gap))
                                .children(tabs)
                                .child(self.in_sight()),
                        )
                        .children(self.more_tabs(End::Last, cx)),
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
            Over::Confirm(shut, at) if self.asked_under(shut).is_none() => {
                Some(div().absolute().top_0().left_0().child(self.menu_panel(
                    self.menu_rows(Menu::Confirm, cx),
                    Place::At(*at),
                    cx,
                )))
            }
            Over::None
            | Over::Rename { .. }
            | Over::Activity { .. }
            | Over::Sessions { .. }
            | Over::Commands
            | Over::Tab(_)
            | Over::Confirm(..)
            | Over::Prompt { .. } => None,
        }
    }

    /// The body under the bar: the keys, the system's menu bar, the drags of the window, the rail's edge and a split's
    /// gap, and the typing while something is open over the window.
    fn body(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let ui = &self.look.ui;
        div()
            .id("scute")
            .relative()
            .text_size(self.look.text())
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
            // Bare frame, where the field plays, moves the window: whatever takes presses has taken this one by now. The
            // bar is the Scaffold's title bar, which moves it too.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|s, _, window, _| {
                    if s.drag.is_none()
                        && matches!(s.over, Over::None)
                        && !window.default_prevented()
                    {
                        s.drag = Some(Drag::Window)
                    }
                }),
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
            .child(self.uncover(In::Body))
            .child(measure(&self.seen, SEEN_BODY))
    }

    /// The pointer moved over the body: a split's gap or the rail's edge being dragged follows it, and so does the
    /// window, by the frame.
    fn dragged(&mut self, ev: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        // A release outside the window never arrives: a move with no button down ends the drag, as a release does.
        match (
            self.drag.clone(),
            ev.pressed_button == Some(MouseButton::Left),
        ) {
            (Some(Drag::Window), false) => {
                self.drag = None;
                return;
            }
            (Some(Drag::Window), true) => {
                self.drag = None;
                return window.start_window_move();
            }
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
            Some(Drag::Window) => self.drag = None,
            // A tab is let go where `follow_tab` hears it, over the bar or out of the window too.
            Some(Drag::Tab(_) | Drag::Landing { .. }) | None => {}
        }
        cx.notify()
    }

    /// The window's frame around the bar and the body, on the `field` where the Scaffold paints it, with `over`
    /// between.
    fn scaffold(
        &self,
        bar: impl IntoElement,
        over: Option<Entity<Frame>>,
        body: AnyElement,
        field: Option<CustomMaterial>,
        window: &Window,
    ) -> Scaffold {
        let ui = &self.look.ui;
        // The Scaffold's own ground would cover the field (a backdrop draws under its element's background).
        Scaffold::new("scute-frame")
            .window_chrome(crate::chrome::CHROME)
            .fixed()
            .bg(parallax::gpui::transparent_black())
            .when_some(field, |s, field| s.backdrop(field))
            .map(|s| match crate::chrome::CHROME.draws_bar(window) {
                // Our bar is the window's title bar.
                // The strips go in before it: its glass reads them.
                true => s
                    .when_some(over, |s, over| s.title_bar_child(over))
                    .title_bar_child(bar)
                    .child(body),
                // Parallax draws no title bar (Windows): our bar is the first row, the window buttons at its end.
                false => s.children(over).child(
                    div()
                        .size_full()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .flex_none()
                                .h(px(ui.bar.height))
                                .pl(px(ui.bar.inset))
                                .flex()
                                .items_center()
                                .child(div().flex_1().min_w_0().h_full().child(bar))
                                .children(crate::chrome::controls(&self.look, window)),
                        )
                        .child(div().flex_1().min_h_0().child(body)),
                ),
            })
    }
}
