//! The design every window draws, as one global: a setting changed here (or in its file) redraws the whole app.

use parallax::gpui::{App, BorrowAppContext as _, Global, Task};
use scute_config::Design;
use scute_config::store::{Store, config_dir};
use serde_json::Value;
use std::path::PathBuf;
use std::time::Duration;

/// The settings store, and the save waiting to happen. Windows `observe_global::<Live>` and take `design(cx)` again.
pub struct Live(Store, Option<Task<()>>);
impl Global for Live {}

/// How often the files are looked at for a change made in an editor.
const LOOK_EVERY: Duration = Duration::from_millis(700);
/// How long a change waits to be written, so a scrub writes once when it rests.
const SAVE_AFTER: Duration = Duration::from_millis(300);

/// Loads the person's config folder and follows changes to its files.
pub fn start(cx: &mut App) -> Result<(), serde_json::Error> {
    install(config_dir(), cx)?;
    // A change still waiting to be written goes out as the app quits, and the ssh tunnels we opened end with it.
    cx.on_app_quit(|cx| {
        if let Err(e) = cx.global_mut::<Live>().0.flush() {
            log::warn!("settings not saved: {e}");
        }
        scute_session::end_forwards();
        async {}
    })
    .detach();
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(LOOK_EVERY).await;
            cx.update(|cx| {
                // A save that failed was said once (`set`); it is tried again here until it lands. Only then is the
                // store taken to be changed: that alone has every window wear its design again.
                if cx.global::<Live>().0.save_failure().is_some() {
                    let _ = cx.global_mut::<Live>().0.flush();
                }
                take_in(cx);
            });
        }
    })
    .detach();
    Ok(())
}

/// The store on `dir`; `None` keeps the shipped design in memory (the twin).
pub fn install(dir: Option<PathBuf>, cx: &mut App) -> Result<(), serde_json::Error> {
    let (store, bad) = Store::load(dir)?;
    warn(bad);
    cx.set_global(Live(store, None));
    Ok(())
}

/// Reads again what was changed in a file since we last looked.
fn take_in(cx: &mut App) {
    if cx.global::<Live>().0.stale() {
        warn(cx.update_global::<Live, _>(|s, _| s.0.read()));
    }
}

fn warn(bad: Vec<String>) {
    for b in bad {
        log::warn!("settings left out: {b}");
    }
}

pub fn design(cx: &App) -> &Design {
    &cx.global::<Live>().0.design
}

/// The value at `path` (`ui/backdrop/seed`), now and as shipped.
pub fn value<'a>(cx: &'a App, path: &str) -> (Option<&'a Value>, Option<&'a Value>) {
    let store = &cx.global::<Live>().0;
    (store.get(path), store.default(path))
}

/// Changes one setting everywhere and saves it; the error says why it can't be.
pub fn set(cx: &mut App, path: &str, value: Value) -> Result<(), String> {
    // An edit made since the last look comes in first, or writing this change would put the old values back over it.
    take_in(cx);
    cx.update_global::<Live, _>(|s, _| s.0.set(path, value))?;
    let save = cx.spawn(async move |cx| {
        cx.background_executor().timer(SAVE_AFTER).await;
        cx.update(|cx| {
            if let Err(e) = cx.global_mut::<Live>().0.flush() {
                log::warn!("settings not saved: {e}");
                crate::toast::say(cx, "notSaved");
            }
        });
    });
    cx.global_mut::<Live>().1 = Some(save);
    Ok(())
}

/// Back to the shipped value of a setting, a section or a whole file.
pub fn reset(cx: &mut App, path: &str) -> Result<(), String> {
    let shipped = value(cx, path).1.cloned().unwrap_or(Value::Null);
    set(cx, path, shipped)
}
