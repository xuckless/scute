//! What the window was like when it closed (its size, the rail, the tabs with their folders, names and splits), kept
//! in a state file of its own in the state folder, apart from the settings.

use serde::{Deserialize, Deserializer, Serialize};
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
    /// All of a tab in a Rex session opened whole: the session's id, and the panes until Rex says how it is now.
    Whole(String, Box<Saved>),
}

impl Saved {
    /// The same panes and folders, with new shells.
    pub fn anew(self) -> Saved {
        let all = |kids: Vec<(f32, Saved)>| kids.into_iter().map(|(w, k)| (w, k.anew())).collect();
        match self {
            Saved::Pane(dir) | Saved::Shell(dir, ..) => Saved::Pane(dir),
            Saved::Across(kids) => Saved::Across(all(kids)),
            Saved::Down(kids) => Saved::Down(all(kids)),
            Saved::Whole(_, panes) => panes.anew(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedTab {
    /// The name given by hand, if one was.
    pub name: Option<String>,
    pub panes: Saved,
}

/// How the window stood on its screen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Mode {
    #[default]
    Windowed,
    Maximized,
    Fullscreen,
}

fn mode<'de, D: Deserializer<'de>>(from: D) -> Result<Mode, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Written {
        Maximized(bool),
        Mode(Mode),
    }
    Ok(match Written::deserialize(from)? {
        Written::Maximized(true) => Mode::Maximized,
        Written::Maximized(false) => Mode::Windowed,
        Written::Mode(mode) => mode,
    })
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    /// The window's size, logical px (its size before, while maximized).
    pub window: Option<[f32; 2]>,
    /// Read from `maximized`, a yes or no, in a state saved by an older Scute.
    #[serde(alias = "maximized", deserialize_with = "mode")]
    pub mode: Mode,
    /// The newest news seen (`settings.json` `welcome.news`); none for a new person, who gets the welcome. A state an
    /// older Scute saved has no such key: that person knows Scute, and none of the news.
    #[serde(default = "older")]
    pub seen: Option<String>,
    pub rail: Option<f32>,
    #[serde(deserialize_with = "tabs")]
    pub tabs: Vec<SavedTab>,
    pub active: usize,
    /// Folders lately worked in, newest first.
    pub folders: Vec<String>,
}

fn older() -> Option<String> {
    Some(String::new())
}

/// The tabs that read: one of a kind this version doesn't know (a newer Scute's) is left out alone.
fn tabs<'de, D: Deserializer<'de>>(from: D) -> Result<Vec<SavedTab>, D::Error> {
    let all = Vec::<serde_json::Value>::deserialize(from)?;
    let read = |t| serde_json::from_value(t).inspect_err(|e| log::warn!("a saved tab: {e}"));
    Ok(all.into_iter().filter_map(|t| read(t).ok()).collect())
}

/// `state.json` in the state folder.
fn file() -> Option<PathBuf> {
    scute_config::store::state_dir().map(|d| d.join("state.json"))
}

impl State {
    /// What a window opened beside another starts as: empty, and with nothing to greet or tell, as the first one did.
    pub fn beside() -> State {
        State {
            seen: Some(crate::settings::meta().welcome.newest().to_owned()),
            ..State::default()
        }
    }

    /// The state as last saved; empty when there is none or it doesn't read.
    pub fn load() -> State {
        // What a crash left half written.
        if let Some(f) = file() {
            let _ = std::fs::remove_file(f.with_extension("new"));
        }
        file()
            .and_then(|f| std::fs::read(f).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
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

#[cfg(test)]
mod tests {
    use super::{Mode, Saved, State};
    use serde_json::json;

    #[test]
    fn how_the_window_stood_reads_back() {
        // what the file says, how the window opens
        let rows = [
            (json!({}), Mode::Windowed),
            (json!({"mode": "maximized"}), Mode::Maximized),
            (json!({"mode": "fullscreen"}), Mode::Fullscreen),
            (json!({"maximized": true}), Mode::Maximized),
            (json!({"maximized": false}), Mode::Windowed),
        ];
        for (file, mode) in rows {
            let state: State = serde_json::from_value(file.clone()).expect("a state file");
            assert_eq!(state.mode, mode, "{file}");
        }
    }

    #[test]
    fn a_state_file_reads_and_writes_by_its_tabs() {
        let shell = json!({"shell": ["~", "session:1", "block:1"]});
        let plain = json!({"name": "a", "panes": {"across": [[1.0, shell], [2.0, {"pane": "~"}]]}});
        let whole = json!({"name": null, "panes": {"whole": ["session:1", shell]}});
        let newer = json!({"name": null, "panes": {"hologram": ["~", 3]}});
        // what, the file's tabs, those that read and are written again
        let rows = [
            ("today's", vec![plain.clone()], vec![plain.clone()]),
            ("a whole session", vec![whole.clone()], vec![whole.clone()]),
            (
                "a kind unknown here",
                vec![plain.clone(), newer, whole.clone()],
                vec![plain, whole],
            ),
        ];
        for (what, tabs, kept) in rows {
            let file = json!({"seen": "a", "tabs": tabs, "active": 1, "folders": ["~"]});
            let state: State = serde_json::from_value(file).expect(what);
            assert_eq!(
                (state.seen.as_deref(), state.active),
                (Some("a"), 1),
                "{what}"
            );
            let written = serde_json::to_value(&state).expect(what);
            assert_eq!(written["tabs"], json!(kept), "{what}");
        }
        let whole = Saved::Whole("session:1".into(), Saved::Pane("~".into()).into());
        assert_eq!(whole.anew(), Saved::Pane("~".into()));
    }
}
