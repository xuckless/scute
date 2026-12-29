//! The one thing the pane is in the middle of: every (mode, event) and what it asks the pane to do.

use super::{SHORTCUTS, Typing};
use scute_config::Chord;
use scute_config::walk::join;

/// The one thing the pane is in the middle of, with what belongs to it. `T` is what a field being typed in carries
/// (`Typing`); the tests carry `()`. Every change goes through `Mode::next`.
#[derive(Debug, PartialEq)]
pub(super) enum Mode<T = Typing> {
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
    /// Waiting for a chord to find what it does.
    FindKey,
}

/// What can happen to the mode.
#[derive(Debug, PartialEq)]
pub(super) enum Event<T = Typing> {
    /// Something was pressed that starts a mode.
    Open(Mode<T>),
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
}

/// Enter on its own: the welcome's Next.
fn enter() -> Chord {
    Chord {
        key: "enter".into(),
        ..Chord::default()
    }
}

/// How far the pointer goes before a press on a number is a drag, logical px.
const SCRUB_SLOP: f32 = 3.;

/// Whether `path` is `root` or inside it.
pub(super) fn under(path: &str, root: &str) -> bool {
    path.strip_prefix(root)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

impl<T> Mode<T> {
    /// Whether the mode points into `root`, so a change of its shape leaves the mode pointing at the wrong thing.
    fn inside(&self, root: &str) -> bool {
        match self {
            Mode::Edit { path, .. }
            | Mode::AddKey { path, .. }
            | Mode::Colour { path, .. }
            | Mode::Scrub { path, .. }
            | Mode::Choice(path)
            | Mode::Bezier(path) => under(path, root),
            Mode::Record { action, .. } => under(&join(SHORTCUTS, action), root),
            Mode::Idle | Mode::Import(_) | Mode::FindKey => false,
        }
    }

    /// Every (mode, event) is written out here; add behaviour as a mode, an event or a row, never as a check around
    /// a call to `go`.
    pub(super) fn next(self, ev: Event<T>) -> (Mode<T>, Act) {
        use Mode as M;
        match ev {
            Event::Open(mode) => (mode, Act::Redraw),
            Event::Done => (M::Idle, Act::Redraw),
            Event::Escape => match self {
                M::Idle => (M::Idle, Act::Close),
                M::Edit { .. }
                | M::AddKey { .. }
                | M::Import(_)
                | M::Choice(_)
                | M::Colour { .. }
                | M::Bezier(_)
                | M::Scrub { .. }
                | M::Record { .. }
                | M::FindKey => (M::Idle, Act::Take),
            },
            // Nothing reaches the app's shortcuts while a chord is being taken.
            Event::Modifier => match self {
                m @ (M::Record { clash: None, .. } | M::FindKey) => (m, Act::Take),
                m @ (M::Idle
                | M::Edit { .. }
                | M::AddKey { .. }
                | M::Import(_)
                | M::Choice(_)
                | M::Colour { .. }
                | M::Bezier(_)
                | M::Scrub { .. }
                | M::Record { clash: Some(_), .. }) => (m, Act::Ignore),
            },
            Event::Chord {
                chord,
                spec,
                owners,
            } => match self {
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
                m @ (M::Idle
                | M::Edit { .. }
                | M::AddKey { .. }
                | M::Import(_)
                | M::Choice(_)
                | M::Colour { .. }
                | M::Bezier(_)
                | M::Scrub { .. }
                | M::Record { clash: Some(_), .. }) => (m, Act::Ignore),
            },
            // Waiting for a chord needs the pane's focus: keys typed elsewhere are not a chord.
            Event::Blur => match self {
                M::Record { .. } | M::FindKey => (M::Idle, Act::Redraw),
                m @ (M::Idle
                | M::Edit { .. }
                | M::AddKey { .. }
                | M::Import(_)
                | M::Choice(_)
                | M::Colour { .. }
                | M::Bezier(_)
                | M::Scrub { .. }) => (m, Act::Ignore),
            },
            Event::Move { x, left } => match self {
                // The button came up somewhere the pane didn't hear it: the drag is over.
                M::Scrub { .. } if !left => (M::Idle, Act::Redraw),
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
                | M::Choice(_)
                | M::Colour { .. }
                | M::Bezier(_)
                | M::Record { .. }
                | M::FindKey) => (m, Act::Ignore),
            },
            Event::Up => match self {
                // A press that never moved is a press to type it.
                M::Scrub {
                    path, moved: false, ..
                } => (M::Idle, Act::Type(path)),
                M::Scrub { moved: true, .. } => (M::Idle, Act::Redraw),
                m @ (M::Idle
                | M::Edit { .. }
                | M::AddKey { .. }
                | M::Import(_)
                | M::Choice(_)
                | M::Colour { .. }
                | M::Bezier(_)
                | M::Record { .. }
                | M::FindKey) => (m, Act::Ignore),
            },
            Event::Changed(root) => match self.inside(&root) {
                true => (M::Idle, Act::Redraw),
                false => (self, Act::Ignore),
            },
            Event::Hsv(hsv) => match self {
                M::Colour { path, typing, .. } => (M::Colour { path, hsv, typing }, Act::Redraw),
                m @ (M::Idle
                | M::Edit { .. }
                | M::AddKey { .. }
                | M::Import(_)
                | M::Choice(_)
                | M::Bezier(_)
                | M::Scrub { .. }
                | M::Record { .. }
                | M::FindKey) => (m, Act::Ignore),
            },
        }
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    type M = Mode<()>;
    type E = Event<()>;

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
        ];
        for (name, mode, ev, want, act) in table {
            assert_eq!(mode.next(ev), (want, act), "{name}");
        }
    }

    #[test]
    fn paths_under_a_root() {
        let table = [
            ("itself", "themes/1", "themes/1", true),
            ("a child", "themes/1/ink", "themes/1", true),
            (
                "a sibling with the same start",
                "themes/10",
                "themes/1",
                false,
            ),
            ("the parent", "themes", "themes/1", false),
            ("elsewhere", "ui/grid", "themes", false),
        ];
        for (name, path, root, want) in table {
            assert_eq!(under(path, root), want, "{name}");
        }
    }
}
