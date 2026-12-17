//! The design every window draws, as one global: a setting changed here (or in its file) redraws the whole app.

use parallax::gpui::{App, BorrowAppContext as _, Global};
use seesaw_config::Design;
use seesaw_config::store::{Store, config_dir};
use serde_json::Value;
use std::path::PathBuf;
use std::time::Duration;

/// The settings store. Windows `observe_global::<Live>` and take `design(cx)` again.
pub struct Live(Store);
impl Global for Live {}

/// How often the files are looked at for a change made in an editor.
const LOOK_EVERY: Duration = Duration::from_millis(700);

/// Loads the person's config folder and follows changes to its files.
pub fn start(cx: &mut App) -> Result<(), serde_json::Error> {
    install(config_dir(), cx)?;
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(LOOK_EVERY).await;
            cx.update(|cx| {
                if cx.global::<Live>().0.stale() {
                    warn(cx.update_global::<Live, _>(|s, _| s.0.read()));
                }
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
    cx.set_global(Live(store));
    Ok(())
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
    cx.update_global::<Live, _>(|s, _| s.0.set(path, value))
}

/// Back to the shipped value of a setting, a section or a whole file.
pub fn reset(cx: &mut App, path: &str) -> Result<(), String> {
    cx.update_global::<Live, _>(|s, _| s.0.reset(path))
}
