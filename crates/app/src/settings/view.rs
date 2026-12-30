//! What the pane shows, and every way that changes.

use scute_config::Chord;

/// What the pane shows: one page (by its id in `settings.json` `rail`), a search across all of them, the actions bound to a chord, or a step of the
/// welcome (by its id in `settings.json` `welcome`). Searching and finding remember the page to come back to
/// (`back`). Every change goes through `View::next`.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum View {
    Page(String),
    Search { query: String, back: String },
    Found { chord: Chord, back: String },
    Welcome(String),
}

/// What can happen to the view.
#[derive(Debug, PartialEq)]
pub(super) enum Go {
    /// A page picked (the rail, the window, a shortcut).
    Show(String),
    /// The search's words, as typed.
    Type(String),
    /// A chord pressed to find what it does.
    Find(Chord),
    /// The welcome, from its first step.
    Begin,
    /// The welcome's Next (or Enter), and its Back.
    Next,
    Back,
    /// A step of the welcome picked by its id.
    Step(String),
}

/// Where a change of view leaves the pane: on a view, or closed (the welcome is over).
#[derive(Debug, PartialEq)]
pub(super) enum Turn {
    To(View),
    Close,
}

/// What the window asks the pane to show.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Open<'a> {
    /// Whatever it shows; a new pane starts on the first page.
    Any,
    Page(&'a str),
    Welcome,
    /// What is newer than this news; all of it after "".
    News(&'a str),
}

impl Open<'_> {
    /// The change of view that shows it; `None`: the view as it is.
    pub(super) fn go(self) -> Option<Go> {
        match self {
            Open::Any => None,
            Open::Page(at) => Some(Go::Show(at.to_owned())),
            Open::Welcome | Open::News(_) => Some(Go::Begin),
        }
    }
}

impl View {
    /// Every (view, event) is written out here; add behaviour as a view, an event or a row. `steps` are the
    /// welcome's step ids in order.
    pub(super) fn next(self, go: Go, steps: &[String]) -> Turn {
        let at = |id: &str| steps.iter().position(|s| s == id);
        let to = Turn::To;
        match (self, go) {
            (
                View::Page(_) | View::Search { .. } | View::Found { .. } | View::Welcome(_),
                Go::Show(page),
            ) => to(View::Page(page)),
            (View::Page(back), Go::Type(q)) if q.trim().is_empty() => to(View::Page(back)),
            (View::Page(back), Go::Type(query)) => to(View::Search { query, back }),
            (View::Search { back, .. }, Go::Type(q)) if q.trim().is_empty() => to(View::Page(back)),
            (View::Search { back, .. }, Go::Type(query)) => to(View::Search { query, back }),
            // Finding empties the search; that emptying is no reason to leave.
            (found @ View::Found { .. }, Go::Type(q)) if q.trim().is_empty() => to(found),
            (View::Found { back, .. }, Go::Type(query)) => to(View::Search { query, back }),
            (
                View::Page(back) | View::Search { back, .. } | View::Found { back, .. },
                Go::Find(chord),
            ) => to(View::Found { chord, back }),
            // The welcome has no search: typing and finding leave it where it is.
            (welcome @ View::Welcome(_), Go::Type(_) | Go::Find(_)) => to(welcome),
            (
                view
                @ (View::Page(_) | View::Search { .. } | View::Found { .. } | View::Welcome(_)),
                Go::Begin,
            ) => to(steps.first().cloned().map_or(view, View::Welcome)),
            // Next and Back mean nothing outside the welcome (Enter goes on to the program).
            (
                view @ (View::Page(_) | View::Search { .. } | View::Found { .. }),
                Go::Next | Go::Back,
            ) => to(view),
            // Next on the last step ends the welcome.
            (View::Welcome(id), Go::Next) => match at(&id).map(|i| steps.get(i + 1)) {
                Some(Some(after)) => to(View::Welcome(after.clone())),
                Some(None) => Turn::Close,
                None => to(View::Welcome(id)),
            },
            // Back on the first step stays there.
            (View::Welcome(id), Go::Back) => {
                match at(&id)
                    .and_then(|i| i.checked_sub(1))
                    .and_then(|i| steps.get(i))
                {
                    Some(before) => to(View::Welcome(before.clone())),
                    None => to(View::Welcome(id)),
                }
            }
            // A step picked goes to it, from the welcome or from anywhere; an id that is no step changes nothing.
            (
                view
                @ (View::Page(_) | View::Search { .. } | View::Found { .. } | View::Welcome(_)),
                Go::Step(id),
            ) => match at(&id) {
                Some(_) => to(View::Welcome(id)),
                None => to(view),
            },
        }
    }

    /// The page the view comes from; the welcome comes from none.
    pub(super) fn back(&self) -> Option<&str> {
        match self {
            View::Page(s) | View::Search { back: s, .. } | View::Found { back: s, .. } => Some(s),
            View::Welcome(_) => None,
        }
    }

    /// The search's words, as the search field should hold them.
    pub(super) fn query(&self) -> &str {
        match self {
            View::Search { query, .. } => query,
            View::Page(_) | View::Found { .. } | View::Welcome(_) => "",
        }
    }

    /// Whether it already shows what `open` asks for: asking again shuts the pane.
    pub(super) fn shows(&self, open: Open) -> bool {
        match (open, self) {
            (Open::Any, _) => true,
            (Open::Page(at), view) => view.back() == Some(at),
            (Open::Welcome | Open::News(_), View::Welcome(_)) => true,
            (
                Open::Welcome | Open::News(_),
                View::Page(_) | View::Search { .. } | View::Found { .. },
            ) => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::mode::tests::v;
    use super::*;

    #[test]
    fn view_transitions() {
        let page = |s: &str| View::Page(s.into());
        let search = |q: &str, back: &str| View::Search {
            query: q.into(),
            back: back.into(),
        };
        let found = |back: &str| View::Found {
            chord: v(),
            back: back.into(),
        };
        let welcome = |id: &str| View::Welcome(id.into());
        let typed = |q: &str| Go::Type(q.into());
        let step = |id: &str| Go::Step(id.into());
        let to = Turn::To;
        let steps: Vec<String> = ["hello", "looks", "safety"].map(String::from).into();
        // One row per (view, event): (name, view, event, the welcome's steps, where it leaves the pane).
        let table = [
            (
                "page shows another",
                page("ui"),
                Go::Show("themes".into()),
                &steps[..],
                to(page("themes")),
            ),
            (
                "page shows itself",
                page("ui"),
                Go::Show("ui".into()),
                &steps,
                to(page("ui")),
            ),
            (
                "search shows a page",
                search("font", "ui"),
                Go::Show("themes".into()),
                &steps,
                to(page("themes")),
            ),
            (
                "found shows a page",
                found("ui"),
                Go::Show("themes".into()),
                &steps,
                to(page("themes")),
            ),
            (
                "welcome shows a page",
                welcome("looks"),
                Go::Show("choices".into()),
                &steps,
                to(page("choices")),
            ),
            (
                "page typed into",
                page("ui"),
                typed("font"),
                &steps,
                to(search("font", "ui")),
            ),
            (
                "page typed blank",
                page("ui"),
                typed("  "),
                &steps,
                to(page("ui")),
            ),
            (
                "page typed empty",
                page("ui"),
                typed(""),
                &steps,
                to(page("ui")),
            ),
            (
                "search typed more",
                search("fo", "ui"),
                typed("font"),
                &steps,
                to(search("font", "ui")),
            ),
            (
                "search emptied",
                search("font", "ui"),
                typed(""),
                &steps,
                to(page("ui")),
            ),
            (
                "search blanked",
                search("font", "ui"),
                typed(" "),
                &steps,
                to(page("ui")),
            ),
            (
                "found typed into",
                found("ui"),
                typed("copy"),
                &steps,
                to(search("copy", "ui")),
            ),
            (
                "found emptied",
                found("ui"),
                typed(""),
                &steps,
                to(found("ui")),
            ),
            (
                "welcome typed into stays",
                welcome("looks"),
                typed("font"),
                &steps,
                to(welcome("looks")),
            ),
            (
                "welcome typed empty stays",
                welcome("looks"),
                typed(""),
                &steps,
                to(welcome("looks")),
            ),
            (
                "page finds",
                page("ui"),
                Go::Find(v()),
                &steps,
                to(found("ui")),
            ),
            (
                "search finds",
                search("font", "themes"),
                Go::Find(v()),
                &steps,
                to(found("themes")),
            ),
            (
                "found finds again",
                found("ui"),
                Go::Find(v()),
                &steps,
                to(found("ui")),
            ),
            (
                "welcome finds nothing",
                welcome("safety"),
                Go::Find(v()),
                &steps,
                to(welcome("safety")),
            ),
            (
                "page begins the welcome",
                page("ui"),
                Go::Begin,
                &steps,
                to(welcome("hello")),
            ),
            (
                "search begins the welcome",
                search("font", "ui"),
                Go::Begin,
                &steps,
                to(welcome("hello")),
            ),
            (
                "found begins the welcome",
                found("ui"),
                Go::Begin,
                &steps,
                to(welcome("hello")),
            ),
            (
                "welcome begins again",
                welcome("safety"),
                Go::Begin,
                &steps,
                to(welcome("hello")),
            ),
            (
                "no steps, no welcome",
                page("ui"),
                Go::Begin,
                &[],
                to(page("ui")),
            ),
            (
                "page next stays",
                page("ui"),
                Go::Next,
                &steps,
                to(page("ui")),
            ),
            (
                "search next stays",
                search("font", "ui"),
                Go::Next,
                &steps,
                to(search("font", "ui")),
            ),
            (
                "found next stays",
                found("ui"),
                Go::Next,
                &steps,
                to(found("ui")),
            ),
            (
                "page back stays",
                page("ui"),
                Go::Back,
                &steps,
                to(page("ui")),
            ),
            (
                "search back stays",
                search("font", "ui"),
                Go::Back,
                &steps,
                to(search("font", "ui")),
            ),
            (
                "found back stays",
                found("ui"),
                Go::Back,
                &steps,
                to(found("ui")),
            ),
            (
                "first step next",
                welcome("hello"),
                Go::Next,
                &steps,
                to(welcome("looks")),
            ),
            (
                "middle step next",
                welcome("looks"),
                Go::Next,
                &steps,
                to(welcome("safety")),
            ),
            (
                "last step next ends the welcome",
                welcome("safety"),
                Go::Next,
                &steps,
                Turn::Close,
            ),
            (
                "unknown step next stays",
                welcome("gone"),
                Go::Next,
                &steps,
                to(welcome("gone")),
            ),
            (
                "first step back stays",
                welcome("hello"),
                Go::Back,
                &steps,
                to(welcome("hello")),
            ),
            (
                "middle step back",
                welcome("looks"),
                Go::Back,
                &steps,
                to(welcome("hello")),
            ),
            (
                "last step back",
                welcome("safety"),
                Go::Back,
                &steps,
                to(welcome("looks")),
            ),
            (
                "unknown step back stays",
                welcome("gone"),
                Go::Back,
                &steps,
                to(welcome("gone")),
            ),
            (
                "welcome picks a step",
                welcome("hello"),
                step("safety"),
                &steps,
                to(welcome("safety")),
            ),
            (
                "welcome picks itself",
                welcome("looks"),
                step("looks"),
                &steps,
                to(welcome("looks")),
            ),
            (
                "welcome picks no step",
                welcome("looks"),
                step("gone"),
                &steps,
                to(welcome("looks")),
            ),
            (
                "page picks a step",
                page("ui"),
                step("looks"),
                &steps,
                to(welcome("looks")),
            ),
            (
                "search picks a step",
                search("font", "ui"),
                step("looks"),
                &steps,
                to(welcome("looks")),
            ),
            (
                "found picks a step",
                found("ui"),
                step("looks"),
                &steps,
                to(welcome("looks")),
            ),
            (
                "page picks no step",
                page("ui"),
                step("gone"),
                &steps,
                to(page("ui")),
            ),
        ];
        for (name, view, go, steps, want) in table {
            assert_eq!(view.next(go, steps), want, "{name}");
        }
    }

    #[test]
    fn what_the_pane_already_shows() {
        let welcome = View::Welcome("looks".into());
        let page = View::Page("ui".into());
        let search = View::Search {
            query: "font".into(),
            back: "ui".into(),
        };
        let found = View::Found {
            chord: v(),
            back: "ui/keys".into(),
        };
        // (name, view, what is asked, whether it already shows it: asking again shuts the pane).
        let table = [
            ("anything shuts a page", &page, Open::Any, true),
            ("anything shuts the welcome", &welcome, Open::Any, true),
            ("its page", &page, Open::Page("ui"), true),
            ("another page", &page, Open::Page("themes"), false),
            ("a search's page", &search, Open::Page("ui"), true),
            ("a find's page", &found, Open::Page("ui/keys"), true),
            ("a page over the welcome", &welcome, Open::Page("ui"), false),
            ("the welcome over a page", &page, Open::Welcome, false),
            ("the welcome over a search", &search, Open::Welcome, false),
            ("the welcome over a find", &found, Open::Welcome, false),
            ("the welcome again", &welcome, Open::Welcome, true),
        ];
        for (name, view, open, want) in table {
            assert_eq!(view.shows(open), want, "{name}");
        }
    }
}
