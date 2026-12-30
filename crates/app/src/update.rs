//! Scute's own updates: a quiet check for a newer release at start (`ui.json` `update.check`), and the Updates
//! and about page in Settings with what runs, what is out and the one button that fits. Nothing updates without a click,
//! and nothing restarts without one.

use crate::controls::{Act, act};
use crate::live;
use crate::look::{Look, hsla};
use parallax::gpui::{
    AnyElement, App, BorrowAppContext as _, FontWeight, Global, Image, ImageFormat, Img,
    IntoElement, ParentElement, Pixels, Styled, div, img, svg,
};
use scute_kit::update::{self as up, How};
use std::sync::{Arc, LazyLock};

/// The app's mark, one colour, for the welcome and the about page (`assets/brand`, drawn by scripts/brand.py).
pub const MARK: &[u8] = include_bytes!("../../../assets/brand/scute-one-colour.svg");

/// The mark in its colours, `size` square and sharp at any scale. The file holds no motion, so it is at rest for
/// everyone.
pub fn logo(size: Pixels) -> Img {
    static LOGO: LazyLock<Arc<Image>> = LazyLock::new(|| {
        let bytes = include_bytes!("../../../assets/brand/scute.svg").to_vec();
        Arc::new(Image::from_bytes(ImageFormat::SVG, bytes))
    });
    img(LOGO.clone()).size(size)
}

/// Where the update stands; one for the whole app. Every change goes through `Update::next`.
#[derive(Clone, Debug, PartialEq)]
enum Update {
    Unchecked,
    /// Asking GitHub. `first`: the run's first ask, the one at start, which fails quietly (offline is no news).
    Checking {
        first: bool,
    },
    Current,
    /// A newer release, by its version.
    Out(String),
    Updating(String),
    /// Installed; it runs from the next start.
    Updated(String),
    Failed(String),
}

#[derive(Clone, Debug, PartialEq)]
enum Event {
    Check,
    /// GitHub's newest version, or why it couldn't be asked.
    Found(Result<String, String>),
    Start,
    Done(Result<(), String>),
}

/// What a change asks for beside the new state.
#[derive(Debug, PartialEq)]
enum Step {
    Nothing,
    Ask,
    Install(String),
    /// The run's first check found a newer release: a short note says so.
    Tell,
}

impl Update {
    /// Every (state, event) is written out; `have` is the running version.
    fn next(self, ev: Event, have: &str) -> (Update, Step) {
        use Update as U;
        match (self, ev) {
            (U::Unchecked, Event::Check) => (U::Checking { first: true }, Step::Ask),
            (U::Current | U::Out(_) | U::Failed(_), Event::Check) => {
                (U::Checking { first: false }, Step::Ask)
            }
            (u @ (U::Checking { .. } | U::Updating(_) | U::Updated(_)), Event::Check) => {
                (u, Step::Nothing)
            }
            (U::Checking { first }, Event::Found(Ok(out))) => {
                match (up::newer(have, &out), first) {
                    (true, true) => (U::Out(out), Step::Tell),
                    (true, false) => (U::Out(out), Step::Nothing),
                    (false, _) => (U::Current, Step::Nothing),
                }
            }
            (U::Checking { first: true }, Event::Found(Err(_))) => (U::Unchecked, Step::Nothing),
            (U::Checking { first: false }, Event::Found(Err(why))) => {
                (U::Failed(why), Step::Nothing)
            }
            (
                u @ (U::Unchecked
                | U::Current
                | U::Out(_)
                | U::Updating(_)
                | U::Updated(_)
                | U::Failed(_)),
                Event::Found(_),
            ) => (u, Step::Nothing),
            (U::Out(v), Event::Start) => (U::Updating(v.clone()), Step::Install(v)),
            (
                u @ (U::Unchecked
                | U::Checking { .. }
                | U::Current
                | U::Updating(_)
                | U::Updated(_)
                | U::Failed(_)),
                Event::Start,
            ) => (u, Step::Nothing),
            (U::Updating(v), Event::Done(Ok(()))) => (U::Updated(v), Step::Nothing),
            (U::Updating(_), Event::Done(Err(why))) => (U::Failed(why), Step::Nothing),
            (
                u @ (U::Unchecked
                | U::Checking { .. }
                | U::Current
                | U::Out(_)
                | U::Updated(_)
                | U::Failed(_)),
                Event::Done(_),
            ) => (u, Step::Nothing),
        }
    }
}

/// The update's state, and how this copy updates (worked out once: it can't change while it runs).
struct Updates {
    now: Update,
    how: How,
}
impl Global for Updates {}

/// Starts following updates, and checks once when `update.check` is on.
pub fn follow(cx: &mut App) {
    let exe = std::env::current_exe().and_then(|e| e.canonicalize());
    let how = match exe {
        Ok(exe) => up::how(
            &exe,
            scute_config::store::home_dir().as_deref(),
            std::env::var_os("APPIMAGE").map(Into::into),
        ),
        Err(_) => How::Page,
    };
    if let How::AppImage(file) = &how {
        // Started again from the AppImage itself, not from the folder it was mounted in for this run.
        cx.set_restart_path(file.clone());
    }
    cx.set_global(Updates {
        now: Update::Unchecked,
        how,
    });
    if live::design(cx).ui.update.check {
        go(Event::Check, cx);
    }
}

fn go(ev: Event, cx: &mut App) {
    if !cx.has_global::<Updates>() {
        return;
    }
    let step = cx.update_global::<Updates, _>(|u, _| {
        let (now, step) =
            std::mem::replace(&mut u.now, Update::Unchecked).next(ev, env!("CARGO_PKG_VERSION"));
        u.now = now;
        step
    });
    let repo = live::design(cx).ui.update.repo.clone();
    match step {
        Step::Nothing => {}
        Step::Tell => crate::toast::say(cx, "updateOut"),
        Step::Ask => {
            let task = cx
                .background_executor()
                .spawn(async move { up::newest(&repo).map_err(|e| e.to_string()) });
            cx.spawn(async move |cx| {
                let found = task.await;
                cx.update(|cx| go(Event::Found(found), cx))
            })
            .detach();
        }
        Step::Install(version) => {
            let how = cx.global::<Updates>().how.clone();
            let scratch = scute_config::store::cache_dir().map(|c| c.join("update"));
            let task = cx.background_executor().spawn(async move {
                let scratch = scratch.ok_or_else(|| "no cache folder".to_owned())?;
                up::apply(&repo, &version, &how, &scratch).map_err(|e| e.to_string())
            });
            cx.spawn(async move |cx| {
                let done = task.await;
                cx.update(|cx| go(Event::Done(done), cx))
            })
            .detach();
        }
    }
    cx.refresh_windows();
}

/// The top of the settings' about page: the mark, the version running, the button that fits and where the update stands.
/// With no updates followed (the twin, tests), the mark and the version alone.
pub fn about(look: &Look, cx: &App) -> AnyElement {
    let design = live::design(cx);
    let (w, repo) = (&design.ui.update.words, design.ui.update.repo.clone());
    let (r, ui) = (&look.roles, &look.ui.settings);
    let mark = svg()
        .data(MARK)
        .flex_none()
        .size(look.g(ui.page.mark))
        .text_color(hsla(r.accent));
    let row = div()
        .h(look.g(ui.page.about))
        .px(look.g(ui.row.pad))
        .flex()
        .items_center()
        .gap(look.g(ui.row.gap))
        .child(mark)
        .child(
            div()
                .flex_none()
                .text_size(look.g(ui.page.version))
                .font_weight(FontWeight::SEMIBOLD)
                .child(w.have.replace("{version}", env!("CARGO_PKG_VERSION"))),
        );
    let Some(u) = cx.try_global::<Updates>() else {
        return row.into_any_element();
    };
    let check = (w.check_now.clone(), Press::Check);
    let (state, press) = match (&u.now, &u.how) {
        (Update::Unchecked, _) => (w.unchecked.clone(), Some(check)),
        (Update::Checking { .. }, _) => (w.checking.clone(), None),
        (Update::Current, _) => (w.current.clone(), Some(check)),
        (Update::Out(v), How::Page) => (
            w.out.replace("{version}", v),
            Some((w.page.clone(), Press::Open(up::page(&repo, v)))),
        ),
        (Update::Out(v), How::Script | How::AppImage(_)) => (
            w.out.replace("{version}", v),
            Some((w.update.clone(), Press::Start)),
        ),
        (Update::Updating(v), _) => (w.updating.replace("{version}", v), None),
        (Update::Updated(v), _) => (
            w.updated.replace("{version}", v),
            Some((w.restart.clone(), Press::Restart)),
        ),
        (Update::Failed(why), _) => (w.failed.replace("{why}", why), Some(check)),
    };
    let button = press.map(|(words, press)| {
        act(
            "update-act",
            look,
            (None, words),
            Act::Plain,
            move |_, _, cx| match &press {
                Press::Check => go(Event::Check, cx),
                Press::Start => go(Event::Start, cx),
                Press::Open(url) => cx.open_url(url),
                Press::Restart => cx.restart(),
            },
        )
    });
    row.children(button)
        .child(div().min_w_0().text_color(hsla(r.ink3)).child(state))
        .into_any_element()
}

/// What the row's button does.
enum Press {
    Check,
    Start,
    Open(String),
    Restart,
}

#[cfg(test)]
mod tests {
    use super::{Event as E, Step as S, Update as U};

    #[test]
    fn every_state_meets_every_event() {
        let ok = || E::Found(Ok("1.0.2".into()));
        let same = || E::Found(Ok("1.0.1".into()));
        let lost = || E::Found(Err("offline".into()));
        let out = || U::Out("1.0.2".into());
        let working = || U::Updating("1.0.2".into());
        let done = || U::Updated("1.0.2".into());
        let failed = || U::Failed("x".into());
        let first = U::Checking { first: true };
        let again = U::Checking { first: false };
        // (state, event, new state, step); running 1.0.1.
        let rows: Vec<(U, E, U, S)> = vec![
            (U::Unchecked, E::Check, first.clone(), S::Ask),
            (U::Current, E::Check, again.clone(), S::Ask),
            (out(), E::Check, again.clone(), S::Ask),
            (failed(), E::Check, again.clone(), S::Ask),
            (first.clone(), E::Check, first.clone(), S::Nothing),
            (working(), E::Check, working(), S::Nothing),
            (done(), E::Check, done(), S::Nothing),
            (first.clone(), ok(), out(), S::Tell),
            (again.clone(), ok(), out(), S::Nothing),
            (first.clone(), same(), U::Current, S::Nothing),
            (again.clone(), same(), U::Current, S::Nothing),
            (first.clone(), lost(), U::Unchecked, S::Nothing),
            (
                again.clone(),
                lost(),
                U::Failed("offline".into()),
                S::Nothing,
            ),
            (U::Unchecked, ok(), U::Unchecked, S::Nothing),
            (U::Current, ok(), U::Current, S::Nothing),
            (out(), ok(), out(), S::Nothing),
            (working(), ok(), working(), S::Nothing),
            (done(), ok(), done(), S::Nothing),
            (failed(), ok(), failed(), S::Nothing),
            (out(), E::Start, working(), S::Install("1.0.2".into())),
            (U::Unchecked, E::Start, U::Unchecked, S::Nothing),
            (first.clone(), E::Start, first.clone(), S::Nothing),
            (U::Current, E::Start, U::Current, S::Nothing),
            (working(), E::Start, working(), S::Nothing),
            (done(), E::Start, done(), S::Nothing),
            (failed(), E::Start, failed(), S::Nothing),
            (working(), E::Done(Ok(())), done(), S::Nothing),
            (
                working(),
                E::Done(Err("y".into())),
                U::Failed("y".into()),
                S::Nothing,
            ),
            (U::Unchecked, E::Done(Ok(())), U::Unchecked, S::Nothing),
            (first.clone(), E::Done(Ok(())), first.clone(), S::Nothing),
            (U::Current, E::Done(Ok(())), U::Current, S::Nothing),
            (out(), E::Done(Ok(())), out(), S::Nothing),
            (done(), E::Done(Ok(())), done(), S::Nothing),
            (failed(), E::Done(Ok(())), failed(), S::Nothing),
        ];
        for (from, ev, want, step) in rows {
            let name = format!("{from:?} + {ev:?}");
            assert_eq!(from.next(ev, "1.0.1"), (want, step), "{name}");
        }
    }
}
