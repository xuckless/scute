//! Rex in one click: the rows that fetch it from its own source, say how far that is and whether it is here. One
//! piece for the settings and the welcome.

use super::named;
use crate::controls::{self, Dress};
use crate::live;
use crate::look::{Look, hsla};
use parallax::gpui::{
    AnyElement, AnyView, App, BorrowAppContext as _, Global, IntoElement, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, div,
};
use scute_config::{RexHow, RexSource};
use scute_kit::rex::{self, Found};
use std::path::PathBuf;
use std::time::Duration;

/// Where Rex stands; one for the whole app. Every change goes through `Rex::next`.
#[derive(Clone, Debug, Default, PartialEq)]
enum Rex {
    /// Not asked yet.
    #[default]
    Unlooked,
    Looking,
    Missing,
    /// Downloading, with the percent once the server says how much there is.
    Fetching(Option<u8>),
    /// Its script runs.
    Installing,
    /// Its installer is open, for the person to finish.
    Waiting,
    There(Found),
    Failed(String),
}

/// What happens to it.
#[derive(Clone, Debug, PartialEq)]
enum Event {
    Look,
    Looked(Option<Found>),
    Install,
    Progress(u8),
    Fetched(RexHow, PathBuf),
    Ran,
    Failed(String),
}

/// What a change asks for, beside the new state.
#[derive(Debug, PartialEq)]
enum Step {
    Nothing,
    Look,
    Fetch,
    Run(PathBuf),
    /// Hand the file to the system, then look until Rex is there.
    Open(PathBuf),
    /// Rex has just come: start its server, so new shells are Rex's without a restart.
    Start,
}

impl Rex {
    /// Every (state, event) is written out here. `nothing` is why an install that leaves no Rex failed.
    fn next(self, ev: Event, nothing: &str) -> (Rex, Step) {
        use Event as E;
        use Rex as R;
        match (self, ev) {
            (R::Unlooked, E::Look) => (R::Looking, Step::Look),
            // Asked again where an answer stands: what is there may have changed.
            (s @ (R::Missing | R::There(_)), E::Look) => (s, Step::Look),
            (
                s @ (R::Looking | R::Fetching(_) | R::Installing | R::Waiting | R::Failed(_)),
                E::Look,
            ) => (s, Step::Nothing),
            (R::Looking | R::Missing | R::There(_) | R::Failed(_), E::Looked(Some(found))) => {
                (R::There(found), Step::Nothing)
            }
            (R::Installing | R::Waiting, E::Looked(Some(found))) => (R::There(found), Step::Start),
            (R::Looking | R::Missing | R::There(_), E::Looked(None)) => (R::Missing, Step::Nothing),
            (R::Installing, E::Looked(None)) => (R::Failed(nothing.to_owned()), Step::Nothing),
            (s @ (R::Waiting | R::Failed(_)), E::Looked(None)) => (s, Step::Nothing),
            // A look that was on its way when the download began says nothing about it.
            (s @ (R::Unlooked | R::Fetching(_)), E::Looked(_)) => (s, Step::Nothing),
            // `Waiting` can be left this way when the installer was closed unfinished.
            (R::Missing | R::Waiting | R::Failed(_), E::Install) => {
                (R::Fetching(None), Step::Fetch)
            }
            (
                s @ (R::Unlooked | R::Looking | R::Fetching(_) | R::Installing | R::There(_)),
                E::Install,
            ) => (s, Step::Nothing),
            (R::Fetching(_), E::Progress(p)) => (R::Fetching(Some(p)), Step::Nothing),
            (R::Fetching(_), E::Fetched(RexHow::Script, file)) => (R::Installing, Step::Run(file)),
            (R::Fetching(_), E::Fetched(RexHow::Open, file)) => (R::Waiting, Step::Open(file)),
            (R::Installing, E::Ran) => (R::Installing, Step::Look),
            (R::Fetching(_) | R::Installing, E::Failed(why)) => (R::Failed(why), Step::Nothing),
            (
                s @ (R::Unlooked
                | R::Looking
                | R::Missing
                | R::Waiting
                | R::There(_)
                | R::Failed(_)),
                E::Progress(_) | E::Fetched(..) | E::Ran | E::Failed(_),
            ) => (s, Step::Nothing),
            (s @ R::Fetching(_), E::Ran) => (s, Step::Nothing),
            (s @ R::Installing, E::Progress(_) | E::Fetched(..)) => (s, Step::Nothing),
        }
    }
}

#[derive(Default)]
struct State(Rex);
impl Global for State {}

fn state(cx: &App) -> Rex {
    cx.try_global::<State>()
        .map_or_else(Rex::default, |s| s.0.clone())
}

fn source(cx: &App) -> Option<RexSource> {
    rex::source(&live::design(cx).shell.rex).cloned()
}

/// The one place the state changes: the new one, then what it asks for, then a redraw.
fn go(ev: Event, cx: &mut App) {
    let nothing = live::design(cx).shell.rex.words.nothing.clone();
    let step = cx.update_default_global::<State, _>(|s, _| {
        let (next, step) = std::mem::take(&mut s.0).next(ev, &nothing);
        s.0 = next;
        step
    });
    act(step, cx);
    cx.refresh_windows();
}

/// Sends what a job off the main thread ends with back through `go`.
fn then(job: impl Future<Output = Event> + Send + 'static, cx: &mut App) {
    let task = cx.background_executor().spawn(job);
    cx.spawn(async move |cx| {
        let ev = task.await;
        cx.update(|cx| go(ev, cx))
    })
    .detach();
}

fn act(step: Step, cx: &mut App) {
    let Some(source) = source(cx) else {
        return;
    };
    match step {
        Step::Nothing => {}
        Step::Look => then(async move { Event::Looked(rex::find(Some(&source))) }, cx),
        Step::Fetch => fetch(source, cx),
        Step::Run(script) => then(
            async move {
                match rex::run_script(&script, &source.args) {
                    Ok(()) => Event::Ran,
                    Err(e) => Event::Failed(e.to_string()),
                }
            },
            cx,
        ),
        Step::Open(file) => {
            cx.open_with_system(&file);
            watch(source, cx)
        }
        Step::Start => cx
            .background_executor()
            .spawn(async {
                if let Err(e) = scute_session::start_rex() {
                    log::warn!("rex server not started: {e}");
                }
            })
            .detach(),
    }
}

/// Downloads off the main thread, saying how far it is.
fn fetch(source: RexSource, cx: &mut App) {
    let (say, said) = async_channel::unbounded();
    cx.spawn(async move |cx| {
        while let Ok(p) = said.recv().await {
            cx.update(|cx| go(Event::Progress(p), cx))
        }
    })
    .detach();
    then(
        async move {
            let Some(dir) = scute_kit::data_dir() else {
                return Event::Failed("no data folder".to_owned());
            };
            let progress = |p| {
                let _ = say.try_send(p);
            };
            match rex::fetch(&source, &dir.join("downloads"), &progress) {
                Ok(file) => Event::Fetched(source.how, file),
                Err(e) => Event::Failed(e.to_string()),
            }
        },
        cx,
    )
}

/// Looks for Rex every so often while its installer is open.
fn watch(source: RexSource, cx: &mut App) {
    let wait = Duration::from_millis(live::design(cx).shell.rex.watch_ms);
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(wait).await;
            let found = cx.background_executor().spawn({
                let source = source.clone();
                async move { rex::find(Some(&source)) }
            });
            let found = found.await;
            let on = cx.update(|cx| {
                go(Event::Looked(found), cx);
                state(cx) == Rex::Waiting
            });
            if !on {
                break;
            }
        }
    })
    .detach();
}

/// Rex's rows: its name, how it stands and what can be done; then who makes it, or where it is. Where it is here, a
/// caller that knows its `server` says that instead of the version, so Rex is told of once.
pub fn rows(
    look: &Look,
    (dress, ui): (Dress, &scute_config::RowUi),
    tip: impl Fn(String, &mut App) -> AnyView + Clone + 'static,
    server: Option<Vec<AnyElement>>,
    cx: &mut App,
) -> Vec<AnyElement> {
    let rex = live::design(cx).shell.rex.clone();
    let words = &rex.words;
    let now = state(cx);
    if now == Rex::Unlooked {
        cx.defer(|cx| go(Event::Look, cx));
    }
    // What is too long to sit beside the buttons gets a row of its own.
    let detail = match &now {
        Rex::Waiting => source(cx).map(|s| s.then),
        Rex::Failed(why) => Some(why.clone()),
        Rex::Unlooked
        | Rex::Looking
        | Rex::Missing
        | Rex::Fetching(_)
        | Rex::Installing
        | Rex::There(_) => None,
    };
    let said = match &now {
        Rex::Unlooked | Rex::Looking => words.looking.clone(),
        Rex::Missing => words.missing.clone(),
        Rex::Fetching(None) => words.fetching.clone(),
        Rex::Fetching(Some(p)) => format!("{} {p}%", words.fetching),
        Rex::Installing | Rex::Waiting => words.installing.clone(),
        Rex::There(found) => words.installed.replace("{version}", &found.version),
        Rex::Failed(_) => words.failed.clone(),
    };
    let press = |id: &'static str, label: &str, main: bool, ev: Event| {
        let press = Box::new(move |cx: &mut App| go(ev.clone(), cx));
        controls::pressed(id.into(), look, (label.to_owned(), main), press)
    };
    let open = |id: &'static str, label: &str, to: String| {
        let press = Box::new(move |cx: &mut App| cx.open_url(&to));
        controls::pressed(id.into(), look, (label.to_owned(), false), press)
    };
    let install = match now {
        Rex::Missing => Some(&words.install),
        Rex::Failed(_) | Rex::Waiting => Some(&words.again),
        Rex::Unlooked | Rex::Looking | Rex::Fetching(_) | Rex::Installing | Rex::There(_) => None,
    };
    let quiet = |text: SharedString| {
        div()
            .flex_initial()
            .min_w_0()
            .truncate()
            .text_color(hsla(look.roles.ink3))
            .child(text)
    };
    // What a row with no name says: in the welcome it fills the row, so its button ends at the card's edge.
    let under = |text: SharedString| match dress {
        Dress::Page => quiet(text),
        Dress::Welcome => quiet(text).flex_1(),
    };
    let row = |id: &'static str, name: &str, glyph: Option<&str>| {
        let glyph = div().children(glyph.map(|g| {
            parallax::icons::icon(SharedString::from(g.to_owned())).color(hsla(look.roles.ink2))
        }));
        let text = SharedString::from(name.to_owned());
        named(id.into(), look, (dress, ui), glyph.into_any_element(), text)
    };
    let (help, tip) = (words.help.clone(), tip.clone());
    let first =
        row("rex", &words.name, Some(&words.icon)).tooltip(move |_, cx| tip(help.clone(), cx));
    let server = server.filter(|_| matches!(now, Rex::There(_)));
    // In the welcome what can be pressed says how it is, and the page to download it from is one press too many.
    let (said, page) = match (dress, &now) {
        (Dress::Welcome, Rex::Missing) => (None, None),
        (Dress::Welcome, _) => (Some(said), None),
        (Dress::Page, _) => {
            let page = open("rex-page", &words.page, rex.page.clone());
            (Some(said), Some(page))
        }
    };
    let first = match server {
        Some(server) => first.children(server),
        None => first
            .children(said.map(|said| quiet(said.into())))
            .children(install.map(|label| press("rex-install", label, true, Event::Install)))
            .children(page),
    };
    let second = row("rex-about", "", None);
    let second = match now {
        Rex::There(found) => {
            let at = super::short(&found.at);
            let folder = found.at.parent().map(PathBuf::from);
            let show = folder.map(|folder| {
                let press = Box::new(move |cx: &mut App| cx.open_with_system(&folder));
                let label = (words.folder.clone(), false);
                controls::pressed("rex-folder".into(), look, label, press)
            });
            second
                .child(under(words.at.replace("{at}", &at).into()))
                .children(show)
        }
        Rex::Unlooked
        | Rex::Looking
        | Rex::Missing
        | Rex::Fetching(_)
        | Rex::Installing
        | Rex::Waiting
        | Rex::Failed(_) => second.child(under(words.by.clone().into())).child(open(
            "rex-terms",
            &words.terms,
            rex.terms.clone(),
        )),
    };
    let third = detail.map(|text| {
        row("rex-detail", "", None)
            .child(under(text.into()))
            .into_any_element()
    });
    [first.into_any_element()]
        .into_iter()
        .chain(third)
        .chain([second.into_any_element()])
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rex_life() {
        use Event as E;
        use Rex as R;
        let found = Found {
            version: "1.0.1".into(),
            at: "/x/rex".into(),
        };
        let file = PathBuf::from("/d/install.sh");
        let there = || R::There(found.clone());
        let failed = || R::Failed("offline".into());
        let states = || {
            [
                R::Unlooked,
                R::Looking,
                R::Missing,
                R::Fetching(None),
                R::Installing,
                R::Waiting,
                there(),
                failed(),
            ]
        };
        let stay = |s: R| (s, Step::Nothing);
        let looked = || E::Looked(Some(found.clone()));
        let gone = || R::Failed("no rex".into());
        // (event, what each of `states` becomes, in their order)
        let table: [(E, [(R, Step); 8]); 8] = [
            (
                E::Look,
                [
                    (R::Looking, Step::Look),
                    stay(R::Looking),
                    (R::Missing, Step::Look),
                    stay(R::Fetching(None)),
                    stay(R::Installing),
                    stay(R::Waiting),
                    (there(), Step::Look),
                    stay(failed()),
                ],
            ),
            (
                looked(),
                [
                    stay(R::Unlooked),
                    stay(there()),
                    stay(there()),
                    stay(R::Fetching(None)),
                    (there(), Step::Start),
                    (there(), Step::Start),
                    stay(there()),
                    stay(there()),
                ],
            ),
            (
                E::Looked(None),
                [
                    stay(R::Unlooked),
                    stay(R::Missing),
                    stay(R::Missing),
                    stay(R::Fetching(None)),
                    stay(gone()),
                    stay(R::Waiting),
                    stay(R::Missing),
                    stay(failed()),
                ],
            ),
            (
                E::Install,
                [
                    stay(R::Unlooked),
                    stay(R::Looking),
                    (R::Fetching(None), Step::Fetch),
                    stay(R::Fetching(None)),
                    stay(R::Installing),
                    (R::Fetching(None), Step::Fetch),
                    stay(there()),
                    (R::Fetching(None), Step::Fetch),
                ],
            ),
            (
                E::Progress(40),
                states().map(|s| match s {
                    R::Fetching(_) => stay(R::Fetching(Some(40))),
                    other => stay(other),
                }),
            ),
            (
                E::Fetched(RexHow::Script, file.clone()),
                states().map(|s| match s {
                    R::Fetching(_) => (R::Installing, Step::Run(file.clone())),
                    other => stay(other),
                }),
            ),
            (
                E::Ran,
                states().map(|s| match s {
                    R::Installing => (R::Installing, Step::Look),
                    other => stay(other),
                }),
            ),
            (
                E::Failed("offline".into()),
                states().map(|s| match s {
                    R::Fetching(_) | R::Installing => stay(failed()),
                    other => stay(other),
                }),
            ),
        ];
        for (ev, wants) in table {
            for (state, want) in states().into_iter().zip(wants) {
                let name = format!("{state:?} + {ev:?}");
                assert_eq!(state.next(ev.clone(), "no rex"), want, "{name}");
            }
        }
        assert_eq!(
            R::Fetching(Some(99)).next(E::Fetched(RexHow::Open, file.clone()), ""),
            (R::Waiting, Step::Open(file)),
            "an installer is opened"
        );
    }
}
