//! Where a terminal's program runs: a Rex server, or a local PTY when there is no Rex.
//! Either way a pane is two channels: bytes and size changes in, program output and events out.

mod forward;
mod kill;
mod local;
mod prefer;
mod remote;
mod rex;
mod wire;

pub use forward::{end_forwards, reach};
pub use local::install_zsh;
use prefer::rex_program;
pub use prefer::{Prefer, Server, prefer, rex_server, stop_rex};
pub use remote::{Colours, Entry, Listing, Owner, Remote, SessionRow, Status, command_lines};
pub use rex::{Block, Link, New, Notice, blocks, default_socket};
use std::path::PathBuf;
pub use wire::{Change, Flavor, Layout, Window, windows};

/// Most messages a pane's output channel holds (each of at most 64 KiB) before whoever fills it waits: a flood
/// (`cat /dev/urandom`) slows the program down instead of growing memory. And most inputs a pane's input channel holds.
pub(crate) const OUT_CAP: usize = 64;
pub(crate) const IN_CAP: usize = 1024;

/// How the Rex client paces itself. The app fills it from `ui.json` `rex`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tuning {
    /// Waits before each reconnect attempt, ms; the last one repeats.
    pub backoff_ms: Vec<u64>,
    /// Attempts before a pane gives up and shows it is gone.
    pub attempts: u32,
    /// How long sizes gather before one resize goes to Rex, ms.
    pub resize_batch_ms: u64,
    /// How often we ping the server, ms (the server pings every 120 s).
    pub ping_ms: u64,
    /// Silence after which the control connection counts as dropped, ms.
    pub silence_ms: u64,
    /// How long the first connection may take before we use a local shell, ms.
    pub connect_ms: u64,
}

impl Default for Tuning {
    fn default() -> Self {
        Tuning {
            backoff_ms: vec![100, 250, 500, 1000, 2000, 5000],
            attempts: 60,
            resize_batch_ms: 25,
            ping_ms: 120_000,
            silence_ms: 400_000,
            connect_ms: 3000,
        }
    }
}

/// How a pane's connection to where its program runs is doing. A local PTY is always connected.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkState {
    Connected,
    /// Lost; trying again (attempt counts from 1).
    Reconnecting {
        attempt: u32,
    },
    /// Given up, with why.
    Gone(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Backend {
    /// A shell on this machine (`$SHELL`), or the given program and its words.
    /// `cwd` is where it starts (home when `None`).
    Local {
        command: Vec<String>,
        cwd: Option<PathBuf>,
    },
    /// A Rex server at a Unix socket, and the session with `label` (or that id).
    Rex {
        socket: PathBuf,
        label: String,
        on: On,
        tuning: Tuning,
    },
}

/// Which terminal of a Rex session to show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum On {
    /// Its focused block; the session is made if missing.
    Focused,
    /// This block, which must be there.
    Block(String),
    /// A new session's, with the first free label (`scute`, `scute-2`, ...): never a shell already running. Its
    /// shell starts in `cwd`, at home when `None`.
    Fresh { cwd: Option<PathBuf> },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Input {
    /// Keys, pastes and terminal replies, already encoded.
    Bytes(Vec<u8>),
    Resize {
        cols: u16,
        rows: u16,
        cell_w: u16,
        cell_h: u16,
    },
    /// This window is in front: take the terminal back (its size follows the client that owns it). Rex only.
    Claim,
    /// Which program is in front: a local PTY answers with an `Output::Event` named `foreground`, its command line
    /// as a JSON array (Linux). A Rex pane asks its block's `process` instead.
    Look,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Output {
    Bytes(Vec<u8>),
    /// The Rex data connection's nonce, which marks Rex's own messages in the stream. Comes before any bytes.
    Nonce(u64),
    /// A Rex block event, such as `program_status_changed`, `pwd_changed` or `bell`.
    Event {
        name: String,
        payload: serde_json::Value,
    },
    /// The connection to where the program runs changed: dropped, back, or gone for good.
    Link(LinkState),
    Exited(Option<i32>),
    /// The pane is gone; no more output follows.
    Closed(String),
    /// Typing that never reached the program: Rex was away too long, the hold was full, or a write got no good
    /// answer (and Rex may have run it, so it is not sent again). Tell the person in place.
    InputLost {
        bytes: usize,
    },
}

/// How ending a pane's program went.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Killed {
    Closed,
    /// It had ended already.
    AlreadyGone,
    Failed(String),
}

/// Who answers the program's terminal queries: Rex answers for its own terminals, a local PTY needs us to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answers {
    Us,
    Server,
}

pub struct Pane {
    pub input: async_channel::Sender<Input>,
    pub output: async_channel::Receiver<Output>,
    pub answers: Answers,
    /// Where it runs, for the tab: `local`, or the Rex session's label.
    pub place: String,
    /// The Rex block behind the pane, for files, status and the rest; `None` for a local shell.
    pub remote: Option<Remote>,
    /// A local shell's process, until it exits.
    pub pid: Option<i32>,
}

impl Pane {
    /// Ends the pane's shell and every program in it. The answer comes when they are gone, for whoever waits.
    pub fn kill(&self) -> std::sync::mpsc::Receiver<Killed> {
        let (done, gone) = std::sync::mpsc::channel();
        match (self.remote.clone(), self.pid) {
            (Some(r), _) => match rex::runtime() {
                Ok(rt) => {
                    rt.spawn(async move {
                        let _ = done.send(r.kill().await);
                    });
                }
                Err(e) => {
                    let _ = done.send(Killed::Failed(e.to_string()));
                }
            },
            // On a thread of its own: it reads every process there is, and the window doesn't wait for it.
            (None, Some(pid)) => {
                std::thread::spawn(move || {
                    kill::kill_tree(pid);
                    let _ = done.send(Killed::Closed);
                });
            }
            (None, None) => {
                let _ = done.send(Killed::AlreadyGone);
            }
        }
        gone
    }
}

/// A local shell ends with its pane, everything in it too; its own threads can't do that while one is stuck writing to
/// it. A Rex block runs on: only `kill` closes one.
impl Drop for Pane {
    fn drop(&mut self) {
        if self.remote.is_none() && self.pid.is_some() {
            drop(self.kill());
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("I/O: {0}")]
    Io(#[from] std::io::Error),
    #[error("WebSocket: {0}")]
    Ws(#[from] tokio_tungstenite::tungstenite::Error),
    #[error("Rex said {code}: {message}")]
    Rex { code: String, message: String },
    #[error("Rex protocol: {0}")]
    Protocol(String),
    /// A data handshake REJECT, with its reason byte.
    #[error("Rex refused the data connection (reason {0})")]
    Refused(u8),
    /// Why another machine's Rex can't be reached, in ssh's or Rex's own words.
    #[error("{0}")]
    Unreachable(String),
    #[error("PTY: {0}")]
    Pty(String),
}

/// Start a pane of `cols` × `rows`. Returns once the program runs and output can flow: a server may take its time, so
/// never call it (or `open_first`) on a window's thread.
pub fn open(backend: &Backend, cols: u16, rows: u16) -> Result<Pane, Error> {
    match backend {
        Backend::Local { command, cwd } => local::open(command, cwd.as_deref(), cols, rows),
        Backend::Rex {
            socket,
            label,
            on,
            tuning,
        } => rex::open(socket, label, on, cols, rows, tuning),
    }
}

/// The first of `backends` that opens: a shell still running in Rex, say, then a new one there, then a local one.
pub fn open_first(backends: &[Backend], cols: u16, rows: u16) -> Result<Pane, Error> {
    let mut why = Error::Unreachable("nothing to open".into());
    for b in backends {
        match open(b, cols, rows) {
            Ok(pane) => return Ok(pane),
            Err(e) => {
                log::warn!("not opened ({e}): {b:?}");
                why = e;
            }
        }
    }
    Err(why)
}

/// Whether there is a `rex` program on the `PATH`, where Rex's own script puts it for one person, or at one of
/// the places the settings name (`Prefer::places`).
pub fn rex_installed() -> bool {
    rex_program().is_some()
}

/// Starts this machine's Rex server with its documented command, `rex server start`, and waits for it.
pub fn start_rex() -> Result<(), Error> {
    let rex = rex_program().unwrap_or_else(|| "rex".into());
    let done = std::process::Command::new(rex)
        .args(["server", "start"])
        .stdin(std::process::Stdio::null())
        .output()?;
    if done.status.success() {
        return Ok(());
    }
    let why = String::from_utf8_lossy(&done.stderr).trim().to_owned();
    Err(Error::Unreachable(why))
}

/// A host as typed (`ssh://user@host`, `user@host`, `host`) as its endpoint and its name.
pub fn host_of(typed: &str) -> Option<(String, String)> {
    let t = typed.trim();
    if t.starts_with("unix://") {
        let name = t.rsplit('/').next().unwrap_or(t).to_owned();
        return Some((t.to_owned(), name));
    }
    let rest = t.strip_prefix("ssh://").unwrap_or(t);
    if rest.is_empty() || rest.contains(char::is_whitespace) {
        return None;
    }
    let name = rest.rsplit('@').next().unwrap_or(rest).to_owned();
    Some((format!("ssh://{rest}"), name))
}
