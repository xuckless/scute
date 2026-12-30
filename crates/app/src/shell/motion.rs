//! The window's motion: tabs sliding as workspaces, panes popping open and shut and gliding to their new places. What
//! is on show is compared with what was on show, here and nowhere else: the tabs and their splits know nothing of it.
//! Layout is always the final one, so a terminal is sized once; only where and how it is painted moves.

use super::{Split, Spot, Tab};
use crate::look::Look;
use crate::pane::TermPane;
use parallax::gpui::{
    AnyElement, App, Bounds, ContentMask, Element, ElementId, Entity, GlobalElementId,
    InspectorElementId, IntoElement, LayoutId, PaintTransform, Pixels, Size, Style, Window, point,
    px, relative, size,
};
use parallax::motion::curves::{Cubic, Curve};
use parallax::motion::{Timing, Transition};
use scute_config::{Moves, PaneFrom};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;
use std::time::{Duration, Instant};

/// Numbers on their way from where they are to where they go, on a cubic Bézier. Sent somewhere else mid-way, they
/// set off from where they are.
#[derive(Clone, Copy, Debug)]
pub(super) struct Tween<const N: usize> {
    from: [f32; N],
    to: [f32; N],
    since: Instant,
    time: Duration,
    ease: [f32; 4],
}

impl<const N: usize> Tween<N> {
    pub(super) fn rest(at: [f32; N], now: Instant) -> Self {
        Tween {
            from: at,
            to: at,
            since: now,
            time: Duration::ZERO,
            ease: [0., 0., 1., 1.],
        }
    }

    pub(super) fn moving(&self, now: Instant) -> bool {
        self.from != self.to && now.saturating_duration_since(self.since) < self.time
    }

    pub(super) fn at(&self, now: Instant) -> [f32; N] {
        if !self.moving(now) {
            return self.to;
        }
        let t = now.saturating_duration_since(self.since).as_secs_f32() / self.time.as_secs_f32();
        let [a, b, c, d] = self.ease;
        let e = Cubic::new(a, b, c, d).transform(t.clamp(0., 1.));
        std::array::from_fn(|i| self.from[i] + (self.to[i] - self.from[i]) * e)
    }

    /// Off to `to` from where they are now, in `ms`.
    pub(super) fn go(&mut self, to: [f32; N], ms: f32, ease: [f32; 4], now: Instant) {
        *self = Tween {
            from: self.at(now),
            to,
            since: now,
            time: Duration::from_micros((ms.max(0.) * 1000.) as u64),
            ease,
        };
    }

    /// The goal is now `to` without setting off anew: a move under way ends there, one at rest is there.
    fn follow(&mut self, to: [f32; N], now: Instant) {
        match self.moving(now) {
            true => self.to = to,
            false => *self = Tween::rest(to, now),
        }
    }
}

/// What the panes' goals changing means this drawing.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Arrival {
    /// The same arrangement: a window resized, a gap or an edge dragged. Panes are where they are laid out.
    Follow,
    /// Split, closed, zoomed, evened out: panes glide, new ones pop. Said once per change, and holding until a pane
    /// has been laid out under it: the window may draw twice before it paints.
    Glide,
    /// The same, with its panes laid out.
    Glided,
}

/// A pane of the tab on show.
struct Placed {
    /// x, y, w, h in window px.
    place: Tween<4>,
    /// 0 is not there, 1 is wholly there.
    presence: Tween<1>,
    /// The point it grows from, as shares of its size.
    origin: [f32; 2],
    pane: Entity<TermPane>,
}

/// A closed pane, drawn where it was while it goes.
struct Ghost {
    at: [f32; 4],
    presence: Tween<1>,
    pane: Entity<TermPane>,
}

/// A split as it is on show: what stands where. A change is something to glide to.
fn arrange(split: &Split, cx: &App, shape: &mut DefaultHasher, present: &mut Vec<Spot>) {
    match split {
        Split::Pane(p) => {
            let id = p.entity_id();
            (0u8, id).hash(shape);
            present.push(Spot::Pane(id));
            if let Some(a) = &p.read(cx).aside {
                (a.axis == super::Axis::Down, a.share.to_bits()).hash(shape);
                present.push(Spot::Panel(id));
            }
        }
        Split::Run(axis, kids) => {
            (1u8, *axis == super::Axis::Down, kids.len()).hash(shape);
            for (weight, kid) in kids {
                weight.to_bits().hash(shape);
                arrange(kid, cx, shape, present);
            }
        }
    }
}

/// The tab on show as it was last drawn.
struct On {
    tab: u64,
    place: usize,
    shape: u64,
}

pub(super) struct Stage {
    on: Option<On>,
    /// How many tabs the view still has to travel to the one on show: tab `i` is drawn `i - active + slide` away.
    slide: Tween<1>,
    arrival: Arrival,
    panes: HashMap<Spot, Placed>,
    ghosts: HashMap<Spot, Ghost>,
    moves: Moves,
    pane_from: PaneFrom,
}

/// Where a new pane at `new` grows from: its middle, or its edge on the side of the pane among `before` it was cut
/// from (the one that held its middle).
fn grows_from(from: PaneFrom, new: [f32; 4], before: impl Iterator<Item = [f32; 4]>) -> [f32; 2] {
    const MIDDLE: [f32; 2] = [0.5, 0.5];
    if from == PaneFrom::Middle {
        return MIDDLE;
    }
    let [x, y, w, h] = new;
    let (cx, cy) = (x + w / 2., y + h / 2.);
    let cut = before
        .into_iter()
        .find(|[x, y, w, h]| (*x..x + w).contains(&cx) && (*y..y + h).contains(&cy));
    let Some([ox, oy, ow, oh]) = cut else {
        return MIDDLE;
    };
    // How far the new pane's middle is off the old one's, as a share of it: the longer way is the way of the split.
    let (dx, dy) = (
        (cx - ox - ow / 2.) / ow.max(1.),
        (cy - oy - oh / 2.) / oh.max(1.),
    );
    match (dx.abs() >= dy.abs(), dx > 0., dy > 0.) {
        (true, true, _) => [0., 0.5],
        (true, false, _) => [1., 0.5],
        (false, _, true) => [0.5, 0.],
        (false, _, false) => [0.5, 1.],
    }
}

/// How many tabs the view has to travel, when the one on show was at place `was` and is now the one at `now`;
/// `gone` is a closed one, whose neighbours moved up into its place.
fn travel(was: usize, now: usize, gone: bool) -> f32 {
    now as f32 - was as f32 + f32::from(u8::from(gone && now >= was))
}

impl Stage {
    pub(super) fn new(look: &Look) -> Rc<RefCell<Stage>> {
        Rc::new(RefCell::new(Stage {
            on: None,
            slide: Tween::rest([0.], Instant::now()),
            arrival: Arrival::Follow,
            panes: HashMap::new(),
            ghosts: HashMap::new(),
            moves: look.moves,
            pane_from: look.ui.motion.pane_from,
        }))
    }

    /// Nothing is on show (the settings are over the tabs): what comes back comes as it is.
    pub(super) fn hide(&mut self) {
        self.on = None;
        self.slide = Tween::rest([0.], Instant::now());
        self.panes.clear();
        self.ghosts.clear();
    }

    /// A drawing begins: tab `tab` (at `place` in the row) is on show, arranged as `shape` says, holding `present`.
    /// `held` is something being dragged, which the panes follow directly; `still_there` says whether the tab that was
    /// on show is still in the row, and where.
    pub(super) fn see(&mut self, look: &Look, tabs: &[Tab], active: usize, held: bool, cx: &App) {
        let now = Instant::now();
        let moves = look.moves;
        (self.moves, self.pane_from) = (moves, look.ui.motion.pane_from);
        let Some(t) = tabs.get(active) else {
            return self.hide();
        };
        let mut present = Vec::new();
        let mut hasher = DefaultHasher::new();
        t.zoomed.hash(&mut hasher);
        match t.zoomed {
            true => arrange(
                &Split::Pane(t.focused.clone()),
                cx,
                &mut hasher,
                &mut present,
            ),
            false => arrange(&t.root, cx, &mut hasher, &mut present),
        }
        let (tab, place, shape) = (t.id, active, hasher.finish());
        self.ghosts.retain(|_, g| g.presence.moving(now));
        self.arrival = match &self.on {
            Some(on) if on.tab == tab => match (on.shape != shape && !held, self.arrival) {
                (true, _) | (false, Arrival::Glide) => Arrival::Glide,
                (false, Arrival::Follow | Arrival::Glided) => Arrival::Follow,
            },
            Some(on) => {
                let was = tabs.iter().position(|t| t.id == on.tab);
                let off = travel(was.unwrap_or(on.place), place, was.is_none());
                let [left] = self.slide.at(now);
                self.slide = Tween::rest([left + off], now);
                self.slide.go([0.], moves.slide, moves.ease, now);
                self.panes.clear();
                self.ghosts.clear();
                Arrival::Follow
            }
            None => Arrival::Follow,
        };
        self.on = Some(On { tab, place, shape });
        for spot in &present {
            self.ghosts.remove(spot);
        }
        let gone: Vec<Spot> = (self.panes.keys())
            .filter(|k| !present.contains(k))
            .cloned()
            .collect();
        for spot in gone {
            let Some(p) = self.panes.remove(&spot) else {
                continue;
            };
            // What a pane's `scee` showed goes at once: its view went with it.
            if self.arrival != Arrival::Follow && matches!(spot, Spot::Pane(_)) {
                let mut presence = Tween::rest(p.presence.at(now), now);
                presence.go([0.], moves.shut, moves.ease, now);
                let ghost = Ghost {
                    at: p.place.at(now),
                    presence,
                    pane: p.pane,
                };
                self.ghosts.insert(spot, ghost);
            }
        }
    }

    /// How many tabs away tab `i` of the row is drawn, with tab `active` on show.
    pub(super) fn away(&self, i: usize, active: usize) -> f32 {
        i as f32 - active as f32 + self.slide.at(Instant::now())[0]
    }

    pub(super) fn sliding(&self) -> bool {
        self.slide.moving(Instant::now())
    }

    pub(super) fn leaving(&self) -> Vec<Entity<TermPane>> {
        self.ghosts.values().map(|g| g.pane.clone()).collect()
    }

    /// Where to paint the pane at `spot`, laid out at `bounds`: its rect now, how it is scaled and how much it shows,
    /// and whether it is still on its way.
    fn pane(&mut self, spot: &Spot, pane: &Entity<TermPane>, bounds: [f32; 4]) -> Painted {
        let now = Instant::now();
        let (moves, arrival) = (self.moves, self.arrival);
        if !self.panes.contains_key(spot) {
            let mut presence = Tween::rest([1.], now);
            let mut origin = [0.5, 0.5];
            if arrival != Arrival::Follow {
                let before = self.panes.values().map(|p| p.place.to);
                origin = grows_from(self.pane_from, bounds, before);
                presence = Tween::rest([0.], now);
                presence.go([1.], moves.pop, moves.ease, now);
            }
            let placed = Placed {
                place: Tween::rest(bounds, now),
                presence,
                origin,
                pane: pane.clone(),
            };
            self.panes.insert(spot.clone(), placed);
        }
        let Some(p) = self.panes.get_mut(spot) else {
            return Painted::still(bounds);
        };
        match arrival {
            Arrival::Glide | Arrival::Glided if p.place.to != bounds => {
                p.place.go(bounds, moves.glide, moves.ease, now)
            }
            Arrival::Glide | Arrival::Glided | Arrival::Follow => p.place.follow(bounds, now),
        }
        if arrival == Arrival::Glide {
            self.arrival = Arrival::Glided;
        }
        let [at] = p.presence.at(now);
        Painted {
            at: p.place.at(now),
            scale: moves.pop_from + (1. - moves.pop_from) * at,
            origin: p.origin,
            opacity: at,
            moving: p.place.moving(now) || p.presence.moving(now),
        }
    }

    fn ghost(&self, spot: &Spot, bounds: [f32; 4]) -> Painted {
        let now = Instant::now();
        let Some(g) = self.ghosts.get(spot) else {
            return Painted {
                opacity: 0.,
                ..Painted::still(bounds)
            };
        };
        let [at] = g.presence.at(now);
        Painted {
            at: g.at,
            scale: self.moves.shut_to + (1. - self.moves.shut_to) * at,
            origin: [0.5, 0.5],
            opacity: at,
            moving: g.presence.moving(now),
        }
    }
}

/// How a pane is painted this frame.
#[derive(Clone, Copy, Debug)]
pub(super) struct Painted {
    at: [f32; 4],
    scale: f32,
    origin: [f32; 2],
    opacity: f32,
    moving: bool,
}

impl Painted {
    fn still(at: [f32; 4]) -> Painted {
        Painted {
            at,
            scale: 1.,
            origin: [0.5, 0.5],
            opacity: 1.,
            moving: false,
        }
    }

    fn transform(&self) -> PaintTransform {
        let [x, y, w, h] = self.at;
        let [ox, oy] = self.origin;
        PaintTransform::scale_about(self.scale, point(px(x + w * ox), px(y + h * oy)))
    }
}

fn numbers(b: Bounds<Pixels>) -> [f32; 4] {
    [
        b.origin.x.into(),
        b.origin.y.into(),
        b.size.width.into(),
        b.size.height.into(),
    ]
}

/// A style that takes all the room its parent gives.
fn fill() -> Style {
    Style {
        size: size(relative(1.).into(), relative(1.).into()),
        min_size: size(px(0.).into(), px(0.).into()),
        flex_grow: 1.,
        ..Style::default()
    }
}

/// A time and its curve as Parallax's own transitions take them.
pub(super) fn ease(ms: f32, [a, b, c, d]: [f32; 4]) -> Transition {
    Transition::from(Timing::new(
        Duration::from_secs_f32(ms.max(0.) / 1000.),
        Cubic::new(a, b, c, d),
    ))
}

/// What a moving element is.
pub(super) enum Moving {
    /// A pane of the tab on show, at the room layout gives it.
    Pane(Spot, Entity<TermPane>),
    /// A closed pane, where it was.
    Ghost(Spot),
    /// A tab's panes, this many tabs to the side (`down`: above and below) of where they are laid out; a tab a whole
    /// place away sits `travel` of the stage off and shows `fade` of itself.
    Page {
        away: f32,
        down: bool,
        sliding: bool,
    },
}

/// An element painted somewhere else than it is laid out, or other than at its size, while it moves.
pub(super) struct Move {
    stage: Rc<RefCell<Stage>>,
    what: Moving,
    /// How much bigger the room is than what is painted now: what `Held` inside adds, to keep its final size.
    spare: Rc<Cell<Size<Pixels>>>,
    child: AnyElement,
}

impl Move {
    pub(super) fn new(
        stage: &Rc<RefCell<Stage>>,
        what: Moving,
        spare: Rc<Cell<Size<Pixels>>>,
        child: impl IntoElement,
    ) -> Move {
        Move {
            stage: stage.clone(),
            what,
            spare,
            child: child.into_any_element(),
        }
    }
}

impl Element for Move {
    type RequestLayoutState = ();
    type PrepaintState = Painted;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (window.request_layout(fill(), [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Painted {
        let room = numbers(bounds);
        let painted = match &self.what {
            Moving::Pane(spot, pane) => self.stage.borrow_mut().pane(spot, pane, room),
            Moving::Ghost(spot) => self.stage.borrow().ghost(spot, room),
            Moving::Page {
                away,
                down,
                sliding,
            } => {
                let moves = self.stage.borrow().moves;
                let [x, y, w, h] = room;
                let (dx, dy) = match down {
                    true => (0., away * moves.travel * h),
                    false => (away * moves.travel * w, 0.),
                };
                Painted {
                    at: [x + dx, y + dy, w, h],
                    opacity: 1. - (1. - moves.away) * away.abs().min(1.),
                    moving: *sliding,
                    ..Painted::still(room)
                }
            }
        };
        let [x, y, w, h] = painted.at;
        let now = size(px(w), px(h));
        self.spare.set(size(
            bounds.size.width - now.width,
            bounds.size.height - now.height,
        ));
        self.child.layout_as_root(now.into(), window, cx);
        let (transform, opacity) = (painted.transform(), painted.opacity);
        window.with_paint_transform(transform, |window| {
            window.with_element_opacity(Some(opacity), |window| {
                self.child.prepaint_at(point(px(x), px(y)), window, cx)
            })
        });
        painted
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        painted: &mut Painted,
        window: &mut Window,
        cx: &mut App,
    ) {
        let (transform, opacity) = (painted.transform(), painted.opacity);
        window.with_paint_transform(transform, |window| {
            window.with_element_opacity(Some(opacity), |window| self.child.paint(window, cx))
        });
        if painted.moving {
            window.request_animation_frame();
        }
    }
}

/// What keeps its final size while the sheet round it is on its way there, cut to the sheet: a terminal is sized once,
/// not every frame.
pub(super) struct Held {
    pub(super) spare: Rc<Cell<Size<Pixels>>>,
    pub(super) child: AnyElement,
}

impl Element for Held {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (window.request_layout(fill(), [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let spare = self.spare.get();
        // On whole device pixels, as layout puts it, so the size at the end of a move is the size it had all along.
        let scale = window.scale_factor();
        let whole = |v: Pixels| px((f32::from(v) * scale).round().max(0.) / scale);
        let kept = size(
            whole(bounds.size.width + spare.width),
            whole(bounds.size.height + spare.height),
        );
        self.child.layout_as_root(kept.into(), window, cx);
        window.with_content_mask(Some(ContentMask::rect(bounds)), |window| {
            self.child.prepaint_at(bounds.origin, window, cx)
        });
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        window.with_content_mask(Some(ContentMask::rect(bounds)), |window| {
            self.child.paint(window, cx)
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tweens_set_off_from_where_they_are() {
        let t0 = Instant::now();
        let at = |ms| t0 + Duration::from_millis(ms);
        let linear = [0., 0., 1., 1.];
        let mut t = Tween::rest([0.], t0);
        t.go([10.], 100., linear, t0);
        for (name, ms, value, moving) in [
            ("starting", 0, 0., true),
            ("half way", 50, 5., true),
            ("there", 100, 10., false),
            ("long after", 900, 10., false),
        ] {
            assert!((t.at(at(ms))[0] - value).abs() < 0.05, "{name}");
            assert_eq!(t.moving(at(ms)), moving, "{name}");
        }
        let mut back = t;
        back.go([0.], 100., linear, at(50));
        assert!(
            (back.at(at(50))[0] - 5.).abs() < 0.05,
            "turns round in place"
        );
        assert!((back.at(at(100))[0] - 2.5).abs() < 0.05);
        let mut off = t;
        off.go([3.], 0., linear, at(50));
        assert_eq!(
            (off.at(at(50)), off.moving(at(50))),
            ([3.], false),
            "no time"
        );
        let mut under_way = t;
        under_way.follow([20.], at(50));
        assert_eq!(under_way.at(at(100)), [20.], "a move ends at the new goal");
        let mut rested = t;
        rested.follow([20.], at(200));
        assert_eq!((rested.at(at(200)), rested.moving(at(200))), ([20.], false));
    }

    #[test]
    fn tabs_travel_by_their_order() {
        for (name, was, now, gone, want) in [
            ("next", 0, 1, false, 1.),
            ("back two", 3, 1, false, -2.),
            (
                "closed, its right neighbour takes its place",
                1,
                1,
                true,
                1.,
            ),
            ("closed the last one", 2, 1, true, -1.),
        ] {
            assert_eq!(travel(was, now, gone), want, "{name}");
        }
    }

    #[test]
    fn a_pane_grows_from_the_split() {
        let whole = [0., 0., 100., 80.];
        for (name, from, new, want) in [
            ("middle", PaneFrom::Middle, [52., 0., 48., 80.], [0.5, 0.5]),
            (
                "to the right",
                PaneFrom::Edge,
                [52., 0., 48., 80.],
                [0., 0.5],
            ),
            ("to the left", PaneFrom::Edge, [0., 0., 48., 80.], [1., 0.5]),
            ("below", PaneFrom::Edge, [0., 42., 100., 38.], [0.5, 0.]),
            ("above", PaneFrom::Edge, [0., 0., 100., 38.], [0.5, 1.]),
            (
                "cut from nothing",
                PaneFrom::Edge,
                [200., 0., 48., 80.],
                [0.5, 0.5],
            ),
        ] {
            assert_eq!(grows_from(from, new, [whole].into_iter()), want, "{name}");
        }
    }
}
