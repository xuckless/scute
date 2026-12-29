//! What the window was like when it closed (its size, the rail, the tabs with their folders, names and splits), kept
//! in a state file of its own in the state folder, apart from the settings.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Mutex;

/// A tab's panes as saved: a pane by its folder, or a run of splits with their weights.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Saved {
    Pane(String),
    /// A pane on a Rex block: its folder, the session's id and the block's.
    Shell(String, String, String),
    Across(Vec<(f32, Saved)>),
    Down(Vec<(f32, Saved)>),
}

impl Saved {
    /// The same panes and folders, with new shells.
    pub fn anew(self) -> Saved {
        let all = |kids: Vec<(f32, Saved)>| kids.into_iter().map(|(w, k)| (w, k.anew())).collect();
        match self {
            Saved::Pane(dir) | Saved::Shell(dir, ..) => Saved::Pane(dir),
            Saved::Across(kids) => Saved::Across(all(kids)),
            Saved::Down(kids) => Saved::Down(all(kids)),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedTab {
    /// The name given by hand, if one was.
    pub name: Option<String>,
    pub panes: Saved,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    /// The window's size, logical px (its size before, while maximized).
    pub window: Option<[f32; 2]>,
    pub maximized: bool,
    /// The choices are still to be shown: no state file yet, or one from before there were any.
    #[serde(default = "yes")]
    pub greet: bool,
    pub rail: Option<f32>,
    pub tabs: Vec<SavedTab>,
    pub active: usize,
    /// Folders lately worked in, newest first.
    pub folders: Vec<String>,
}

fn yes() -> bool {
    true
}

/// `$XDG_STATE_HOME/scute/state.json`, `~/.local/state/scute/state.json`, or beside the config on Windows.
fn file() -> Option<PathBuf> {
    let var = |v: &str| {
        std::env::var_os(v)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
    };
    var("XDG_STATE_HOME")
        .or_else(|| var("HOME").map(|h| h.join(".local/state")))
        .or_else(|| var("LOCALAPPDATA"))
        .map(|d| d.join("scute").join("state.json"))
}

impl State {
    /// The state as last saved; empty when there is none or it doesn't read.
    pub fn load() -> State {
        // What a crash left half written.
        if let Some(f) = file() {
            let _ = std::fs::remove_file(f.with_extension("new"));
        }
        file()
            .and_then(|f| std::fs::read(f).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or(State {
                greet: true,
                ..State::default()
            })
    }

    /// Saves it, if it isn't what was saved last: an idle window never touches the disk.
    pub fn save(&self) {
        static LAST: Mutex<Option<State>> = Mutex::new(None);
        let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
        let Some(f) = file().filter(|_| last.as_ref() != Some(self)) else {
            return;
        };
        let written = f
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| serde_json::to_vec_pretty(self).map_err(std::io::Error::other))
            // Whole or not at all: a crash halfway leaves the last good one.
            .and_then(|b| {
                let new = f.with_extension("new");
                std::fs::write(&new, b)?;
                std::fs::rename(&new, &f)
            });
        match written {
            Ok(()) => *last = Some(self.clone()),
            Err(e) => log::warn!("state {}: {e}", f.display()),
        }
    }
}

/// A folder as shown (`~/src`) to one a shell can start in.
pub fn real(folder: &str) -> PathBuf {
    match folder.strip_prefix('~') {
        Some(tail) => {
            let mut home = scute_config::store::home_dir()
                .unwrap_or_default()
                .into_os_string();
            home.push(tail);
            PathBuf::from(home)
        }
        None => PathBuf::from(folder),
    }
}
