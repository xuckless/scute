//! The design on disk: each bundled file, with the person's own changes over it. A file in the config folder holds only
//! what differs (a JSON merge patch, RFC 7386: `null` takes a key away, an array replaces the whole array), so a new
//! version's defaults still arrive. `themes.json` alone is a list laid over the shipped one by name (`put`).

use crate::{Design, Theme};
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// Every data file by its name in a setting's path (`ui/backdrop/seed`). Add a row (and a `Design` field) to add one.
pub const FILES: [(&str, &str); 6] = [
    ("themes", crate::DEFAULT_THEMES),
    ("ui", crate::DEFAULT_UI),
    ("commands", crate::DEFAULT_COMMANDS),
    ("trust", crate::DEFAULT_TRUST),
    ("icons", crate::DEFAULT_ICONS),
    ("shell", crate::DEFAULT_SHELL),
];

/// `patch` laid over `base`. A non-object base counts as `{}` (RFC 7386), so nulls in the patch
/// strip keys that were never there instead of leaking into the result.
pub fn merge(base: &Value, patch: &Value) -> Value {
    let Value::Object(patch) = patch else {
        return patch.clone();
    };
    let mut out = match base {
        Value::Object(base) => base.clone(),
        _ => Map::new(),
    };
    for (k, v) in patch {
        if v.is_null() {
            out.remove(k);
        } else {
            let under = out.get(k).cloned().unwrap_or(Value::Null);
            out.insert(k.clone(), merge(&under, v));
        }
    }
    Value::Object(out)
}

/// The patch that turns `base` into `want`; `None` when they are the same.
pub fn diff(base: &Value, want: &Value) -> Option<Value> {
    let (Value::Object(b), Value::Object(w)) = (base, want) else {
        return (base != want).then(|| want.clone());
    };
    // Null-valued keys are absent (merge removes with them), on both sides, or a null addition
    // would round-trip to nothing while diff claims a change.
    let live = |m: &Map<String, Value>| -> Map<String, Value> {
        m.iter()
            .filter(|(_, v)| !v.is_null())
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect()
    };
    let (b, w) = (live(b), live(w));
    if b == w {
        return None;
    }
    let gone = b
        .keys()
        .filter(|k| !w.contains_key(*k))
        .map(|k| (k.clone(), Value::Null));
    let changed = w
        .iter()
        .filter_map(|(k, v)| Some((k.clone(), diff(b.get(k).unwrap_or(&Value::Null), v)?)));
    Some(Value::Object(gone.chain(changed).collect::<Map<_, _>>()))
}

/// The one file laid over its defaults by name instead of as a merge patch (`FILES[0]`).
const THEMES: usize = 0;

/// One theme of the person's over `list`: a shipped name takes that theme's place, any other joins at the end.
fn put(list: &mut Vec<Value>, shipped: &Value, theme: Value) {
    let named = |v: &Value| v.get("name") == theme.get("name");
    let taken = shipped.as_array().is_some_and(|s| s.iter().any(named));
    match list.iter().position(named).filter(|_| taken) {
        Some(at) => list[at] = theme,
        None => list.push(theme),
    }
}

/// The design with the person's changes, and where they are kept.
pub struct Store {
    /// The config folder; `None` keeps everything in memory (the twin, tests).
    dir: Option<PathBuf>,
    defaults: [Value; FILES.len()],
    values: [Value; FILES.len()],
    files: [File; FILES.len()],
    /// Sections (for themes: single themes) on disk we could not take: written back as they were, so a save never
    /// drops what the person wrote, until a change of theirs to that section or theme replaces it.
    held: [Map<String, Value>; FILES.len()],
    pub design: Design,
}

/// Where one file stands against the disk; the one place its mode lives. Every (state, event) is a row of
/// `read`, `set`, `flush` and `stale`: Fine (read, set -> Dirty), Dirty (flush ok -> Fine, flush fails -> Failed),
/// Failed (set -> Dirty, flush retries), Unread (set refused; only a new `read` of a fixed file leaves it).
/// `stamp` is the file's modified time when we last read or wrote it.
#[derive(Clone, Debug, PartialEq)]
enum File {
    Fine {
        stamp: Option<SystemTime>,
    },
    /// Changed in memory and not yet written (`flush`), so a scrub doesn't write sixty times a second.
    Dirty {
        stamp: Option<SystemTime>,
    },
    /// Changed in memory; the last write failed, for this reason. The next flush tries again.
    Failed {
        stamp: Option<SystemTime>,
        reason: String,
    },
    /// The file on disk could not be read, parsed or taken whole. It stays as it is: saving a patch made from
    /// the defaults would drop what the person wrote there.
    Unread {
        stamp: Option<SystemTime>,
        reason: String,
    },
}

impl File {
    fn stamp(&self) -> Option<SystemTime> {
        match self {
            File::Fine { stamp }
            | File::Dirty { stamp }
            | File::Failed { stamp, .. }
            | File::Unread { stamp, .. } => *stamp,
        }
    }

    fn pending(&self) -> bool {
        matches!(self, File::Dirty { .. } | File::Failed { .. })
    }
}

/// A variable's value as a folder; unset, empty and relative are the same (the XDG spec: a relative
/// value is invalid, and honouring it would make the folder depend on the launch directory).
fn var(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
}

/// Where people's own programs are besides the app's PATH, under home (or absolute): an app started from the
/// launcher has the session's PATH, without what a shell's startup files add, so their Starship looked missing.
pub const USER_BINS: &[&str] = &[
    ".local/bin",
    "bin",
    ".cargo/bin",
    "/opt/homebrew/bin",
    "/usr/local/bin",
];

/// A program on PATH or in [`USER_BINS`]: an executable file, as a shell would resolve it (a data file named
/// `starship` on PATH is not their Starship).
pub fn program(name: &str) -> Option<PathBuf> {
    let name = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    let path = std::env::var_os("PATH").unwrap_or_default();
    let home = home_dir();
    std::env::split_paths(&path)
        .chain(
            home.iter()
                .flat_map(|h| USER_BINS.iter().map(|d| h.join(d))),
        )
        .map(|d| d.join(&name))
        .find(|p| {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt as _;
                p.metadata()
                    .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
            }
            #[cfg(not(unix))]
            {
                p.is_file()
            }
        })
}

/// The `rex` program, else the first of `places` that is there: where Rex's app or installer keeps it, which the
/// app's PATH doesn't have. A place may start with a variable (`$ProgramFiles/…`).
pub fn rex_program(places: &[String]) -> Option<PathBuf> {
    program("rex").or_else(|| {
        places
            .iter()
            .filter_map(|p| match p.strip_prefix('$') {
                Some(p) => p
                    .split_once('/')
                    .and_then(|(v, rest)| Some(var(v)?.join(rest))),
                None => Some(PathBuf::from(p)),
            })
            .find(|p| p.is_file())
    })
}

/// Where `path` really is, spelled as a person would. Windows answers in a form of its own (`\\?\C:\…`) that players,
/// browsers and people don't read.
pub fn real_path(path: &Path) -> std::io::Result<PathBuf> {
    let real = std::fs::canonicalize(path)?;
    Ok(real
        .to_str()
        .map_or_else(|| real.clone(), |p| plain(p).into()))
}

/// The longest path Windows takes in its plain spelling.
const PLAIN_MAX: usize = 260;

fn plain(path: &str) -> String {
    match path.strip_prefix(r"\\?\") {
        Some(rest) if rest.len() < PLAIN_MAX => match rest.strip_prefix(r"UNC\") {
            Some(share) => format!(r"\\{share}"),
            None if rest.as_bytes().get(1) == Some(&b':') => rest.to_owned(),
            None => path.to_owned(),
        },
        _ => path.to_owned(),
    }
}

/// The person's home folder: `$HOME`, or `%USERPROFILE%` on Windows.
pub fn home_dir() -> Option<PathBuf> {
    var(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
}

/// Where each kind of file goes: (XDG variable, folder under home when it isn't set, Windows variable). One row per
/// kind; the app's own folder is `scute` inside it.
const FOLDERS: [(&str, &str, &str); 4] = [
    ("XDG_CONFIG_HOME", ".config", "APPDATA"),
    ("XDG_DATA_HOME", ".local/share", "LOCALAPPDATA"),
    ("XDG_STATE_HOME", ".local/state", "LOCALAPPDATA"),
    ("XDG_CACHE_HOME", ".cache", "LOCALAPPDATA"),
];

fn folder(row: usize) -> Option<PathBuf> {
    let (xdg, under_home, windows) = FOLDERS[row];
    let base = if cfg!(windows) {
        var(windows)
    } else {
        var(xdg).or_else(|| home_dir().map(|h| h.join(under_home)))
    };
    base.map(|d| d.join("scute"))
}

/// The names this app's folders had before, newest first: each is moved to `scute` once, when `scute` isn't there yet.
const FORMER: &[&str] = &["seesaw"];

/// Moves the folders of an older name to today's, once, before anything reads them; what moved, for the log.
pub fn move_former_folders() -> Vec<String> {
    (0..FOLDERS.len())
        .filter_map(|row| {
            let now = folder(row)?;
            move_former(now.parent()?, now.file_name()?.to_str()?)
        })
        .collect()
}

/// Under `base`, moves the first former name's folder to `name` when only the former exists. Sheldon keeps absolute
/// paths into its data folder (its lock file and the script it writes), so those are rewritten to the new place.
pub fn move_former(base: &Path, name: &str) -> Option<String> {
    let new = base.join(name);
    let old = FORMER.iter().map(|f| base.join(f)).find(|o| o.is_dir())?;
    if new.exists() {
        return None;
    }
    if let Err(e) = std::fs::rename(&old, &new) {
        return Some(format!(
            "{} could not move to {}: {e}",
            old.display(),
            new.display()
        ));
    }
    let (from, to) = (old.to_string_lossy(), new.to_string_lossy());
    for dir in KIT_ENV.iter().map(|(_, d)| new.join(KIT_DIR).join(d)) {
        for file in std::fs::read_dir(&dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
        {
            if let Ok(text) = std::fs::read_to_string(&file)
                && text.contains(&*from)
            {
                let _ = write_atomic(&file, text.replace(&*from, &to).as_bytes());
            }
        }
    }
    Some(format!("{} moved to {}", old.display(), new.display()))
}

/// The app's config folder: `$XDG_CONFIG_HOME/scute`, `~/.config/scute`, or `%APPDATA%\scute`.
pub fn config_dir() -> Option<PathBuf> {
    folder(0)
}

/// `$XDG_DATA_HOME/scute`, `~/.local/share/scute`, or `%LOCALAPPDATA%\scute`.
pub fn data_dir() -> Option<PathBuf> {
    folder(1)
}

/// The shell kit's folder under `data_dir()`, the file whose presence turns it on, its programs, and the environment
/// it gives a shell (each a path inside the kit folder). One table for the app, the sessions and the plugin install.
pub const KIT_DIR: &str = "kit";
pub const KIT_ON: &str = "on";
pub const KIT_BIN: &str = "bin";
pub const KIT_ENV: [(&str, &str); 3] = [
    ("STARSHIP_CONFIG", "starship.toml"),
    ("SHELDON_CONFIG_DIR", "sheldon"),
    ("SHELDON_DATA_DIR", "sheldon-data"),
];

/// The chosen prompt (`shell.json` `preset`) under `data_dir()`: the app writes it, the shells read it.
pub const PROMPT_FILE: &str = "shell/prompt";

/// The colours of the prompt's blocks (`Roles::blocks`) beside it, read by the shells before each prompt.
pub const COLOURS_FILE: &str = "shell/colours";

/// The Starship preset a Starship with no config is pointed at, in the same colours.
pub const AGNOSTER_FILE: &str = "shell/starship/agnoster.toml";

/// `$XDG_STATE_HOME/scute`, `~/.local/state/scute`, or `%LOCALAPPDATA%\scute`.
pub fn state_dir() -> Option<PathBuf> {
    folder(2)
}

/// `$XDG_CACHE_HOME/scute`, `~/.cache/scute`, or `%LOCALAPPDATA%\scute`.
pub fn cache_dir() -> Option<PathBuf> {
    folder(3)
}

/// The program a new pane runs: `$SHELL`, else PowerShell on Windows and `/bin/sh` elsewhere.
pub fn default_shell() -> String {
    std::env::var("SHELL")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| {
            if cfg!(windows) {
                "powershell.exe"
            } else {
                "/bin/sh"
            }
            .into()
        })
}

/// What a design can't be though every file parses, and the words that refuse it (shown on the setting's row). A row
/// per rule: add one here, never a check where a value is used.
const CANNOT: &[(fn(&Design) -> bool, &str)] = &[
    (|d| d.themes.is_empty(), "at least one theme is needed"),
    (
        |d| !(d.ui.grid.is_finite() && d.ui.grid > 0.),
        "the grid must be more than 0",
    ),
    (
        |d| !(d.icons.grid.is_finite() && d.icons.grid > 0.),
        "the icons' grid must be more than 0",
    ),
    (
        |d| !d.ui.fit.steps.iter().all(|[_, k]| k.is_finite() && *k > 0.),
        "every step's size must be more than 0",
    ),
    (
        |d| !(d.ui.fit.least.is_finite() && d.ui.fit.least > 0.),
        "the smallest size must be more than 0",
    ),
    (
        |d| !(d.ui.fit.most.is_finite() && d.ui.fit.most >= d.ui.fit.least),
        "the biggest size must be at least the smallest",
    ),
    (
        |d| d.ui.tabs.rail_max < d.ui.tabs.rail_min,
        "the rail's narrowest must not exceed its widest",
    ),
    (
        |d| {
            d.commands.values().any(|c| {
                c.flags
                    .values()
                    .any(|f| matches!((f.min, f.max), (Some(lo), Some(hi)) if lo > hi))
            })
        },
        "a flag's smallest must not exceed its biggest",
    ),
    (
        |d| d.shell.tools.iter().any(|t| !crate::tool_name_ok(&t.name)),
        "a tool's name must be one plain folder name",
    ),
    (
        |d| {
            d.shell.tools.iter().any(|t| {
                t.assets.values().any(|a| {
                    a.sha256.len() != 64
                        || !a
                            .sha256
                            .bytes()
                            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
                })
            })
        },
        "a tool's pinned hash must be 64 lowercase hex digits",
    ),
    (
        |d| {
            d.shell
                .plugins
                .iter()
                .any(|p| !crate::tool_name_ok(&p.name))
        },
        "a plugin's name must be one plain word",
    ),
];

/// Whether `v` nests past where the file parser would have stopped it (128): values built in code
/// can be far deeper, and merge/diff/walk recurse over them. Iterative, so asking is safe.
fn too_deep(v: &Value) -> bool {
    let mut stack = vec![(v, 0usize)];
    while let Some((value, depth)) = stack.pop() {
        if depth > 128 {
            return true;
        }
        match value {
            Value::Array(a) => a.iter().for_each(|x| stack.push((x, depth + 1))),
            Value::Object(m) => m.values().for_each(|x| stack.push((x, depth + 1))),
            _ => {}
        }
    }
    false
}

/// A number past what the design's `f32`s hold: it would turn into infinity there.
fn too_big(v: &Value) -> bool {
    match v {
        Value::Number(n) => n.as_f64().is_some_and(|f| f.abs() > f64::from(f32::MAX)),
        Value::Array(a) => a.iter().any(too_big),
        Value::Object(m) => m.values().any(too_big),
        Value::Null | Value::Bool(_) | Value::String(_) => false,
    }
}

pub(crate) fn build(values: &[Value; FILES.len()]) -> Result<Design, serde_json::Error> {
    use serde::de::Error as _;
    if values.iter().any(too_big) {
        return Err(serde_json::Error::custom("a number too large"));
    }
    let [themes, ui, commands, trust, icons, shell] = values.clone();
    let design = Design {
        themes: serde_json::from_value(themes)?,
        ui: serde_json::from_value(ui)?,
        commands: serde_json::from_value(commands)?,
        trust: serde_json::from_value(trust)?,
        icons: serde_json::from_value(icons)?,
        shell: serde_json::from_value(shell)?,
    };
    match CANNOT.iter().find(|(cannot, _)| cannot(&design)) {
        Some((_, why)) => Err(serde_json::Error::custom(why)),
        None => Ok(design),
    }
}

impl Store {
    /// The defaults with the files in `dir` over them. A file that doesn't parse, or a section that asks for something a
    /// setting can't be, is left out (never overwritten until the next change) and named in the list.
    pub fn load(dir: Option<PathBuf>) -> Result<(Store, Vec<String>), serde_json::Error> {
        let mut defaults = std::array::from_fn(|_| Value::Null);
        for (value, (_, text)) in defaults.iter_mut().zip(FILES) {
            *value = serde_json::from_str(text)?;
        }
        let mut store = Store {
            dir,
            values: defaults.clone(),
            design: build(&defaults)?,
            defaults,
            files: std::array::from_fn(|_| File::Fine { stamp: None }),
            held: std::array::from_fn(|_| Map::new()),
        };
        let bad = store.read();
        Ok((store, bad))
    }

    fn file(&self, i: usize) -> Option<PathBuf> {
        Some(self.dir.as_ref()?.join(format!("{}.json", FILES[i].0)))
    }

    /// Whether file `i` changed on disk since we last read or wrote it. With a change of ours waiting, only a file
    /// someone wrote counts: nothing there, or a folder in the way, is for the write to make or to report.
    fn changed(&self, i: usize) -> bool {
        self.file(i).is_some_and(|p| {
            stamp(&p) != self.files[i].stamp() && (!self.files[i].pending() || p.is_file())
        })
    }

    /// Reads again every file that changed on disk, over a change of ours to it still waiting to be written; the list names the ones left out, and each of those becomes `Unread` until it is fixed.
    pub fn read(&mut self) -> Vec<String> {
        let mut bad = Vec::new();
        for i in 0..FILES.len() {
            let Some(path) = self.file(i) else { break };
            // Only what changed: another file's change still waiting to be written stays.
            if !self.changed(i) {
                continue;
            }
            let stamp = stamp(&path);
            self.held[i] = Map::new();
            // Why the whole file can't be taken; a bad section is only held, not this.
            let unread: Option<String> = 'one: {
                // Only a missing file means "no patch yet". An unreadable one is named and held, so a later
                // save can never silently overwrite what we failed to read.
                let text = match std::fs::read_to_string(&path) {
                    Ok(t) => t,
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
                    Err(e) => break 'one Some(format!("{}: {e}", path.display())),
                };
                let text = text
                    .strip_prefix('\u{feff}')
                    .map(str::to_owned)
                    .unwrap_or(text);
                let patch = if text.trim().is_empty() {
                    Ok(Value::Object(Map::new()))
                } else {
                    serde_json::from_str::<Value>(&text)
                };
                let patch = match patch {
                    Ok(p) => p,
                    Err(e) => break 'one Some(format!("{}: {e}", path.display())),
                };
                if i == THEMES {
                    // Theme by theme, so one that can't be costs only itself. `{}` is an empty file.
                    let themes = match patch {
                        Value::Array(themes) => themes,
                        Value::Object(o) if o.is_empty() => Vec::new(),
                        _ => break 'one Some(format!("{}: not a list of themes", path.display())),
                    };
                    let mut list = self.defaults[i].as_array().cloned().unwrap_or_default();
                    let _ = self.take(i, Value::Array(list.clone()));
                    for (n, theme) in themes.into_iter().enumerate() {
                        let mut next = list.clone();
                        put(&mut next, &self.defaults[i], theme.clone());
                        match self.take(i, Value::Array(next.clone())) {
                            Ok(()) => list = next,
                            Err(e) => {
                                bad.push(format!("{} theme {}: {e}", path.display(), n + 1));
                                self.held[i].insert(n.to_string(), theme);
                            }
                        }
                    }
                    break 'one None;
                }
                let Value::Object(sections) = patch else {
                    break 'one self
                        .take(i, patch)
                        .err()
                        .map(|e| format!("{}: {e}", path.display()));
                };
                // Section by section from the defaults, so one value that can't be costs only its own section.
                let mut value = self.defaults[i].clone();
                let whole = merge(&value, &Value::Object(sections.clone()));
                if sections.is_empty() || self.take(i, whole).is_err() {
                    for (name, section) in sections {
                        let next = merge(
                            &value,
                            &Value::Object(Map::from_iter([(name.clone(), section.clone())])),
                        );
                        match self.take(i, next.clone()) {
                            Ok(()) => value = next,
                            Err(e) => {
                                bad.push(format!("{} {name}: {e}", path.display()));
                                self.held[i].insert(name, section);
                            }
                        }
                    }
                    let _ = self.take(i, value);
                }
                None
            };
            self.files[i] = match unread {
                Some(reason) => {
                    bad.push(reason.clone());
                    File::Unread { stamp, reason }
                }
                None => File::Fine { stamp },
            };
        }
        bad
    }

    /// Whether a file changed on disk since we last read or wrote it (then `read` again).
    pub fn stale(&self) -> bool {
        (0..FILES.len()).any(|i| self.changed(i))
    }

    /// Why the last write of a changed file failed, `None` when nothing is waiting on a failed write. Show it in
    /// place in settings; the next `flush` tries again.
    pub fn save_failure(&self) -> Option<&str> {
        self.files.iter().find_map(|f| match f {
            File::Failed { reason, .. } => Some(reason.as_str()),
            File::Fine { .. } | File::Dirty { .. } | File::Unread { .. } => None,
        })
    }

    fn take(&mut self, i: usize, value: Value) -> Result<(), String> {
        let old = std::mem::replace(&mut self.values[i], value);
        match build(&self.values) {
            Ok(design) => {
                self.design = design;
                Ok(())
            }
            Err(e) => {
                self.values[i] = old;
                Err(e.to_string())
            }
        }
    }

    /// The value at `path` (`ui/backdrop/seed`) as it is now; a file's name alone is the whole file.
    pub fn get(&self, path: &str) -> Option<&Value> {
        let (i, rest) = split(path)?;
        self.values[i].pointer(&rest)
    }

    /// The value at `path` as shipped; `None` for something the person added.
    pub fn default(&self, path: &str) -> Option<&Value> {
        let (i, rest) = split(path)?;
        self.defaults[i].pointer(&rest)
    }

    /// Puts `value` at `path`, to be saved by the next `flush` (or when the store goes). Refused, with the reason, when the design can't hold it. `null` takes an object's
    /// key away; a key that isn't there yet is added.
    pub fn set(&mut self, path: &str, value: Value) -> Result<(), String> {
        if too_deep(&value) {
            return Err(format!("{path} is nested too deep"));
        }
        let (i, rest) = split(path).ok_or_else(|| format!("no setting at {path}"))?;
        if let File::Unread { reason, .. } = &self.files[i] {
            return Err(format!("{}.json must be fixed first: {reason}", FILES[i].0));
        }
        let mut whole = self.values[i].clone();
        match rest.rsplit_once('/') {
            None => whole = value,
            Some((parent, key)) => {
                let key = key.replace("~1", "/").replace("~0", "~");
                match whole.pointer_mut(parent) {
                    Some(Value::Object(m)) if value.is_null() => {
                        m.remove(&key);
                    }
                    Some(Value::Object(m)) => {
                        m.insert(key, value);
                    }
                    Some(Value::Array(a)) => match key.parse::<usize>() {
                        Ok(n) if n < a.len() && value.is_null() => {
                            a.remove(n);
                        }
                        Ok(n) if n < a.len() => a[n] = value,
                        Ok(n) if n == a.len() && !value.is_null() => a.push(value),
                        _ => return Err(format!("no item {key} at {path}")),
                    },
                    _ => return Err(format!("no setting at {path}")),
                }
            }
        }
        // A whole list of themes is laid over the shipped ones; a change inside it must leave them where they are.
        if i == THEMES
            && let Value::Array(themes) = &whole
        {
            let mut laid = self.defaults[i].as_array().cloned().unwrap_or_default();
            for theme in themes {
                put(&mut laid, &self.defaults[i], theme.clone());
            }
            let laid = Value::Array(laid);
            if rest.is_empty() {
                whole = laid;
            } else if laid != whole {
                return Err(
                    "shipped themes keep their names and places; duplicate one to make your own"
                        .into(),
                );
            }
        }
        let section = rest
            .trim_start_matches('/')
            .split('/')
            .next()
            .filter(|s| !s.is_empty())
            .map(|s| s.replace("~1", "/").replace("~0", "~"));
        // Held themes are found by name, which the change may take away: ask before it.
        let theme = section
            .as_ref()
            .filter(|_| i == THEMES)
            .and_then(|n| self.values[i].pointer(&format!("/{n}/name")).cloned());
        self.take(i, whole)?;
        // The person's change to a held section replaces what was held there (all of them, for the whole file).
        match section {
            Some(_) if i == THEMES => self.held[i].retain(|_, t| t.get("name") != theme.as_ref()),
            Some(section) => {
                self.held[i].remove(&section);
            }
            None => self.held[i].clear(),
        }
        self.files[i] = File::Dirty {
            stamp: self.files[i].stamp(),
        };
        Ok(())
    }

    /// Writes every file changed since the last flush. A file that fails to save becomes `Failed` (see `save_failure`)
    /// and is tried again by the next flush (or drop); the others are still written. Returns the first failure.
    pub fn flush(&mut self) -> Result<(), String> {
        let mut first = Ok(());
        for i in 0..FILES.len() {
            // A file edited since we read it is never written over: the next `read` takes the edit.
            if !self.files[i].pending() || self.changed(i) {
                continue;
            }
            let stamp = self.files[i].stamp();
            self.files[i] = match self.save(i) {
                Ok(stamp) => File::Fine { stamp },
                Err(reason) => {
                    first = first.and(Err(reason.clone()));
                    File::Failed { stamp, reason }
                }
            };
        }
        first
    }

    /// Back to the shipped value at `path` (a file, a section or one setting).
    pub fn reset(&mut self, path: &str) -> Result<(), String> {
        let shipped = self.default(path).cloned().unwrap_or(Value::Null);
        self.set(path, shipped)
    }

    /// Writes file `i`; the new stamp.
    fn save(&self, i: usize) -> Result<Option<SystemTime>, String> {
        let Some(path) = self.file(i) else {
            return Ok(None);
        };
        let mut patch = if i == THEMES {
            // Compared as themes, not as text: `#FFF000` and `fff000` are one colour.
            let shipped: Vec<Theme> = serde_json::from_value(self.defaults[i].clone())
                .map_err(|e| format!("{}: {e}", path.display()))?;
            let values = self.values[i].as_array().into_iter().flatten();
            Value::Array(
                values
                    .zip(&self.design.themes)
                    .filter(|(_, t)| !shipped.contains(t))
                    .map(|(v, _)| v.clone())
                    .collect(),
            )
        } else {
            diff(&self.defaults[i], &self.values[i]).unwrap_or(Value::Object(Map::new()))
        };
        match &mut patch {
            Value::Object(sections) => sections.extend(self.held[i].clone()),
            Value::Array(themes) => {
                let held: Vec<Value> = self.held[i]
                    .values()
                    .filter(|h| !themes.iter().any(|t| t.get("name") == h.get("name")))
                    .cloned()
                    .collect();
                themes.extend(held);
            }
            _ => {}
        }
        write_atomic(&path, format!("{patch:#}\n").as_bytes())
            .map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(stamp(&path))
    }
}

/// Writes `bytes` to `path` so a crash never leaves half a file: beside it, then renamed over it. A symlink is
/// followed (the link stays a link, its target changes), the old file's permissions carry over, and a failed
/// write leaves no temp file behind.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write as _;
    let target = match std::fs::canonicalize(path) {
        Ok(real) => real,
        // Not there yet: a link to it is still followed, so the link stays one.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let mut at = path.to_path_buf();
            // As many links as Linux follows before it calls it a loop.
            for _ in 0..40 {
                let Ok(to) = std::fs::read_link(&at) else {
                    break;
                };
                at = at.parent().map_or_else(|| to.clone(), |d| d.join(&to));
            }
            at
        }
        Err(e) => return Err(e),
    };
    if let Some(dir) = target.parent() {
        std::fs::create_dir_all(dir)?;
    }
    // A name of this write's own: two Scutes saving one file at once would otherwise write into each other's.
    static WRITES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let write = WRITES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let mut name = target.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".{}-{write}.new", std::process::id()));
    let fresh = target.with_file_name(name);
    let put = || -> std::io::Result<()> {
        let mut file = std::fs::File::create(&fresh)?;
        if let Ok(old) = std::fs::metadata(&target) {
            file.set_permissions(old.permissions())?;
        }
        file.write_all(bytes)?;
        file.sync_all()?;
        std::fs::rename(&fresh, &target)
    };
    put().inspect_err(|_| {
        let _ = std::fs::remove_file(&fresh);
    })
}

impl Drop for Store {
    fn drop(&mut self) {
        if let Err(e) = self.flush() {
            log::warn!("settings not saved: {e}");
        }
    }
}

fn split(path: &str) -> Option<(usize, String)> {
    let (file, rest) = path
        .split_once('/')
        .map_or((path, String::new()), |(f, r)| (f, format!("/{r}")));
    Some((FILES.iter().position(|(n, _)| *n == file)?, rest))
}

fn stamp(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).ok()?.modified().ok()
}

#[cfg(test)]
mod tests {
    use super::plain;

    #[test]
    fn a_windows_path_reads_plainly() {
        let long = format!(r"\\?\C:\{}", "a".repeat(300));
        for (path, want) in [
            (r"\\?\C:\a b\film.mp4", r"C:\a b\film.mp4"),
            (r"\\?\UNC\box\films\a.mp4", r"\\box\films\a.mp4"),
            // Neither has another spelling.
            (r"\\?\Volume{1b3}\a.mp4", r"\\?\Volume{1b3}\a.mp4"),
            (&long, &long),
            (r"C:\film.mp4", r"C:\film.mp4"),
            ("/home/me/film.mp4", "/home/me/film.mp4"),
        ] {
            assert_eq!(plain(path), want, "{path}");
        }
    }
}
