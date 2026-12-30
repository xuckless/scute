//! What macOS lets the programs you run do. Scute asks for one permission, Full Disk Access: without it macOS stops
//! them at each folder, or refuses with "Operation not permitted". macOS has no dialog for it, only a list in System
//! Settings that apps are dropped into, so a small guide stands beside that list with the app to drag, and goes by
//! itself once the permission is there.
//!
//! The app that needs it is the one that runs the shells: Rex's server where there is one, else Scute.
//!
//! `parallax-permissions` has none of this: it opens the general privacy page and reads no Full Disk Access.
//!
//! Left out on purpose: Accessibility (nothing here controls other apps), notifications (macOS asks by itself at the
//! first), and Developer Tools (macOS tells no app whether it has that one, so its guide would never know to go).

mod guide;
#[cfg(target_os = "macos")]
mod mac;

use crate::controls::{self, Dress};
use crate::live;
use crate::look::{Look, hsla};
use parallax::gpui::{
    AnyElement, AnyView, App, BorrowAppContext as _, Global, IntoElement, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, Task, div,
};
use scute_config::RowUi;
use scute_session::{Link, default_socket};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Where the permission is. Every change goes through `At::next`.
#[derive(Clone, Debug, PartialEq)]
pub enum At {
    /// Nobody has looked yet.
    Unread,
    /// The system won't say, or has no such permission.
    Untold,
    /// Not there, and the app it is for.
    Missing(PathBuf),
    /// Not there; System Settings is open and the guide beside it holds this app.
    Asking(PathBuf),
    Granted,
}

/// What a look found.
#[derive(Clone, Debug, PartialEq)]
pub enum Found {
    Granted,
    Missing(PathBuf),
    Untold,
}

#[derive(Clone, Debug, PartialEq)]
enum Event {
    Looked(Found),
    Ask,
    /// The guide was closed: not now.
    Leave,
}

/// What a change asks for, beside the new state.
#[derive(Debug, PartialEq)]
enum Step {
    Nothing,
    /// Opens the list and the guide, and keeps looking until the state is another.
    Show,
    /// Opens the list again: the guide is there.
    List,
}

impl At {
    /// Every (state, event) is written out here.
    fn next(self, ev: Event) -> (At, Step) {
        match (self, ev) {
            (At::Asking(_), Event::Looked(Found::Missing(app))) => (At::Asking(app), Step::Nothing),
            // One look that tells nothing takes no guide away.
            (at @ At::Asking(_), Event::Looked(Found::Untold)) => (at, Step::Nothing),
            (_, Event::Looked(Found::Granted)) => (At::Granted, Step::Nothing),
            (
                At::Unread | At::Untold | At::Missing(_) | At::Granted,
                Event::Looked(Found::Missing(app)),
            ) => (At::Missing(app), Step::Nothing),
            (
                At::Unread | At::Untold | At::Missing(_) | At::Granted,
                Event::Looked(Found::Untold),
            ) => (At::Untold, Step::Nothing),
            (At::Missing(app), Event::Ask) => (At::Asking(app), Step::Show),
            (at @ At::Asking(_), Event::Ask) => (at, Step::List),
            (at @ (At::Unread | At::Untold | At::Granted), Event::Ask) => (at, Step::Nothing),
            (At::Asking(app), Event::Leave) => (At::Missing(app), Step::Nothing),
            (at @ (At::Unread | At::Untold | At::Missing(_) | At::Granted), Event::Leave) => {
                (at, Step::Nothing)
            }
        }
    }
}

/// The permission's state, and the looking that goes on while it is asked for.
struct Permission {
    at: At,
    _watch: Task<()>,
}
impl Global for Permission {}

/// Whether this system has the permission at all: elsewhere there is nothing to show.
pub const HERE: bool = cfg!(target_os = "macos");

pub fn at(cx: &App) -> At {
    cx.try_global::<Permission>()
        .map_or(At::Unread, |p| p.at.clone())
}

/// Looks once, off the window's thread: call it when a place that shows the permission opens.
pub fn look(cx: &mut App) {
    if !HERE {
        return;
    }
    let looked = found(cx);
    cx.spawn(async move |cx| {
        let found = looked.await;
        cx.update(|cx| go(Event::Looked(found), cx))
    })
    .detach()
}

/// Opens the list in System Settings with the guide beside it. Only ever from a person's press.
pub fn ask(cx: &mut App) {
    go(Event::Ask, cx)
}

/// The one place the state changes: the new state, then what it asks for, then a redraw.
fn go(ev: Event, cx: &mut App) {
    if !cx.has_global::<Permission>() {
        cx.set_global(Permission {
            at: At::Unread,
            _watch: Task::ready(()),
        });
    }
    let step = cx.update_global::<Permission, _>(|p, _| {
        let (at, step) = std::mem::replace(&mut p.at, At::Unread).next(ev);
        p.at = at;
        step
    });
    match step {
        Step::Nothing => {}
        Step::List => cx.open_url(&live::design(cx).ui.permission.list),
        Step::Show => {
            cx.open_url(&live::design(cx).ui.permission.list);
            guide::open(cx);
            let watch = watch(cx);
            cx.update_global::<Permission, _>(|p, _| p._watch = watch)
        }
    }
    cx.refresh_windows()
}

/// Looks again and again while it is asked for.
fn watch(cx: &mut App) -> Task<()> {
    let every = Duration::from_millis(live::design(cx).ui.permission.look_ms);
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(every).await;
            let asking = cx.update(|cx| match at(cx) {
                At::Asking(_) => Some(found(cx)),
                At::Unread | At::Untold | At::Missing(_) | At::Granted => None,
            });
            let Some(looked) = asking else { return };
            let found = looked.await;
            cx.update(|cx| go(Event::Looked(found), cx))
        }
    })
}

/// Reads the permission of whichever app runs the shells.
fn found(cx: &App) -> Task<Found> {
    let tuning = crate::shell::tuning(&live::design(cx).ui.rex);
    cx.background_executor().spawn(async move {
        let Some(socket) = default_socket().filter(|s| s.exists()) else {
            return own();
        };
        // Reading it never makes macOS ask the person anything; an older Rex can't be asked.
        let answer = match Link::get(&socket, &tuning) {
            Ok(link) => link
                .call("server.apple.privacy_status", serde_json::json!({}))
                .await
                .ok(),
            Err(_) => return own(),
        };
        answer.map_or(Found::Untold, |a| told(&a))
    })
}

/// What Rex's `server.apple.privacy_status` says of it.
fn told(answer: &serde_json::Value) -> Found {
    let services = answer["services"].as_array().into_iter().flatten();
    let status = services
        .filter(|s| s["service"] == "full_disk_access")
        .find_map(|s| s["status"].as_str());
    let app = answer["responsible_path"]
        .as_str()
        .and_then(|p| app_of(Path::new(p)));
    match (status, app) {
        (Some("granted"), _) => Found::Granted,
        (Some("denied" | "not_determined"), Some(app)) => Found::Missing(app),
        (Some(_), _) | (None, _) => Found::Untold,
    }
}

#[cfg(target_os = "macos")]
fn own() -> Found {
    let app = std::env::current_exe().ok().and_then(|exe| app_of(&exe));
    match (mac::full_disk(), app) {
        (Some(true), _) => Found::Granted,
        (Some(false), Some(app)) => Found::Missing(app),
        (Some(false), None) | (None, _) => Found::Untold,
    }
}

#[cfg(not(target_os = "macos"))]
fn own() -> Found {
    Found::Untold
}

/// The app a program is inside of: what the list takes. The innermost, as Rex keeps one app in another's folder.
fn app_of(exe: &Path) -> Option<PathBuf> {
    (exe.ancestors())
        .find(|p| p.extension().is_some_and(|e| e == "app"))
        .map(Path::to_owned)
}

/// The permission as a row: its name, how it is, and the button that asks for it while it isn't there.
pub fn row(
    look: &Look,
    (dress, ui): (Dress, &RowUi),
    tip: impl Fn(String, &mut App) -> AnyView + Clone + 'static,
    cx: &App,
) -> AnyElement {
    let words = &look.ui.permission.words;
    let r = &look.roles;
    let (state, press) = match at(cx) {
        At::Unread => (String::new(), None),
        At::Untold => (words.untold.clone(), None),
        At::Missing(_) => (words.missing.clone(), Some(words.ask.clone())),
        At::Asking(_) => (words.asking.clone(), Some(words.again.clone())),
        At::Granted => (words.granted.clone(), None),
    };
    let help = words.help.clone();
    controls::line("permission", look, ui)
        .tooltip(move |_, cx| tip(help.clone(), cx))
        .child(
            div()
                .flex_none()
                .w(look.g(ui.name))
                .text_color(hsla(r.ink))
                .child(words.name.clone()),
        )
        .child(div().flex_none().text_color(hsla(r.ink3)).child(state))
        .children(press.map(|label| {
            let id = SharedString::from("permission-ask");
            controls::pressed(id, look, dress, (label, true), Box::new(ask))
        }))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_permission_by_its_table() {
        let (app, other) = (PathBuf::from("/A.app"), PathBuf::from("/B.app"));
        let looked = |f| Event::Looked(f);
        let (unread, untold, granted) = (At::Unread, At::Untold, At::Granted);
        let (missing, asking) = (At::Missing(app.clone()), At::Asking(app.clone()));
        let events = [
            looked(Found::Granted),
            looked(Found::Missing(other.clone())),
            looked(Found::Untold),
            Event::Ask,
            Event::Leave,
        ];
        let to = |at: &At| (at.clone(), Step::Nothing);
        let gone = At::Missing(other.clone());
        // state, then what each event makes of it
        let table = [
            (
                &unread,
                [
                    to(&granted),
                    to(&gone),
                    to(&untold),
                    to(&unread),
                    to(&unread),
                ],
            ),
            (
                &untold,
                [
                    to(&granted),
                    to(&gone),
                    to(&untold),
                    to(&untold),
                    to(&untold),
                ],
            ),
            (
                &missing,
                [
                    to(&granted),
                    to(&gone),
                    to(&untold),
                    (asking.clone(), Step::Show),
                    to(&missing),
                ],
            ),
            (
                &asking,
                [
                    to(&granted),
                    to(&At::Asking(other)),
                    to(&asking),
                    (asking.clone(), Step::List),
                    to(&missing),
                ],
            ),
            (
                &granted,
                [
                    to(&granted),
                    to(&gone),
                    to(&untold),
                    to(&granted),
                    to(&granted),
                ],
            ),
        ];
        for (at, after) in table {
            for (event, want) in events.iter().zip(after) {
                assert_eq!(at.clone().next(event.clone()), want, "{at:?} on {event:?}");
            }
        }
    }

    #[test]
    fn what_rex_says_of_it() {
        let says = |status: &str, path: &str| {
            json!({"services": [
                {"service": "camera", "status": "granted"},
                {"service": "full_disk_access", "status": status},
            ], "responsible_path": path})
        };
        let exe = "/L/Rex.app/Versions/1/Rex Server.app/Contents/MacOS/rex";
        let app = PathBuf::from("/L/Rex.app/Versions/1/Rex Server.app");
        let table = [
            (says("granted", exe), Found::Granted),
            (says("denied", exe), Found::Missing(app.clone())),
            (says("not_determined", exe), Found::Missing(app)),
            (says("unknown", exe), Found::Untold),
            (says("some day", exe), Found::Untold),
            (says("denied", "/usr/local/bin/rex"), Found::Untold),
            (json!({"services": []}), Found::Untold),
            (json!({}), Found::Untold),
        ];
        for (answer, want) in table {
            assert_eq!(told(&answer), want, "{answer}");
        }
    }
}
