//! What the window was like when it closed (its size, the rail, the tabs with their folders, names and splits), kept
//! in a state file of its own in the state folder, apart from the settings.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// A tab's panes as saved: a pane by its folder, or a run of splits with their weights.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Saved {
    Pane(String),
    Across(Vec<(f32, Saved)>),
    Down(Vec<(f32, Saved)>),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedTab {
    /// The name given by hand, if one was.
    pub name: Option<String>,
    pub panes: Saved,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct State {
    /// The window's size, logical px.
    pub window: Option<[f32; 2]>,
    pub rail: Option<f32>,
    pub tabs: Vec<SavedTab>,
    pub active: usize,
    /// Folders lately worked in, newest first.
    pub folders: Vec<String>,
}

/// `$XDG_STATE_HOME/seesaw/state.json`, `~/.local/state/seesaw/state.json`, or beside the config on Windows.
fn file() -> Option<PathBuf> {
    let var = |v: &str| {
        std::env::var_os(v)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
    };
    var("XDG_STATE_HOME")
        .or_else(|| var("HOME").map(|h| h.join(".local/state")))
        .or_else(|| var("LOCALAPPDATA"))
        .map(|d| d.join("seesaw").join("state.json"))
}

impl State {
    /// The state as last saved; empty when there is none or it doesn't read.
    pub fn load() -> State {
        file()
            .and_then(|f| std::fs::read(f).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) {
        let Some(f) = file() else {
            return;
        };
        let written = f
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| {
                serde_json::to_vec_pretty(self)
                    .map_err(std::io::Error::other)
                    .and_then(|b| std::fs::write(&f, b))
            });
        if let Err(e) = written {
            log::warn!("state {}: {e}", f.display());
        }
    }
}

/// A folder as shown (`~/src`) to one a shell can start in.
pub fn real(folder: &str) -> PathBuf {
    match folder.strip_prefix('~') {
        Some(tail) => PathBuf::from(std::env::var("HOME").unwrap_or_default() + tail),
        None => PathBuf::from(folder),
    }
}
