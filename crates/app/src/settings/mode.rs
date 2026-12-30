//! The one thing the pane is in the middle of: every (mode, event) and what it asks the pane to do.

use super::{SHORTCUTS, Typing};
use parallax::gpui::Task;
use scute_config::Chord;
use scute_config::walk::{join, under};

/// The one thing the pane is in the middle of, with what belongs to it. `T` is what a field being typed in carries
/// (`Typing`) and `B` the beat a held button repeats on, which stops when the mode goes; the tests carry `()`. Every
/// change goes through `Mode::next`.
#[derive(Debug, PartialEq)]
pub(super) enum Mode<T = Typing, B = Task<()>> {
    Idle,
    /// Typing a value (text, number, Bézier, icon) or a theme's new name.
    Edit {
        path: String,
        typing: T,
    },
    /// Naming a key to add to a map.
    AddKey {
        path: String,
        typing: T,
    },
    /// Pasting settings, or a file's path to read them from.
    Import(T),
    /// A choice's menu is open.
    Choice(String),
    /// A colour's picker is open in place, with its hex field; `hsv` is where the picker's knobs sit.
    Colour {
        path: String,
        hsv: [f32; 3],
        typing: T,
    },
    /// A Bézier's handles are out to drag.
    Bezier(String),
    /// A number dragged sideways: where the drag began and the value then.
    Scrub {
        path: String,
        from: f32,
        was: f64,
        moved: bool,
    },
    /// Waiting for a chord for an action's binding `index` (its count for a new one); `clash` is the other action
    /// already bound to the chord pressed, and the chord's spec.
    Record {
        action: String,
        index: usize,
        clash: Option<(String, String)>,
    },
    /// A slider's knob held: where its track starts and how wide it is.
    Slide {
        path: String,
        left: f32,
        width: f32,
    },
    /// A number's minus or plus held down: `by` steps at each beat.
    Hold {
        path: String,
        by: f64,
        beat: B,
    },
    /// Waiting for a chord to find what it does.
    FindKey,
    /// Asking whether everything goes back to how it shipped: the one question the settings ask.
    Reset,
}

/// What can happen to the mode.
#[derive(Debug, PartialEq)]
pub(super) enum Event<T = Typing, B = Task<()>> {
    /// Something was pressed that starts a mode.
    Open(Mode<T, B>),
    /// A field was submitted or let go, a menu picked from or shut, a clash answered.
    Done,
    /// Escape, with no modifier.
    Escape,
    /// A modifier went down, on its own, while the pane itself has focus.
    Modifier,
    /// Any other key while the pane itself has focus; `owners` are the actions already bound to it.
    Chord {
        chord: Chord,
        spec: String,
        owners: Vec<String>,
    },
    /// The pane itself doesn't have focus (it went to the search, or away).
    Blur,
    /// The pointer moved; `left` is the left button held.
    Move { x: f32, left: bool },
    /// The left button came up over the pane.
    Up,
    /// The value at this path changed shape (an item moved, copied, removed or reset): what points into it is stale.
    Changed(String),
    /// The colour picker's knobs go here (the hex field read, or the picker dragged).
    Hsv([f32; 3]),
    /// The held button's beat.
    Beat,
    /// Tab or an arrow, with the focus on something in the pane that made no use of it.
    Walk { back: bool },
}

/// What a change of mode asks the pane to do.
#[derive(Debug, PartialEq)]
pub(super) enum Act {
    /// The event changed nothing and goes on (a key to the app): no redraw, so a pointer moving costs nothing.
    Ignore,
    /// The mode changed; draw it again.
    Redraw,
    /// The key stops here.
    Take,
    Close,
    Bind {
        action: String,
        index: usize,
        spec: String,
    },
    Find(Chord),
    /// Enter, with nothing under way: the welcome's Next. The key still goes on.
    Next,
    Scrub {
        path: String,
        was: f64,
        dx: f32,
    },
    /// Type the number at this path.
    Type(String),
    /// The slider at this path goes `t` of the way along its range.
    Slide {
        path: String,
        t: f32,
    },
    /// The number at this path goes `by` steps on.
    Step {
        path: String,
        by: f64,
    },
    /// The focus goes to the next control, or the one before.
    Walk {
        back: bool,
    },
    /// The choice whose menu is open goes to the next one, or the one before.
    Choose {
        path: String,
        back: bool,
    },
    /// The focus goes to the question's other answer.
    Other,
}

/// Enter on its own: the welcome's Next.
fn enter() -> Chord {
    Chord {
        key: "enter".into(),
        ..Chord::default()
    }
}

/// The keys that walk the focus, and whether they walk it back.
const WALK: &[(&str, bool, bool)] = &[
    ("tab", false, false),
    ("tab", true, true),
    ("down", false, false),
    ("up", false, true),
];

/// Which way a chord walks the focus, if it does.
pub(super) fn walks(chord: &Chord) -> Option<bool> {
    WALK.iter()
        .find(|(key, shift, _)| {
            *chord
                == Chord {
                    key: (*key).into(),
                    shift: *shift,
                    ..Chord::default()
                }
        })
        .map(|(.., back)| *back)
}

/// How far the pointer goes before a press on a number is a drag, logical px.
const SCRUB_SLOP: f32 = 3.;

impl<T, B> Mode<T, B> {
    /// Whether the mode points into `root`, so a change of its shape leaves the mode pointing at the wrong thing.
    fn inside(&self, root: &str) -> bool {
        match self {
            Mode::Edit { path, .. }
            | Mode::AddKey { path, .. }
            | Mode::Colour { path, .. }
            | Mode::Scrub { path, .. }
            | Mode::Slide { path, .. }
            | Mode::Hold { path, .. }
            | Mode::Choice(path)
            | Mode::Bezier(path) => under(path, root),
            Mode::Record { action, .. } => under(&join(SHORTCUTS, action), root),
            Mode::Idle | Mode::Import(_) | Mode::FindKey | Mode::Reset => false,
        }
    }

    /// Every (mode, event) is written out here; add behaviour as a mode, an event or a row, never as a check around
    /// a call to `go`.
    pub(super) fn next(self, ev: Event<T, B>) -> (Mode<T, B>, Act) {
        use Mode as M;
        match ev {
            Event::Open(mode) => (mode, Act::Redraw),
            Event::Done => (M::Idle, Act::Redraw),
            Event::Escape => self.escape(),
            Event::Modifier => self.modifier(),
            Event::Chord {
                chord,
                spec,
                owners,
            } => self.chord(chord, spec, owners),
            Event::Blur => self.blur(),
            Event::Move { x, left } => self.pointer_moved(x, left),
            Event::Up => self.up(),
            Event::Changed(root) => match self.inside(&root) {
                true => (M::Idle, Act::Redraw),
                false => (self, Act::Ignore),
            },
            Event::Hsv(hsv) => self.knobs(hsv),
            Event::Beat => self.beat(),
            Event::Walk { back } => self.walk(back),
        }
    }

    /// Escape, with no modifier.
    fn escape(self) -> (Mode<T, B>, Act) {
        use Mode as M;
        match self {
            M::Idle => (M::Idle, Act::Close),
            M::Edit { .. }
            | M::AddKey { .. }
            | M::Import(_)
            | M::Slide { .. }
            | M::Hold { .. }
            | M::Reset
            | M::Choice(_)
            | M::Colour { .. }
            | M::Bezier(_)
            | M::Scrub { .. }
            | M::Record { .. }
            | M::FindKey => (M::Idle, Act::Take),
        }
    }

    /// Nothing reaches the app's shortcuts while a chord is being taken.
    fn modifier(self) -> (Mode<T, B>, Act) {
        use Mode as M;
        match self {
            m @ (M::Record { clash: None, .. } | M::FindKey) => (m, Act::Take),
            m @ (M::Idle
            | M::Edit { .. }
            | M::AddKey { .. }
            | M::Import(_)
            | M::Slide { .. }
            | M::Hold { .. }
            | M::Reset
            | M::Choice(_)
            | M::Colour { .. }
            | M::Bezier(_)
            | M::Scrub { .. }
            | M::Record { clash: Some(_), .. }) => (m, Act::Ignore),
        }
    }

    /// A key while the pane has focus.
    fn chord(self, chord: Chord, spec: String, owners: Vec<String>) -> (Mode<T, B>, Act) {
        use Mode as M;
        match self {
            M::Record {
                action,
                index,
                clash: None,
            } => match owners.into_iter().find(|o| *o != action) {
                Some(other) => (
                    M::Record {
                        action,
                        index,
                        clash: Some((other, spec)),
                    },
                    Act::Take,
                ),
                None => (
                    M::Idle,
                    Act::Bind {
                        action,
                        index,
                        spec,
                    },
                ),
            },
            M::FindKey => (M::Idle, Act::Find(chord)),
            M::Idle if chord == enter() => (M::Idle, Act::Next),
            // Not a chord for the app: it goes where it goes from any control.
            m @ (M::Idle
            | M::Edit { .. }
            | M::AddKey { .. }
            | M::Import(_)
            | M::Slide { .. }
            | M::Hold { .. }
            | M::Reset
            | M::Choice(_)
            | M::Colour { .. }
            | M::Bezier(_)
            | M::Scrub { .. }
            | M::Record { clash: Some(_), .. })
                if walks(&chord).is_some() =>
            {
                let back = walks(&chord).unwrap_or_default();
                m.next(Event::Walk { back })
            }
            m @ (M::Idle
            | M::Edit { .. }
            | M::AddKey { .. }
            | M::Import(_)
            | M::Slide { .. }
            | M::Hold { .. }
            | M::Reset
            | M::Choice(_)
            | M::Colour { .. }
            | M::Bezier(_)
            | M::Scrub { .. }
            | M::Record { clash: Some(_), .. }) => (m, Act::Ignore),
        }
    }

    /// Waiting for a chord needs the pane's focus: keys typed elsewhere are not a chord.
    fn blur(self) -> (Mode<T, B>, Act) {
        use Mode as M;
        match self {
            M::Record { .. } | M::FindKey => (M::Idle, Act::Redraw),
            m @ (M::Idle
            | M::Edit { .. }
            | M::AddKey { .. }
            | M::Import(_)
            | M::Slide { .. }
            | M::Hold { .. }
            | M::Reset
            | M::Choice(_)
            | M::Colour { .. }
            | M::Bezier(_)
            | M::Scrub { .. }) => (m, Act::Ignore),
        }
    }

    /// The pointer moved.
    fn pointer_moved(self, x: f32, left: bool) -> (Mode<T, B>, Act) {
        use Mode as M;
        match self {
            // The button came up somewhere the pane didn't hear it: the drag is over.
            M::Scrub { .. } | M::Slide { .. } | M::Hold { .. } if !left => (M::Idle, Act::Redraw),
            M::Slide { path, left, width } => {
                let t = ((x - left) / width.max(1.)).clamp(0., 1.);
                let act = Act::Slide {
                    path: path.clone(),
                    t,
                };
                (M::Slide { path, left, width }, act)
            }
            // The pointer trembling on a held button lets nothing go.
            m @ M::Hold { .. } => (m, Act::Ignore),
            M::Scrub {
                path,
                from,
                was,
                moved,
            } => {
                let dx = x - from;
                let moved = moved || dx.abs() > SCRUB_SLOP;
                let act = match moved {
                    true => Act::Scrub {
                        path: path.clone(),
                        was,
                        dx,
                    },
                    false => Act::Ignore,
                };
                (
                    M::Scrub {
                        path,
                        from,
                        was,
                        moved,
                    },
                    act,
                )
            }
            m @ (M::Idle
            | M::Edit { .. }
            | M::AddKey { .. }
            | M::Import(_)
            | M::Reset
            | M::Choice(_)
            | M::Colour { .. }
            | M::Bezier(_)
            | M::Record { .. }
            | M::FindKey) => (m, Act::Ignore),
        }
    }

    /// The left button came up.
    fn up(self) -> (Mode<T, B>, Act) {
        use Mode as M;
        match self {
            // A press that never moved is a press to type it.
            M::Scrub {
                path, moved: false, ..
            } => (M::Idle, Act::Type(path)),
            M::Scrub { moved: true, .. } | M::Slide { .. } | M::Hold { .. } => {
                (M::Idle, Act::Redraw)
            }
            m @ (M::Idle
            | M::Edit { .. }
            | M::AddKey { .. }
            | M::Import(_)
            | M::Reset
            | M::Choice(_)
            | M::Colour { .. }
            | M::Bezier(_)
            | M::Record { .. }
            | M::FindKey) => (m, Act::Ignore),
        }
    }

    /// The colour picker's knobs.
    fn knobs(self, hsv: [f32; 3]) -> (Mode<T, B>, Act) {
        use Mode as M;
        match self {
            M::Colour { path, typing, .. } => (M::Colour { path, hsv, typing }, Act::Redraw),
            m @ (M::Idle
            | M::Edit { .. }
            | M::AddKey { .. }
            | M::Import(_)
            | M::Slide { .. }
            | M::Hold { .. }
            | M::Reset
            | M::Choice(_)
            | M::Bezier(_)
            | M::Scrub { .. }
            | M::Record { .. }
            | M::FindKey) => (m, Act::Ignore),
        }
    }

    /// The held button's beat.
    fn beat(self) -> (Mode<T, B>, Act) {
        use Mode as M;
        match self {
            M::Hold { path, by, beat } => {
                let act = Act::Step {
                    path: path.clone(),
                    by,
                };
                (M::Hold { path, by, beat }, act)
            }
            m @ (M::Idle
            | M::Edit { .. }
            | M::AddKey { .. }
            | M::Import(_)
            | M::Slide { .. }
            | M::Reset
            | M::Choice(_)
            | M::Colour { .. }
            | M::Bezier(_)
            | M::Scrub { .. }
            | M::Record { .. }
            | M::FindKey) => (m, Act::Ignore),
        }
    }

    /// Tab or an arrow that nothing used.
    fn walk(self, back: bool) -> (Mode<T, B>, Act) {
        use Mode as M;
        match self {
            M::Choice(path) => {
                let act = Act::Choose {
                    path: path.clone(),
                    back,
                };
                (M::Choice(path), act)
            }
            M::Reset => (M::Reset, Act::Other),
            // The keys are no longer the pane's to take a chord from.
            M::Record { .. } | M::FindKey => (M::Idle, Act::Walk { back }),
            m @ (M::Idle
            | M::Edit { .. }
            | M::AddKey { .. }
            | M::Import(_)
            | M::Slide { .. }
            | M::Hold { .. }
            | M::Colour { .. }
            | M::Bezier(_)
            | M::Scrub { .. }) => (m, Act::Walk { back }),
        }
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    type M = Mode<(), ()>;
    type E = Event<(), ()>;

    // Every mode that points at a row points into `themes/1`; the recording one into `ui/keys/copy`.
    fn idle() -> M {
        Mode::Idle
    }
    fn edit() -> M {
        Mode::Edit {
            path: "themes/1/name".into(),
            typing: (),
        }
    }
    fn add_key() -> M {
        Mode::AddKey {
            path: "themes/1".into(),
            typing: (),
        }
    }
    fn import() -> M {
        Mode::Import(())
    }
    fn choice() -> M {
        Mode::Choice("themes/1/name".into())
    }
    fn colour(hsv: [f32; 3]) -> M {
        Mode::Colour {
            path: "themes/1/ink".into(),
            hsv,
            typing: (),
        }
    }
    fn bezier() -> M {
        Mode::Bezier("themes/1/curve".into())
    }
    fn scrub(moved: bool) -> M {
        Mode::Scrub {
            path: "themes/1/size".into(),
            from: 0.,
            was: 1.,
            moved,
        }
    }
    fn record(clash: bool) -> M {
        Mode::Record {
            action: "copy".into(),
            index: 1,
            clash: clash.then(|| ("paste".to_owned(), "ctrl+shift+v".to_owned())),
        }
    }
    fn find() -> M {
        Mode::FindKey
    }
    pub(in super::super) fn v() -> Chord {
        Chord {
            ctrl: true,
            shift: true,
            key: "v".into(),
            ..Chord::default()
        }
    }
    fn chord(owners: &[&str]) -> E {
        Event::Chord {
            chord: v(),
            spec: "ctrl+shift+v".into(),
            owners: owners.iter().map(|o| (*o).to_owned()).collect(),
        }
    }
    fn far(left: bool) -> E {
        Event::Move { x: 100., left }
    }
    fn near() -> E {
        Event::Move { x: 2., left: true }
    }
    fn inside() -> E {
        Event::Changed("themes".into())
    }
    fn outside() -> E {
        Event::Changed("ui/grid".into())
    }
    fn hsv() -> E {
        Event::Hsv([200., 0.5, 0.5])
    }
    const GREY: [f32; 3] = [0., 0., 0.5];
    fn bind() -> Act {
        Act::Bind {
            action: "copy".into(),
            index: 1,
            spec: "ctrl+shift+v".into(),
        }
    }
    fn slide() -> M {
        Mode::Slide {
            path: "themes/1/size".into(),
            left: 50.,
            width: 200.,
        }
    }
    fn hold() -> M {
        Mode::Hold {
            path: "themes/1/size".into(),
            by: -1.,
            beat: (),
        }
    }
    fn reset() -> M {
        Mode::Reset
    }
    fn slid(t: f32) -> Act {
        Act::Slide {
            path: "themes/1/size".into(),
            t,
        }
    }
    fn walk(back: bool) -> E {
        Event::Walk { back }
    }
    fn plain(key: &str, shift: bool) -> E {
        Event::Chord {
            chord: Chord {
                key: key.into(),
                shift,
                ..Chord::default()
            },
            spec: key.into(),
            owners: Vec::new(),
        }
    }
    fn scrubbed() -> Act {
        Act::Scrub {
            path: "themes/1/size".into(),
            was: 1.,
            dx: 100.,
        }
    }

    #[test]
    fn mode_transitions() {
        use Act::{Close, Ignore, Redraw, Take};
        // One row per (mode, event): (name, mode, event, next mode, act).
        let table: Vec<(&str, M, E, M, Act)> = vec![
            // Open: whatever was pressed starts, from anywhere.
            ("idle open", idle(), Event::Open(edit()), edit(), Redraw),
            ("edit open", edit(), Event::Open(bezier()), bezier(), Redraw),
            (
                "add key open",
                add_key(),
                Event::Open(edit()),
                edit(),
                Redraw,
            ),
            (
                "import open",
                import(),
                Event::Open(choice()),
                choice(),
                Redraw,
            ),
            (
                "choice open",
                choice(),
                Event::Open(choice()),
                choice(),
                Redraw,
            ),
            (
                "colour open",
                colour(GREY),
                Event::Open(find()),
                find(),
                Redraw,
            ),
            (
                "bezier open",
                bezier(),
                Event::Open(import()),
                import(),
                Redraw,
            ),
            (
                "scrub open",
                scrub(false),
                Event::Open(edit()),
                edit(),
                Redraw,
            ),
            (
                "scrubbed open",
                scrub(true),
                Event::Open(edit()),
                edit(),
                Redraw,
            ),
            (
                "record open",
                record(false),
                Event::Open(find()),
                find(),
                Redraw,
            ),
            (
                "clash open",
                record(true),
                Event::Open(record(false)),
                record(false),
                Redraw,
            ),
            (
                "find open",
                find(),
                Event::Open(record(false)),
                record(false),
                Redraw,
            ),
            // Done: back to idle from anywhere.
            ("idle done", idle(), Event::Done, idle(), Redraw),
            ("edit done", edit(), Event::Done, idle(), Redraw),
            ("add key done", add_key(), Event::Done, idle(), Redraw),
            ("import done", import(), Event::Done, idle(), Redraw),
            ("choice done", choice(), Event::Done, idle(), Redraw),
            ("colour done", colour(GREY), Event::Done, idle(), Redraw),
            ("bezier done", bezier(), Event::Done, idle(), Redraw),
            ("scrub done", scrub(false), Event::Done, idle(), Redraw),
            ("scrubbed done", scrub(true), Event::Done, idle(), Redraw),
            ("record done", record(false), Event::Done, idle(), Redraw),
            ("clash done", record(true), Event::Done, idle(), Redraw),
            ("find done", find(), Event::Done, idle(), Redraw),
            // Escape: closes the pane when idle, else ends what is under way.
            ("idle escape closes", idle(), Event::Escape, idle(), Close),
            ("edit escape", edit(), Event::Escape, idle(), Take),
            ("add key escape", add_key(), Event::Escape, idle(), Take),
            ("import escape", import(), Event::Escape, idle(), Take),
            ("choice escape", choice(), Event::Escape, idle(), Take),
            ("colour escape", colour(GREY), Event::Escape, idle(), Take),
            ("bezier escape", bezier(), Event::Escape, idle(), Take),
            ("scrub escape", scrub(false), Event::Escape, idle(), Take),
            ("scrubbed escape", scrub(true), Event::Escape, idle(), Take),
            ("record escape", record(false), Event::Escape, idle(), Take),
            ("clash escape", record(true), Event::Escape, idle(), Take),
            ("find escape", find(), Event::Escape, idle(), Take),
            // A modifier alone: held back only while a chord is awaited.
            ("idle modifier", idle(), Event::Modifier, idle(), Ignore),
            ("edit modifier", edit(), Event::Modifier, edit(), Ignore),
            (
                "add key modifier",
                add_key(),
                Event::Modifier,
                add_key(),
                Ignore,
            ),
            (
                "import modifier",
                import(),
                Event::Modifier,
                import(),
                Ignore,
            ),
            (
                "choice modifier",
                choice(),
                Event::Modifier,
                choice(),
                Ignore,
            ),
            (
                "colour modifier",
                colour(GREY),
                Event::Modifier,
                colour(GREY),
                Ignore,
            ),
            (
                "bezier modifier",
                bezier(),
                Event::Modifier,
                bezier(),
                Ignore,
            ),
            (
                "scrub modifier",
                scrub(false),
                Event::Modifier,
                scrub(false),
                Ignore,
            ),
            (
                "scrubbed modifier",
                scrub(true),
                Event::Modifier,
                scrub(true),
                Ignore,
            ),
            (
                "record modifier waits",
                record(false),
                Event::Modifier,
                record(false),
                Take,
            ),
            (
                "clash modifier",
                record(true),
                Event::Modifier,
                record(true),
                Ignore,
            ),
            ("find modifier waits", find(), Event::Modifier, find(), Take),
            // A chord: bound or found while awaited, else it goes on to the app.
            ("idle chord", idle(), chord(&["paste"]), idle(), Ignore),
            (
                "idle enter is next",
                idle(),
                Event::Chord {
                    chord: enter(),
                    spec: "enter".into(),
                    owners: Vec::new(),
                },
                idle(),
                Act::Next,
            ),
            (
                "idle shift enter",
                idle(),
                Event::Chord {
                    chord: Chord {
                        shift: true,
                        ..enter()
                    },
                    spec: "shift+enter".into(),
                    owners: Vec::new(),
                },
                idle(),
                Ignore,
            ),
            (
                "find enter",
                find(),
                Event::Chord {
                    chord: enter(),
                    spec: "enter".into(),
                    owners: Vec::new(),
                },
                idle(),
                Act::Find(enter()),
            ),
            ("edit chord", edit(), chord(&["paste"]), edit(), Ignore),
            (
                "add key chord",
                add_key(),
                chord(&["paste"]),
                add_key(),
                Ignore,
            ),
            (
                "import chord",
                import(),
                chord(&["paste"]),
                import(),
                Ignore,
            ),
            (
                "choice chord",
                choice(),
                chord(&["paste"]),
                choice(),
                Ignore,
            ),
            (
                "colour chord",
                colour(GREY),
                chord(&["paste"]),
                colour(GREY),
                Ignore,
            ),
            (
                "bezier chord",
                bezier(),
                chord(&["paste"]),
                bezier(),
                Ignore,
            ),
            (
                "scrub chord",
                scrub(false),
                chord(&["paste"]),
                scrub(false),
                Ignore,
            ),
            (
                "scrubbed chord",
                scrub(true),
                chord(&["paste"]),
                scrub(true),
                Ignore,
            ),
            (
                "record chord another owns",
                record(false),
                chord(&["paste"]),
                record(true),
                Take,
            ),
            (
                "record chord nobody owns",
                record(false),
                chord(&[]),
                idle(),
                bind(),
            ),
            (
                "record chord it owns already",
                record(false),
                chord(&["copy"]),
                idle(),
                bind(),
            ),
            (
                "record chord it and another own",
                record(false),
                chord(&["copy", "paste"]),
                record(true),
                Take,
            ),
            (
                "clash chord",
                record(true),
                chord(&[]),
                record(true),
                Ignore,
            ),
            (
                "find chord",
                find(),
                chord(&["paste"]),
                idle(),
                Act::Find(v()),
            ),
            // Focus left the pane: nothing waits for a chord any more.
            ("idle blur", idle(), Event::Blur, idle(), Ignore),
            ("edit blur", edit(), Event::Blur, edit(), Ignore),
            ("add key blur", add_key(), Event::Blur, add_key(), Ignore),
            ("import blur", import(), Event::Blur, import(), Ignore),
            ("choice blur", choice(), Event::Blur, choice(), Ignore),
            (
                "colour blur",
                colour(GREY),
                Event::Blur,
                colour(GREY),
                Ignore,
            ),
            ("bezier blur", bezier(), Event::Blur, bezier(), Ignore),
            (
                "scrub blur",
                scrub(false),
                Event::Blur,
                scrub(false),
                Ignore,
            ),
            (
                "scrubbed blur",
                scrub(true),
                Event::Blur,
                scrub(true),
                Ignore,
            ),
            ("record blur", record(false), Event::Blur, idle(), Redraw),
            ("clash blur", record(true), Event::Blur, idle(), Redraw),
            ("find blur", find(), Event::Blur, idle(), Redraw),
            // The pointer moving with the button held: only a scrub cares.
            ("idle move", idle(), far(true), idle(), Ignore),
            ("edit move", edit(), far(true), edit(), Ignore),
            ("add key move", add_key(), far(true), add_key(), Ignore),
            ("import move", import(), far(true), import(), Ignore),
            ("choice move", choice(), far(true), choice(), Ignore),
            ("colour move", colour(GREY), far(true), colour(GREY), Ignore),
            ("bezier move", bezier(), far(true), bezier(), Ignore),
            (
                "scrub moves past the slop",
                scrub(false),
                far(true),
                scrub(true),
                scrubbed(),
            ),
            (
                "scrub stays inside the slop",
                scrub(false),
                near(),
                scrub(false),
                Ignore,
            ),
            (
                "scrubbed moves",
                scrub(true),
                far(true),
                scrub(true),
                scrubbed(),
            ),
            (
                "scrubbed moves inside the slop",
                scrub(true),
                near(),
                scrub(true),
                Act::Scrub {
                    path: "themes/1/size".into(),
                    was: 1.,
                    dx: 2.,
                },
            ),
            (
                "record move",
                record(false),
                far(true),
                record(false),
                Ignore,
            ),
            ("clash move", record(true), far(true), record(true), Ignore),
            ("find move", find(), far(true), find(), Ignore),
            // The pointer moving with the button up: a scrub whose release went elsewhere ends.
            ("idle move released", idle(), far(false), idle(), Ignore),
            ("edit move released", edit(), far(false), edit(), Ignore),
            (
                "add key move released",
                add_key(),
                far(false),
                add_key(),
                Ignore,
            ),
            (
                "import move released",
                import(),
                far(false),
                import(),
                Ignore,
            ),
            (
                "choice move released",
                choice(),
                far(false),
                choice(),
                Ignore,
            ),
            (
                "colour move released",
                colour(GREY),
                far(false),
                colour(GREY),
                Ignore,
            ),
            (
                "bezier move released",
                bezier(),
                far(false),
                bezier(),
                Ignore,
            ),
            (
                "scrub released elsewhere",
                scrub(false),
                far(false),
                idle(),
                Redraw,
            ),
            (
                "scrubbed released elsewhere",
                scrub(true),
                far(false),
                idle(),
                Redraw,
            ),
            (
                "record move released",
                record(false),
                far(false),
                record(false),
                Ignore,
            ),
            (
                "clash move released",
                record(true),
                far(false),
                record(true),
                Ignore,
            ),
            ("find move released", find(), far(false), find(), Ignore),
            // The button up over the pane: a press that never moved types the number.
            ("idle up", idle(), Event::Up, idle(), Ignore),
            ("edit up", edit(), Event::Up, edit(), Ignore),
            ("add key up", add_key(), Event::Up, add_key(), Ignore),
            ("import up", import(), Event::Up, import(), Ignore),
            ("choice up", choice(), Event::Up, choice(), Ignore),
            ("colour up", colour(GREY), Event::Up, colour(GREY), Ignore),
            ("bezier up", bezier(), Event::Up, bezier(), Ignore),
            (
                "scrub up types",
                scrub(false),
                Event::Up,
                idle(),
                Act::Type("themes/1/size".into()),
            ),
            ("scrubbed up", scrub(true), Event::Up, idle(), Redraw),
            ("record up", record(false), Event::Up, record(false), Ignore),
            ("clash up", record(true), Event::Up, record(true), Ignore),
            ("find up", find(), Event::Up, find(), Ignore),
            // What it points into changed shape: let go.
            ("idle changed", idle(), inside(), idle(), Ignore),
            ("edit changed", edit(), inside(), idle(), Redraw),
            ("add key changed", add_key(), inside(), idle(), Redraw),
            ("import changed", import(), inside(), import(), Ignore),
            ("choice changed", choice(), inside(), idle(), Redraw),
            ("colour changed", colour(GREY), inside(), idle(), Redraw),
            ("bezier changed", bezier(), inside(), idle(), Redraw),
            ("scrub changed", scrub(false), inside(), idle(), Redraw),
            ("scrubbed changed", scrub(true), inside(), idle(), Redraw),
            (
                "record changed",
                record(false),
                Event::Changed("ui/keys/copy".into()),
                idle(),
                Redraw,
            ),
            (
                "clash changed",
                record(true),
                Event::Changed("ui/keys".into()),
                idle(),
                Redraw,
            ),
            ("find changed", find(), inside(), find(), Ignore),
            // Something else changed shape: keep going.
            ("edit changed elsewhere", edit(), outside(), edit(), Ignore),
            (
                "add key changed elsewhere",
                add_key(),
                outside(),
                add_key(),
                Ignore,
            ),
            (
                "choice changed elsewhere",
                choice(),
                outside(),
                choice(),
                Ignore,
            ),
            (
                "colour changed elsewhere",
                colour(GREY),
                outside(),
                colour(GREY),
                Ignore,
            ),
            (
                "bezier changed elsewhere",
                bezier(),
                outside(),
                bezier(),
                Ignore,
            ),
            (
                "scrub changed elsewhere",
                scrub(false),
                outside(),
                scrub(false),
                Ignore,
            ),
            (
                "scrubbed changed elsewhere",
                scrub(true),
                outside(),
                scrub(true),
                Ignore,
            ),
            (
                "record changed elsewhere",
                record(false),
                Event::Changed("ui/keys/paste".into()),
                record(false),
                Ignore,
            ),
            (
                "edit changed beside",
                edit(),
                Event::Changed("themes/10".into()),
                edit(),
                Ignore,
            ),
            // The picker's knobs: only an open picker has them.
            ("idle hsv", idle(), hsv(), idle(), Ignore),
            ("edit hsv", edit(), hsv(), edit(), Ignore),
            ("add key hsv", add_key(), hsv(), add_key(), Ignore),
            ("import hsv", import(), hsv(), import(), Ignore),
            ("choice hsv", choice(), hsv(), choice(), Ignore),
            (
                "colour hsv",
                colour(GREY),
                hsv(),
                colour([200., 0.5, 0.5]),
                Redraw,
            ),
            ("bezier hsv", bezier(), hsv(), bezier(), Ignore),
            ("scrub hsv", scrub(false), hsv(), scrub(false), Ignore),
            ("scrubbed hsv", scrub(true), hsv(), scrub(true), Ignore),
            ("record hsv", record(false), hsv(), record(false), Ignore),
            ("clash hsv", record(true), hsv(), record(true), Ignore),
            ("find hsv", find(), hsv(), find(), Ignore),
            // A slider held, a minus or plus held, and the one question.
            ("slide open", slide(), Event::Open(edit()), edit(), Redraw),
            ("slide done", slide(), Event::Done, idle(), Redraw),
            ("slide escape", slide(), Event::Escape, idle(), Take),
            ("slide modifier", slide(), Event::Modifier, slide(), Ignore),
            ("slide chord", slide(), chord(&["paste"]), slide(), Ignore),
            ("slide blur", slide(), Event::Blur, slide(), Ignore),
            ("slide hsv", slide(), hsv(), slide(), Ignore),
            (
                "slide changed elsewhere",
                slide(),
                outside(),
                slide(),
                Ignore,
            ),
            ("slide changed", slide(), inside(), idle(), Redraw),
            ("slide up", slide(), Event::Up, idle(), Redraw),
            ("slide move released", slide(), far(false), idle(), Redraw),
            ("hold open", hold(), Event::Open(edit()), edit(), Redraw),
            ("hold done", hold(), Event::Done, idle(), Redraw),
            ("hold escape", hold(), Event::Escape, idle(), Take),
            ("hold modifier", hold(), Event::Modifier, hold(), Ignore),
            ("hold chord", hold(), chord(&["paste"]), hold(), Ignore),
            ("hold blur", hold(), Event::Blur, hold(), Ignore),
            ("hold hsv", hold(), hsv(), hold(), Ignore),
            ("hold changed elsewhere", hold(), outside(), hold(), Ignore),
            ("hold changed", hold(), inside(), idle(), Redraw),
            ("hold up", hold(), Event::Up, idle(), Redraw),
            ("hold move released", hold(), far(false), idle(), Redraw),
            ("reset open", reset(), Event::Open(edit()), edit(), Redraw),
            ("reset done", reset(), Event::Done, idle(), Redraw),
            ("reset escape", reset(), Event::Escape, idle(), Take),
            ("reset modifier", reset(), Event::Modifier, reset(), Ignore),
            ("reset chord", reset(), chord(&["paste"]), reset(), Ignore),
            ("reset blur", reset(), Event::Blur, reset(), Ignore),
            ("reset hsv", reset(), hsv(), reset(), Ignore),
            (
                "reset changed elsewhere",
                reset(),
                outside(),
                reset(),
                Ignore,
            ),
            ("reset changed", reset(), inside(), reset(), Ignore),
            ("reset up", reset(), Event::Up, reset(), Ignore),
            ("reset move released", reset(), far(false), reset(), Ignore),
            ("slide move", slide(), far(true), slide(), slid(0.25)),
            (
                "slide move before the track",
                slide(),
                near(),
                slide(),
                slid(0.),
            ),
            (
                "slide move past the track",
                slide(),
                Event::Move {
                    x: 900.,
                    left: true,
                },
                slide(),
                slid(1.),
            ),
            ("hold move", hold(), far(true), hold(), Ignore),
            ("reset move", reset(), far(true), reset(), Ignore),
            // The beat: only a held button has one.
            (
                "hold beat",
                hold(),
                Event::Beat,
                hold(),
                Act::Step {
                    path: "themes/1/size".into(),
                    by: -1.,
                },
            ),
            ("idle beat", idle(), Event::Beat, idle(), Ignore),
            ("edit beat", edit(), Event::Beat, edit(), Ignore),
            ("add key beat", add_key(), Event::Beat, add_key(), Ignore),
            ("import beat", import(), Event::Beat, import(), Ignore),
            ("choice beat", choice(), Event::Beat, choice(), Ignore),
            (
                "colour beat",
                colour(GREY),
                Event::Beat,
                colour(GREY),
                Ignore,
            ),
            ("bezier beat", bezier(), Event::Beat, bezier(), Ignore),
            (
                "scrub beat",
                scrub(false),
                Event::Beat,
                scrub(false),
                Ignore,
            ),
            (
                "scrubbed beat",
                scrub(true),
                Event::Beat,
                scrub(true),
                Ignore,
            ),
            (
                "record beat",
                record(false),
                Event::Beat,
                record(false),
                Ignore,
            ),
            (
                "clash beat",
                record(true),
                Event::Beat,
                record(true),
                Ignore,
            ),
            ("find beat", find(), Event::Beat, find(), Ignore),
            ("slide beat", slide(), Event::Beat, slide(), Ignore),
            ("reset beat", reset(), Event::Beat, reset(), Ignore),
            // Walking the focus: an open menu moves its choice, the question its answer, a chord awaited is let go.
            (
                "idle walk",
                idle(),
                walk(false),
                idle(),
                Act::Walk { back: false },
            ),
            (
                "edit walk",
                edit(),
                walk(false),
                edit(),
                Act::Walk { back: false },
            ),
            (
                "add key walk",
                add_key(),
                walk(false),
                add_key(),
                Act::Walk { back: false },
            ),
            (
                "import walk",
                import(),
                walk(false),
                import(),
                Act::Walk { back: false },
            ),
            (
                "choice walk",
                choice(),
                walk(true),
                choice(),
                Act::Choose {
                    path: "themes/1/name".into(),
                    back: true,
                },
            ),
            (
                "colour walk",
                colour(GREY),
                walk(false),
                colour(GREY),
                Act::Walk { back: false },
            ),
            (
                "bezier walk",
                bezier(),
                walk(false),
                bezier(),
                Act::Walk { back: false },
            ),
            (
                "scrub walk",
                scrub(false),
                walk(false),
                scrub(false),
                Act::Walk { back: false },
            ),
            (
                "scrubbed walk",
                scrub(true),
                walk(false),
                scrub(true),
                Act::Walk { back: false },
            ),
            (
                "record walk",
                record(false),
                walk(false),
                idle(),
                Act::Walk { back: false },
            ),
            (
                "clash walk",
                record(true),
                walk(false),
                idle(),
                Act::Walk { back: false },
            ),
            (
                "find walk",
                find(),
                walk(false),
                idle(),
                Act::Walk { back: false },
            ),
            (
                "slide walk",
                slide(),
                walk(false),
                slide(),
                Act::Walk { back: false },
            ),
            ("reset walk", reset(), walk(false), reset(), Act::Other),
            (
                "hold walk",
                hold(),
                walk(false),
                hold(),
                Act::Walk { back: false },
            ),
            // Its keys with the focus on the pane itself; a chord awaited takes them as any other.
            (
                "idle tab",
                idle(),
                plain("tab", false),
                idle(),
                Act::Walk { back: false },
            ),
            (
                "idle shift tab",
                idle(),
                plain("tab", true),
                idle(),
                Act::Walk { back: true },
            ),
            (
                "idle down",
                idle(),
                plain("down", false),
                idle(),
                Act::Walk { back: false },
            ),
            (
                "idle up arrow",
                idle(),
                plain("up", false),
                idle(),
                Act::Walk { back: true },
            ),
            ("idle shift up", idle(), plain("up", true), idle(), Ignore),
            (
                "choice down",
                choice(),
                plain("down", false),
                choice(),
                Act::Choose {
                    path: "themes/1/name".into(),
                    back: false,
                },
            ),
            (
                "reset tab",
                reset(),
                plain("tab", false),
                reset(),
                Act::Other,
            ),
            (
                "clash tab",
                record(true),
                plain("tab", false),
                idle(),
                Act::Walk { back: false },
            ),
            (
                "record tab",
                record(false),
                plain("tab", false),
                idle(),
                Act::Bind {
                    action: "copy".into(),
                    index: 1,
                    spec: "tab".into(),
                },
            ),
        ];
        for (name, mode, ev, want, act) in table {
            assert_eq!(mode.next(ev), (want, act), "{name}");
        }
    }
}
