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
use scute_config::{RexHow, RexSetupWords, RexSource};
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
    /// Its script runs, or its archive is unpacked.
    Installing,
    /// Its installer is open, for the person to finish.
    Waiting,
    There(Found),
    /// What Scute put there is being taken out.
    Removing(Found),
    /// It couldn't be, and why.
    Kept(Found, String),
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
    Remove,
    Failed(String),
}

/// What a change asks for, beside the new state.
#[derive(Debug, PartialEq)]
enum Step {
    Nothing,
    Look,
    Fetch,
    Run(PathBuf),
    Remove,
    /// Hand the file to the system, then look until Rex is there.
    Open(PathBuf),
    /// Rex has just come: start its server, so new shells are Rex's without a restart.
    Start(PathBuf),
}

impl Rex {
    /// Every (state, event) is written out here. `nothing` is why an install that leaves no Rex failed.
    fn next(self, ev: Event, nothing: &str) -> (Rex, Step) {
        use Event as E;
        use Rex as R;
        match (self, ev) {
            (R::Unlooked, E::Look) => (R::Looking, Step::Look),
            // Asked again where an answer stands: what is there may have changed.
            (s @ (R::Missing | R::There(_) | R::Kept(..)), E::Look) => (s, Step::Look),
            (
                s @ (R::Looking
                | R::Fetching(_)
                | R::Installing
                | R::Waiting
                | R::Removing(_)
                | R::Failed(_)),
                E::Look,
            ) => (s, Step::Nothing),
            (
                R::Looking | R::Missing | R::There(_) | R::Kept(..) | R::Failed(_),
                E::Looked(Some(found)),
            ) => (R::There(found), Step::Nothing),
            (R::Installing | R::Waiting, E::Looked(Some(found))) => {
                let at = found.at.clone();
                (R::There(found), Step::Start(at))
            }
            (
                R::Looking | R::Missing | R::There(_) | R::Removing(_) | R::Kept(..),
                E::Looked(None),
            ) => (R::Missing, Step::Nothing),
            // Taken out, and another is there all the same (Rex's app, say).
            (R::Removing(_), E::Looked(Some(found))) => (R::There(found), Step::Nothing),
            (R::Installing, E::Looked(None)) => (R::Failed(nothing.to_owned()), Step::Nothing),
            (s @ (R::Waiting | R::Failed(_)), E::Looked(None)) => (s, Step::Nothing),
            // A look that was on its way when the download began says nothing about it.
            (s @ (R::Unlooked | R::Fetching(_)), E::Looked(_)) => (s, Step::Nothing),
            // `Waiting` can be left this way when the installer was closed unfinished. The sessions menu offers it
            // before anything has looked.
            (R::Unlooked | R::Looking | R::Missing | R::Waiting | R::Failed(_), E::Install) => {
                (R::Fetching(None), Step::Fetch)
            }
            (
                s @ (R::Fetching(_) | R::Installing | R::There(_) | R::Removing(_) | R::Kept(..)),
                E::Install,
            ) => (s, Step::Nothing),
            (R::There(found) | R::Kept(found, _), E::Remove) if found.ours => {
                (R::Removing(found), Step::Remove)
            }
            // Never one Scute did not put there.
            (
                s @ (R::Unlooked
                | R::Looking
                | R::Missing
                | R::Fetching(_)
                | R::Installing
                | R::Waiting
                | R::There(_)
                | R::Removing(_)
                | R::Kept(..)
                | R::Failed(_)),
                E::Remove,
            ) => (s, Step::Nothing),
            (R::Fetching(_), E::Progress(p)) => (R::Fetching(Some(p)), Step::Nothing),
            (R::Fetching(_), E::Fetched(RexHow::Script | RexHow::Archive, file)) => {
                (R::Installing, Step::Run(file))
            }
            (R::Fetching(_), E::Fetched(RexHow::Open, file)) => (R::Waiting, Step::Open(file)),
            (R::Installing, E::Ran) => (R::Installing, Step::Look),
            (R::Fetching(_) | R::Installing, E::Failed(why)) => (R::Failed(why), Step::Nothing),
            (R::Removing(found), E::Failed(why)) => (R::Kept(found, why), Step::Nothing),
            (
                s @ (R::Unlooked
                | R::Looking
                | R::Missing
                | R::Waiting
                | R::There(_)
                | R::Kept(..)
                | R::Failed(_)),
                E::Progress(_) | E::Fetched(..) | E::Ran | E::Failed(_),
            ) => (s, Step::Nothing),
            (s @ R::Removing(_), E::Progress(_) | E::Fetched(..) | E::Ran) => (s, Step::Nothing),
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
    let (Some(source), Some(data)) = (source(cx), scute_kit::data_dir()) else {
        return;
    };
    match step {
        Step::Nothing => {}
        Step::Look => then(async move { Event::Looked(rex::find(&source, &data)) }, cx),
        Step::Fetch => fetch(source, data.join("downloads"), cx),
        Step::Run(file) => then(
            async move {
                match rex::install(&source, &file, &data) {
                    Ok(()) => Event::Ran,
                    Err(e) => Event::Failed(e.to_string()),
                }
            },
            cx,
        ),
        Step::Remove => then(
            async move {
                match rex::remove(&source, &data) {
                    Ok(()) => Event::Looked(rex::find(&source, &data)),
                    Err(e) => Event::Failed(e.to_string()),
                }
            },
            cx,
        ),
        Step::Open(file) => {
            cx.open_with_system(&file);
            watch(source, data, cx)
        }
        Step::Start(at) => cx
            .background_executor()
            .spawn(async move {
                rex::server(&at, &source.boot);
                if let Err(e) = scute_session::start_rex() {
                    log::warn!("rex server not started: {e}");
                }
            })
            .detach(),
    }
}

/// Downloads off the main thread, saying how far it is.
fn fetch(source: RexSource, dir: PathBuf, cx: &mut App) {
    let (say, said) = async_channel::unbounded();
    cx.spawn(async move |cx| {
        while let Ok(p) = said.recv().await {
            cx.update(|cx| go(Event::Progress(p), cx))
        }
    })
    .detach();
    then(
        async move {
            let progress = |p| {
                let _ = say.try_send(p);
            };
            match rex::fetch(&source, &dir, &progress) {
                Ok(file) => Event::Fetched(source.how, file),
                Err(e) => Event::Failed(e.to_string()),
            }
        },
        cx,
    )
}

/// Looks for Rex every so often while its installer is open.
fn watch(source: RexSource, data: PathBuf, cx: &mut App) {
    let wait = Duration::from_millis(live::design(cx).shell.rex.watch_ms);
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(wait).await;
            let found = cx.background_executor().spawn({
                let (source, data) = (source.clone(), data.clone());
                async move { rex::find(&source, &data) }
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

/// Looks whether Rex is here, unless something has.
pub fn look_first(cx: &mut App) {
    if state(cx) == Rex::Unlooked {
        cx.defer(|cx| go(Event::Look, cx));
    }
}

/// Starts the download, as the Install button does.
pub fn install(cx: &mut App) {
    go(Event::Install, cx)
}

/// What a row that can't work without Rex says of it: `needs` or how far the install is, and the button's word where it
/// can be pressed. None where Rex is here, or isn't known yet.
pub fn needed(needs: &str, cx: &App) -> Option<(String, Option<String>)> {
    let words = live::design(cx).shell.rex.words.clone();
    let now = state(cx);
    let told = told(&now, &words, String::new());
    let button = told.install.map(str::to_owned);
    match now {
        Rex::Unlooked | Rex::Looking | Rex::There(_) | Rex::Removing(_) | Rex::Kept(..) => None,
        Rex::Missing => Some((needs.to_owned(), button)),
        Rex::Fetching(_) | Rex::Installing | Rex::Waiting | Rex::Failed(_) => {
            Some((told.said, button))
        }
    }
}

/// What the rows say in one state.
struct Told<'a> {
    name: &'a str,
    /// Beside the name.
    said: String,
    /// The install button's word, where it can be pressed.
    install: Option<&'a str>,
    /// What is too long to sit beside the buttons, on a row of its own.
    detail: Option<String>,
}

/// Each state's words; until Rex is here, its name says that it is the server Install fetches. `then` is what to do
/// in an opened installer.
fn told<'a>(now: &Rex, words: &'a RexSetupWords, then: String) -> Told<'a> {
    let (name, server) = (words.name.as_str(), words.server.as_str());
    let (install, again) = (words.install.as_str(), words.again.as_str());
    let (name, said, install, detail) = match now {
        Rex::Unlooked | Rex::Looking => (server, words.looking.clone(), None, None),
        Rex::Missing => (server, words.missing.clone(), Some(install), None),
        Rex::Fetching(None) => (server, words.fetching.clone(), None, None),
        Rex::Fetching(Some(p)) => (server, format!("{} {p}%", words.fetching), None, None),
        Rex::Installing => (server, words.installing.clone(), None, None),
        Rex::Waiting => (server, words.installing.clone(), Some(again), Some(then)),
        Rex::There(found) => {
            let said = words.installed.replace("{version}", &found.version);
            (name, said, None, None)
        }
        Rex::Removing(_) => (name, words.removing.clone(), None, None),
        Rex::Kept(_, why) => (name, words.kept.clone(), None, Some(why.clone())),
        Rex::Failed(why) => (server, words.failed.clone(), Some(again), Some(why.clone())),
    };
    Told {
        name,
        said,
        install,
        detail,
    }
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
    look_first(cx);
    let now = state(cx);
    let then = source(cx).map(|s| s.then).unwrap_or_default();
    let Told {
        name,
        said,
        install,
        detail,
    } = told(&now, words, then);
    let press = |id: &'static str, label: &str, main: bool, ev: Event| {
        let press = Box::new(move |cx: &mut App| go(ev.clone(), cx));
        controls::pressed(id.into(), look, (label.to_owned(), main), press)
    };
    let open = |id: &'static str, label: &str, to: String| {
        let press = Box::new(move |cx: &mut App| cx.open_url(&to));
        controls::pressed(id.into(), look, (label.to_owned(), false), press)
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
    let first = row("rex", name, Some(&words.icon)).tooltip(move |_, cx| tip(help.clone(), cx));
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
        Rex::There(found) | Rex::Kept(found, _) | Rex::Removing(found) => {
            // A program inside an app is told of by the app.
            let app = (found.at.ancestors()).find(|p| p.extension().is_some_and(|e| e == "app"));
            let shown = app.unwrap_or(&found.at);
            let at = super::short(shown);
            let folder = shown.parent().map(PathBuf::from);
            let (text, button) = match found.ours {
                true => (
                    &words.ours,
                    Some(press("rex-remove", &words.remove, false, Event::Remove)),
                ),
                false => {
                    let show = folder.map(|folder| {
                        let press = Box::new(move |cx: &mut App| cx.open_with_system(&folder));
                        let label = (words.folder.clone(), false);
                        controls::pressed("rex-folder".into(), look, label, press)
                    });
                    (&words.at, show)
                }
            };
            second
                .child(under(text.replace("{at}", &at).into()))
                .children(button)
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
        let found = |ours| Found {
            version: "1.0.1".into(),
            at: "/x/rex".into(),
            ours,
        };
        let file = PathBuf::from("/d/rex.zip");
        let there = || R::There(found(false));
        let ours = || R::There(found(true));
        let removing = || R::Removing(found(true));
        let kept = || R::Kept(found(true), "busy".into());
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
                ours(),
                removing(),
                kept(),
                failed(),
            ]
        };
        let stay = |s: R| (s, Step::Nothing);
        let look = |s: R| (s, Step::Look);
        let begin = || (R::Fetching(None), Step::Fetch);
        let gone = || R::Failed("no rex".into());
        let start = || (there(), Step::Start("/x/rex".into()));
        // (event, what each of `states` becomes, in their order)
        let table: [(E, [(R, Step); 11]); 5] = [
            (
                E::Look,
                [
                    look(R::Looking),
                    stay(R::Looking),
                    look(R::Missing),
                    stay(R::Fetching(None)),
                    stay(R::Installing),
                    stay(R::Waiting),
                    look(there()),
                    look(ours()),
                    stay(removing()),
                    look(kept()),
                    stay(failed()),
                ],
            ),
            (
                E::Looked(Some(found(false))),
                [
                    stay(R::Unlooked),
                    stay(there()),
                    stay(there()),
                    stay(R::Fetching(None)),
                    start(),
                    start(),
                    stay(there()),
                    stay(there()),
                    stay(there()),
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
                    stay(R::Missing),
                    stay(R::Missing),
                    stay(R::Missing),
                    stay(failed()),
                ],
            ),
            (
                E::Install,
                [
                    begin(),
                    begin(),
                    begin(),
                    stay(R::Fetching(None)),
                    stay(R::Installing),
                    begin(),
                    stay(there()),
                    stay(ours()),
                    stay(removing()),
                    stay(kept()),
                    begin(),
                ],
            ),
            (
                E::Remove,
                states().map(|s| match s {
                    R::There(ref f) | R::Kept(ref f, _) if f.ours => (removing(), Step::Remove),
                    other => stay(other),
                }),
            ),
        ];
        // The events only one kind of job ends with.
        let run = |file: &PathBuf| (R::Installing, Step::Run(file.clone()));
        let jobs = [
            E::Progress(40),
            E::Fetched(RexHow::Script, file.clone()),
            E::Fetched(RexHow::Archive, file.clone()),
            E::Ran,
            E::Failed("offline".into()),
        ]
        .map(|ev| {
            let wants = states().map(|s| match (&s, &ev) {
                (R::Fetching(_), E::Progress(p)) => stay(R::Fetching(Some(*p))),
                (R::Fetching(_), E::Fetched(_, file)) => run(file),
                (R::Installing, E::Ran) => look(R::Installing),
                (R::Fetching(_) | R::Installing, E::Failed(_)) => stay(failed()),
                (R::Removing(f), E::Failed(why)) => stay(R::Kept(f.clone(), why.clone())),
                _ => stay(s.clone()),
            });
            (ev, wants)
        });
        for (ev, wants) in table.into_iter().chain(jobs) {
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
