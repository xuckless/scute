//! A tab dragged by the pointer. Along its row the others slide aside to make room for it; over a pane of the tab on
//! show it lands beside that pane, as a split; held over the middle of another tab it joins that one, side by side; far from the tabs (or out of the window) it leaves for a window of its
//! own. Nothing changes until it is let go: the row only looks moved, and the tab eases into its place on landing.

use super::{Axis, Drag, End, Scute, Spot};
use parallax::gpui::{
    Context, DispatchPhase, EntityId, IntoElement, MouseButton, MouseMoveEvent, MouseUpEvent,
    Pixels, Point, Styled, Window, canvas,
};
use std::time::{Duration, Instant};

/// Where a dragged tab goes if it is let go now.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Aim<P> {
    /// Pressed, not moved past `tabs.dragFrom` yet: a click, not a drag.
    Held,
    /// Into the row, at this place.
    Row(usize),
    /// Into the row too, but over the middle of the tab at place `on` since then: resting there, it joins it.
    Over {
        place: usize,
        on: usize,
        since: Instant,
    },
    /// Into the tab at this place of the row, side by side with what it shows.
    Onto(usize),
    /// Beside this pane of the tab on show, on this edge of it.
    Beside(P, Edge),
    /// Far from the tabs: a window of its own.
    Away,
}

/// The edge of a pane a tab lands on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Edge {
    Left,
    Right,
    Top,
    Bottom,
}

impl Edge {
    /// How the pane and the tab's splits share the place: side by side or stacked, and the tab's side.
    pub(super) fn split(self) -> (Axis, End) {
        match self {
            Edge::Left => (Axis::Across, End::Before),
            Edge::Right => (Axis::Across, End::After),
            Edge::Top => (Axis::Down, End::Before),
            Edge::Bottom => (Axis::Down, End::After),
        }
    }

    /// The landing half of a pane `[x, y, w, h]`, `inset` in from its edges, as insets from its sides: top, right,
    /// bottom, left.
    pub(super) fn half(self, w: f32, h: f32, inset: f32) -> [f32; 4] {
        let [top, right, bottom, left] = match self {
            Edge::Left => [0., w / 2., 0., 0.],
            Edge::Right => [0., 0., 0., w / 2.],
            Edge::Top => [0., 0., h / 2., 0.],
            Edge::Bottom => [h / 2., 0., 0., 0.],
        };
        [top, right, bottom, left].map(|d| d + inset)
    }
}

/// A tab being dragged: which (by `Tab::id`), its place when pressed, where the press and the pointer are (window px),
/// the row when pressed (every tab's id and its place, x, y, w, h, in order), and where it would land. `from` and
/// `rests` hold only while the row is that one (`Scute::drop_stale_drag`).
#[derive(Clone, Debug, PartialEq)]
pub(super) struct TabDrag {
    pub tab: u64,
    pub from: usize,
    pub press: [f32; 2],
    pub at: [f32; 2],
    pub row: Vec<u64>,
    pub rests: Vec<[f32; 4]>,
    pub aim: Aim<EntityId>,
}

impl TabDrag {
    /// The edge of `pane` it would land on, if it would land beside it.
    pub(super) fn beside(&self, pane: EntityId) -> Option<Edge> {
        match self.aim {
            Aim::Beside(p, edge) if p == pane => Some(edge),
            Aim::Beside(..)
            | Aim::Held
            | Aim::Row(_)
            | Aim::Over { .. }
            | Aim::Onto(_)
            | Aim::Away => None,
        }
    }

    /// The tab it would join, by its `Tab::id`.
    pub(super) fn onto(&self) -> Option<u64> {
        match self.aim {
            Aim::Onto(on) => self.row.get(on).copied(),
            Aim::Held | Aim::Row(_) | Aim::Over { .. } | Aim::Beside(..) | Aim::Away => None,
        }
    }
}

/// What a drag can reach: the row's direction (0 along x, 1 along y), the panes it may land beside, how far it moves
/// before it is a drag, how far from the row is away (in px; none when it may not leave: out of the window is away
/// too) and the window's size.
pub(super) struct Reach<'a, P> {
    pub along: usize,
    pub panes: &'a [(P, [f32; 4])],
    pub start: f32,
    pub far: Option<f32>,
    pub window: [f32; 2],
    /// How much of a tab, around its middle, takes another, and how long the pointer rests there first; none when tabs
    /// don't join.
    pub onto: Option<(f32, Duration)>,
    pub now: Instant,
}

/// Where the tab pressed at `press`, its place in the row `from`, would land with the pointer at `at`. Once it has
/// moved past `start` it is never held again.
pub(super) fn aim<P: Clone>(
    was: &Aim<P>,
    d: (usize, [f32; 2], [f32; 2]),
    rests: &[[f32; 4]],
    r: &Reach<P>,
) -> Aim<P> {
    let (from, press, at) = d;
    let moved = (at[0] - press[0]).hypot(at[1] - press[1]);
    if matches!(was, Aim::Held) && moved < r.start {
        return Aim::Held;
    }
    let inside =
        |[x, y, w, h]: [f32; 4]| at[0] >= x && at[0] < x + w && at[1] >= y && at[1] < y + h;
    if let Some((p, [x, y, w, h])) = r.panes.iter().find(|(_, b)| inside(*b)) {
        let (u, v) = ((at[0] - x) / w - 0.5, (at[1] - y) / h - 0.5);
        let edge = match (u.abs() >= v.abs(), u < 0., v < 0.) {
            (true, true, _) => Edge::Left,
            (true, false, _) => Edge::Right,
            (false, _, true) => Edge::Top,
            (false, _, false) => Edge::Bottom,
        };
        return Aim::Beside(p.clone(), edge);
    }
    // Out of the window, or outside the row's box by more than `far` on either axis.
    let (lo, hi) = rests
        .iter()
        .fold(([f32::MAX; 2], [f32::MIN; 2]), |(lo, hi), [x, y, w, h]| {
            (
                [lo[0].min(*x), lo[1].min(*y)],
                [hi[0].max(x + w), hi[1].max(y + h)],
            )
        });
    let off = (0..2)
        .map(|k| (lo[k] - at[k]).max(at[k] - hi[k]).max(0.))
        .fold(0., f32::max);
    let out = (0..2).any(|k| at[k] < 0. || at[k] >= r.window[k]);
    match r.far {
        Some(far) if out || off > far => return Aim::Away,
        Some(_) | None => {}
    }
    // Its place: how many of the others have their middles before its own.
    let a = r.along;
    let mid = |b: &[f32; 4]| b[a] + b[a + 2] / 2.;
    let own = rests.get(from).map_or(0., |b| mid(b) + at[a] - press[a]);
    let before = (rests.iter().enumerate())
        .filter(|(j, b)| *j != from && mid(b) < own)
        .count();
    // Over a tab as it is drawn now: past its middle it has slid away to make room, and the row takes the dragged one.
    let on = r.onto.and_then(|(share, rest)| {
        let on = (rests.iter().enumerate()).position(|(j, b)| {
            let mut b = *b;
            match shown(j, from, &Aim::<P>::Row(before), 0., rests, a) {
                Shown::Slid(by) => b[a] += by,
                Shown::Still | Shown::Lifted(_) | Shown::Gone => {}
            }
            j != from && inside(b) && (at[a] - mid(&b)).abs() <= b[a + 2] * share / 2.
        })?;
        Some((on, rest))
    });
    match (on, was) {
        (None, _) => Aim::Row(before),
        (Some((on, _)), Aim::Onto(was)) if on == *was => Aim::Onto(on),
        (Some((on, rest)), Aim::Over { on: was, since, .. }) if on == *was => {
            match r.now.duration_since(*since) >= rest {
                true => Aim::Onto(on),
                false => Aim::Over {
                    place: before,
                    on,
                    since: *since,
                },
            }
        }
        (
            Some((on, _)),
            Aim::Held | Aim::Row(_) | Aim::Over { .. } | Aim::Onto(_) | Aim::Beside(..) | Aim::Away,
        ) => Aim::Over {
            place: before,
            on,
            since: r.now,
        },
    }
}

/// What a tab in the row does while one is dragged: where it is drawn from its place (along the row), and whether it
/// is the one dragged (lifted under the pointer) or gone from the row (its copy follows the pointer).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Shown {
    Still,
    Slid(f32),
    Lifted(f32),
    Gone,
}

/// How tab `i` is shown during `d`: the others slide one place (its size and the gap) out of the way of where it would
/// land; it follows the pointer along the row, kept inside it.
pub(super) fn shown<P>(
    i: usize,
    from: usize,
    aim: &Aim<P>,
    moved: f32,
    rests: &[[f32; 4]],
    along: usize,
) -> Shown {
    let place = |j: usize| rests.get(j).map_or((0., 0.), |b| (b[along], b[along + 2]));
    let (start, size) = place(from);
    // A place is its size and the gap to the next.
    let gap = match rests.len() {
        0 | 1 => 0.,
        _ => place(1).0 - place(0).0 - place(0).1,
    };
    let step = size + gap;
    let (first, last) = (place(0), place(rests.len().saturating_sub(1)));
    match (i == from, aim) {
        (true, Aim::Held) => Shown::Still,
        (true, Aim::Row(_) | Aim::Over { .. }) => Shown::Lifted(moved.clamp(
            first.0 - start,
            (last.0 + last.1 - start - size).max(first.0 - start),
        )),
        (true, Aim::Onto(_) | Aim::Beside(..) | Aim::Away) => Shown::Gone,
        // The one it would join stands where it is pointed at.
        (false, Aim::Held | Aim::Onto(_)) => Shown::Still,
        (false, Aim::Row(to) | Aim::Over { place: to, .. }) if from < i && i <= *to => {
            Shown::Slid(-step)
        }
        (false, Aim::Row(to) | Aim::Over { place: to, .. }) if *to <= i && i < from => {
            Shown::Slid(step)
        }
        (false, Aim::Row(_) | Aim::Over { .. }) => Shown::Still,
        // It left the row: the ones after it close the gap.
        (false, Aim::Beside(..) | Aim::Away) if i > from => Shown::Slid(-step),
        (false, Aim::Beside(..) | Aim::Away) => Shown::Still,
    }
}

/// Where a tab let go into the row at `to`, drawn `moved` from its place, starts from its new place: it eases in.
pub(super) fn landing(from: usize, to: usize, moved: f32, rests: &[[f32; 4]], along: usize) -> f32 {
    let place = |j: usize| rests.get(j).map_or((0., 0.), |b| (b[along], b[along + 2]));
    let ((start, size), (there, there_size)) = (place(from), place(to));
    let new = if to > from {
        there + there_size - size
    } else {
        there
    };
    start + moved - new
}

impl Scute {
    /// Tab `tid` pressed at `at`: a drag starts once it moves (`tabs.dragFrom`), from the places the tabs have now.
    pub(super) fn press_tab(&mut self, tid: u64, at: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(from) = self.tabs.iter().position(|t| t.id == tid) else {
            return;
        };
        let spots = self.spots.borrow();
        let rests: Option<Vec<[f32; 4]>> = (self.tabs.iter())
            .map(|t| spots.get(&Spot::Tab(t.id)).copied())
            .collect();
        drop(spots);
        let Some(rests) = rests else {
            return;
        };
        let at = [at.x.into(), at.y.into()];
        self.drag = Some(Drag::Tab(TabDrag {
            tab: tid,
            from,
            press: at,
            at,
            row: self.tabs.iter().map(|t| t.id).collect(),
            rests,
            aim: Aim::Held,
        }));
        cx.notify();
    }

    /// Ends a tab drag whose row has changed under it (a tab closed, came or moved): its places name other tabs now.
    pub(super) fn drop_stale_drag(&mut self) {
        if let Some(Drag::Tab(d)) = &self.drag
            && !self.tabs.iter().map(|t| t.id).eq(d.row.iter().copied())
        {
            self.drag = None;
        }
    }

    /// The row's direction: along x on top, along y down the side.
    pub(super) fn along(&self) -> usize {
        usize::from(self.side != scute_config::Side::Top)
    }

    /// The pointer moved during a tab drag, anywhere: where the tab would land now. A move with no button down is a
    /// release that never arrived (let go out of the window).
    fn tab_moved(&mut self, ev: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        if ev.pressed_button != Some(MouseButton::Left) {
            return self.tab_let_go(window, cx);
        }
        self.aim_tab([ev.position.x.into(), ev.position.y.into()], window, cx)
    }

    /// Where the dragged tab would land with the pointer at `at`, now; asked again once it has rested over a tab.
    fn aim_tab(&mut self, at: [f32; 2], window: &mut Window, cx: &mut Context<Self>) {
        self.drop_stale_drag();
        let Some(Drag::Tab(d)) = &self.drag else {
            return;
        };
        let tb = &self.look.ui.tabs;
        // Only another tab's panes, on show and not zoomed, take it.
        let shown = self
            .tabs
            .get(self.active)
            .filter(|t| t.id != d.tab && tb.drop_split && !t.zoomed);
        let spots = self.spots.borrow();
        let panes: Vec<(EntityId, [f32; 4])> = shown
            .map(|t| t.root.panes())
            .unwrap_or_default()
            .iter()
            .filter_map(|p| Some((p.entity_id(), *spots.get(&Spot::Pane(p.entity_id()))?)))
            .collect();
        drop(spots);
        let reach = Reach {
            along: self.along(),
            panes: &panes,
            start: f32::from(self.look.g(tb.drag_from)),
            far: (tb.tear_off && self.tabs.len() > 1)
                .then(|| f32::from(self.look.g(tb.tear_off_at))),
            window: {
                let size = window.viewport_size();
                [size.width.into(), size.height.into()]
            },
            onto: (tb.drop_split).then_some((tb.join_middle, Duration::from_millis(tb.join_ms))),
            now: Instant::now(),
        };
        let next = aim(&d.aim, (d.from, d.press, at), &d.rests, &reach);
        // A pointer at rest says nothing: the time does. One that has moved on meanwhile has another `since`.
        if let Aim::Over { since, .. } = next
            && since == reach.now
        {
            let rest = Duration::from_millis(tb.join_ms);
            cx.spawn_in(window, async move |this, cx| {
                cx.background_executor().timer(rest).await;
                let _ = this.update_in(cx, |s, window, cx| {
                    if let Some(Drag::Tab(d)) = &s.drag
                        && matches!(d.aim, Aim::Over { since: now, .. } if now == since)
                    {
                        s.aim_tab(d.at, window, cx)
                    }
                });
            })
            .detach();
        }
        if let Some(Drag::Tab(d)) = &mut self.drag {
            (d.at, d.aim) = (at, next);
        }
        cx.notify();
    }

    /// The tab let go: into its new place, beside a pane, or into a window of its own. A press that never moved is a
    /// click, which the tab answers itself.
    fn tab_let_go(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.drop_stale_drag();
        let Some(Drag::Tab(d)) = self.drag.take() else {
            return;
        };
        let along = self.along();
        match d.aim {
            Aim::Held => {}
            Aim::Row(to) | Aim::Over { place: to, .. } => {
                let moved = d.at[along] - d.press[along];
                let Shown::Lifted(moved) = shown(
                    d.from,
                    d.from,
                    &Aim::<EntityId>::Row(to),
                    moved,
                    &d.rests,
                    along,
                ) else {
                    return;
                };
                let mut by = [0.; 2];
                by[along] = landing(d.from, to, moved, &d.rests, along);
                self.reorder(d.from, to, window, cx);
                // One frame where it stands where it was let go, then it eases into its place.
                self.drag = Some(Drag::Landing { tab: d.tab, by });
                cx.on_next_frame(window, |s, _, cx| {
                    if matches!(s.drag, Some(Drag::Landing { .. })) {
                        s.drag = None;
                        cx.notify();
                    }
                });
            }
            Aim::Beside(pane, edge) => self.land_beside(d.from, pane, edge, window, cx),
            Aim::Onto(on) => {
                // The tab it joins comes to the front first, so it lands there as it would beside a pane on show.
                self.select(on, window, cx);
                let beside = (self.tabs.get(on)).map(|t| t.focused.entity_id());
                if let Some(pane) = beside {
                    self.land_beside(d.from, pane, Edge::Right, window, cx)
                }
            }
            Aim::Away => self.move_to_window(d.from, window, cx),
        }
        self.save(window, cx);
        cx.notify();
    }

    /// Tab `from`'s splits beside `pane` of the tab on show: one tab less, its panes and sessions running on.
    fn land_beside(
        &mut self,
        from: usize,
        pane: EntityId,
        edge: Edge,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if from == self.active || from >= self.tabs.len() {
            return;
        }
        let told = self.beside(from, pane, edge.split(), cx);
        let (tab, was) = (self.tabs.remove(from), self.active);
        let into = self.active - usize::from(from < self.active);
        self.active = into;
        let (axis, end) = edge.split();
        let focused = tab.focused.clone();
        let Some(t) = self.tabs.get_mut(into) else {
            return;
        };
        t.zoomed = false;
        match t.root.split(pane, axis, end, tab.root) {
            None => {
                self.forget_tabs();
                if let Some((rex, change)) = told {
                    rex.change(&change);
                }
                self.focus_pane(focused, window, cx)
            }
            // The pane went while it was dragged: the tab goes back where it was.
            Some(root) => {
                self.tabs.insert(from, super::Tab { root, ..tab });
                self.active = was;
            }
        }
    }

    /// While a tab is dragged, the pointer is followed wherever it goes, over the bar and out of the window too.
    pub(super) fn follow_tab(&self, cx: &Context<Self>) -> Option<impl IntoElement + use<>> {
        matches!(self.drag, Some(Drag::Tab(_))).then(|| {
            let me = cx.entity().downgrade();
            canvas(
                |_, _, _| (),
                move |_, _, window, _| {
                    let m = me.clone();
                    window.on_mouse_event(move |ev: &MouseMoveEvent, phase, window, cx| {
                        if phase == DispatchPhase::Bubble {
                            let _ = m.update(cx, |s, cx| s.tab_moved(ev, window, cx));
                        }
                    });
                    let m = me.clone();
                    window.on_mouse_event(move |ev: &MouseUpEvent, phase, window, cx| {
                        if phase == DispatchPhase::Bubble && ev.button == MouseButton::Left {
                            let _ = m.update(cx, |s, cx| s.tab_let_go(window, cx));
                        }
                    });
                },
            )
            .absolute()
            .size_0()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Three tabs along the top, 100 px wide with 10 px between; one pane under them.
    const ROW: [[f32; 4]; 3] = [
        [0., 0., 100., 30.],
        [110., 0., 100., 30.],
        [220., 0., 100., 30.],
    ];
    const PANE: [(u8, [f32; 4]); 1] = [(7, [0., 100., 400., 300.])];

    #[test]
    fn a_dragged_tab_aims_by_where_the_pointer_is() {
        let reach = Reach {
            along: 0,
            panes: &PANE,
            start: 4.,
            far: Some(48.),
            window: [700., 500.],
            onto: None,
            now: Instant::now(),
        };
        // (what, was, from, pointer, want); every press at the middle of tab 0 (50, 15) unless said.
        let rows: &[(&str, Aim<u8>, usize, [f32; 2], Aim<u8>)] = &[
            (
                "a press that hasn't moved is held",
                Aim::Held,
                0,
                [52., 15.],
                Aim::Held,
            ),
            (
                "past dragFrom it drags",
                Aim::Held,
                0,
                [56., 15.],
                Aim::Row(0),
            ),
            (
                "once dragged, never held again",
                Aim::Row(0),
                0,
                [51., 15.],
                Aim::Row(0),
            ),
            (
                "past the next tab's middle",
                Aim::Row(0),
                0,
                [170., 15.],
                Aim::Row(1),
            ),
            (
                "past the last tab's middle",
                Aim::Row(1),
                0,
                [290., 15.],
                Aim::Row(2),
            ),
            (
                "off the end of the row, still near",
                Aim::Row(2),
                0,
                [360., 15.],
                Aim::Row(2),
            ),
            (
                "just under the row is near",
                Aim::Row(0),
                0,
                [50., 70.],
                Aim::Row(0),
            ),
            ("far above the row", Aim::Row(0), 0, [50., -60.], Aim::Away),
            (
                "just out of the window, near the row",
                Aim::Row(0),
                0,
                [50., -5.],
                Aim::Away,
            ),
            ("far past its end", Aim::Row(2), 0, [400., 15.], Aim::Away),
            (
                "over the pane's left",
                Aim::Row(0),
                0,
                [40., 250.],
                Aim::Beside(7, Edge::Left),
            ),
            (
                "over the pane's right",
                Aim::Row(0),
                0,
                [380., 250.],
                Aim::Beside(7, Edge::Right),
            ),
            (
                "over the pane's top",
                Aim::Row(0),
                0,
                [200., 120.],
                Aim::Beside(7, Edge::Top),
            ),
            (
                "over the pane's bottom",
                Aim::Row(0),
                0,
                [200., 390.],
                Aim::Beside(7, Edge::Bottom),
            ),
            (
                "far beside the pane",
                Aim::Row(0),
                0,
                [600., 250.],
                Aim::Away,
            ),
        ];
        for (what, was, from, at, want) in rows {
            let got = aim(was, (*from, [50., 15.], *at), &ROW, &reach);
            assert_eq!(&got, want, "{what}");
        }
        let held = Reach { far: None, ..reach };
        for at in [[50., -600.], [50., -5.]] {
            let got = aim(&Aim::Row(0), (0, [50., 15.], at), &ROW, &held);
            assert_eq!(
                got,
                Aim::Row(0),
                "away is off: it stays in the row ({at:?})"
            );
        }
    }

    #[test]
    fn a_tab_resting_over_another_joins_it() {
        let (then, rest) = (Instant::now(), Duration::from_millis(400));
        let over = |place, on, since| Aim::<u8>::Over { place, on, since };
        let (soon, late) = (then + rest / 2, then + rest);
        // (what, was, pointer, now, want): tab 0 dragged from its middle, half of each tab taking it.
        let rows = [
            (
                "it comes over a tab",
                Aim::Row(0),
                [140., 15.],
                then,
                over(0, 1, then),
            ),
            (
                "not there long enough",
                over(0, 1, then),
                [150., 15.],
                soon,
                over(0, 1, then),
            ),
            (
                "long enough",
                over(0, 1, then),
                [150., 15.],
                late,
                Aim::Onto(1),
            ),
            (
                "it stays while it is there",
                Aim::Onto(1),
                [140., 15.],
                late,
                Aim::Onto(1),
            ),
            (
                "past its middle the row takes it",
                over(0, 1, then),
                [165., 15.],
                late,
                Aim::Row(1),
            ),
            (
                "from one it would join too",
                Aim::Onto(1),
                [165., 15.],
                late,
                Aim::Row(1),
            ),
            (
                "on to the next tab: anew",
                Aim::Onto(1),
                [260., 15.],
                late,
                over(1, 2, late),
            ),
            (
                "over a tab's edge it is the row's",
                Aim::Onto(1),
                [115., 15.],
                late,
                Aim::Row(0),
            ),
            (
                "down to a pane",
                Aim::Onto(1),
                [40., 250.],
                late,
                Aim::Beside(7, Edge::Left),
            ),
            (
                "over its own place",
                Aim::Row(0),
                [60., 15.],
                late,
                Aim::Row(0),
            ),
        ];
        for (what, was, at, now, want) in rows {
            let reach = Reach {
                along: 0,
                panes: &PANE,
                start: 4.,
                far: Some(48.),
                window: [700., 500.],
                onto: Some((0.5, rest)),
                now,
            };
            assert_eq!(aim(&was, (0, [50., 15.], at), &ROW, &reach), want, "{what}");
        }
    }

    #[test]
    fn the_row_makes_room_and_the_tab_lands_in_it() {
        // (what, tab, from, aim, moved, want)
        let rows: &[(&str, usize, usize, Aim<u8>, f32, Shown)] = &[
            ("held, nothing moves", 0, 0, Aim::Held, 3., Shown::Still),
            (
                "held, the others neither",
                1,
                0,
                Aim::Held,
                3.,
                Shown::Still,
            ),
            (
                "it follows the pointer",
                0,
                0,
                Aim::Row(1),
                120.,
                Shown::Lifted(120.),
            ),
            (
                "kept inside the row",
                0,
                0,
                Aim::Row(2),
                900.,
                Shown::Lifted(220.),
            ),
            (
                "and at its start",
                1,
                1,
                Aim::Row(0),
                -900.,
                Shown::Lifted(-110.),
            ),
            (
                "the one passed slides back",
                1,
                0,
                Aim::Row(1),
                120.,
                Shown::Slid(-110.),
            ),
            (
                "the one not reached stays",
                2,
                0,
                Aim::Row(1),
                120.,
                Shown::Still,
            ),
            (
                "dragged back, the passed slide on",
                0,
                2,
                Aim::Row(0),
                -230.,
                Shown::Slid(110.),
            ),
            (
                "before where it lands, still",
                0,
                1,
                Aim::Row(1),
                0.,
                Shown::Still,
            ),
            (
                "beside a pane it is gone",
                0,
                0,
                Aim::Beside(7, Edge::Left),
                0.,
                Shown::Gone,
            ),
            ("away it is gone", 1, 1, Aim::Away, 0., Shown::Gone),
            (
                "joining a tab it is gone",
                0,
                0,
                Aim::Onto(1),
                90.,
                Shown::Gone,
            ),
            (
                "the one it joins stays",
                1,
                0,
                Aim::Onto(1),
                90.,
                Shown::Still,
            ),
            (
                "the ones after close the gap",
                2,
                1,
                Aim::Away,
                0.,
                Shown::Slid(-110.),
            ),
            ("the ones before stay", 0, 1, Aim::Away, 0., Shown::Still),
        ];
        for (what, i, from, a, moved, want) in rows {
            assert_eq!(shown(*i, *from, a, *moved, &ROW, 0), *want, "{what}");
        }
        // (what, from, to, moved, want): from where it was let go to its new place.
        let lands: &[(&str, usize, usize, f32, f32)] = &[
            ("to the next place, let go exactly there", 0, 1, 110., 0.),
            ("to the next place, short of it", 0, 1, 90., -20.),
            ("back to the start, past it", 2, 0, -230., -10.),
            ("back where it was", 1, 1, 15., 15.),
        ];
        for (what, from, to, moved, want) in lands {
            assert_eq!(landing(*from, *to, *moved, &ROW, 0), *want, "{what}");
        }
    }

    #[test]
    fn an_edge_takes_its_half() {
        let rows: &[(Edge, (Axis, End), [f32; 4])] = &[
            (Edge::Left, (Axis::Across, End::Before), [2., 102., 2., 2.]),
            (Edge::Right, (Axis::Across, End::After), [2., 2., 2., 102.]),
            (Edge::Top, (Axis::Down, End::Before), [2., 2., 52., 2.]),
            (Edge::Bottom, (Axis::Down, End::After), [52., 2., 2., 2.]),
        ];
        for (edge, split, half) in rows {
            assert_eq!(
                (edge.split(), edge.half(200., 100., 2.)),
                (*split, *half),
                "{edge:?}"
            );
        }
    }
}
