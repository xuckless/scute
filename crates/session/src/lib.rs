//! Where a terminal's program runs: a Rex server, or a local PTY when there is no Rex.
//! Either way a pane is two channels: bytes and size changes in, program output and events out.

mod local;
mod remote;
mod rex;
mod wire;

pub use local::install_zsh;
pub use remote::{Colours, Entry, Listing, Remote, SessionRow, Status};
pub use rex::{Block, Link, Notice, default_socket};
use std::path::PathBuf;
pub use wire::{Layout, Window, windows};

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
    /// A Rex server at a Unix socket. The pane is the focused block of the session with `label` (or that id), made
    /// if missing.
    Rex {
        socket: PathBuf,
        label: String,
        /// One block of the session to show, instead of its focused one.
        block: Option<String>,
        tuning: Tuning,
    },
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
    #[error("PTY: {0}")]
    Pty(String),
}

/// Start a pane of `cols` × `rows`. Returns once the program runs and output can flow.
pub fn open(backend: &Backend, cols: u16, rows: u16) -> Result<Pane, Error> {
    match backend {
        Backend::Local { command, cwd } => local::open(command, cwd.as_deref(), cols, rows),
        Backend::Rex {
            socket,
            label,
            block,
            tuning,
        } => rex::open(socket, label, block.as_deref(), cols, rows, tuning),
    }
}

/// Rex if its server answers at `socket`, else a local shell in `cwd`. This is the fallback the app starts with.
pub fn open_best(
    socket: Option<PathBuf>,
    cwd: Option<PathBuf>,
    label: &str,
    block: Option<&str>,
    tuning: &Tuning,
    cols: u16,
    rows: u16,
) -> Result<Pane, Error> {
    if let Some(socket) = socket.filter(|s| s.exists()) {
        match open(
            &Backend::Rex {
                socket,
                label: label.to_owned(),
                block: block.map(str::to_owned),
                tuning: tuning.clone(),
            },
            cols,
            rows,
        ) {
            Ok(p) => return Ok(p),
            Err(e) => log::warn!("Rex unavailable ({e}); using a local shell"),
        }
    }
    open(
        &Backend::Local {
            command: Vec::new(),
            cwd,
        },
        cols,
        rows,
    )
}

/// Whether something answers on the Unix socket at `path` (never, where there are none).
fn listening(path: &std::path::Path) -> bool {
    #[cfg(unix)]
    return std::os::unix::net::UnixStream::connect(path).is_ok();
    #[cfg(not(unix))]
    return {
        let _ = path;
        false
    };
}

/// The local socket that reaches a Rex server at `endpoint`: `unix:///path` as it is, or `ssh://[user@]host` through
/// the system ssh, which forwards a socket of ours (under `$XDG_RUNTIME_DIR/seesaw`) to the host's own server
/// socket for as long as the app runs. Tailscale and TCP endpoints aren't reached yet.
pub fn reach(endpoint: &str, wait_ms: u64) -> Result<PathBuf, Error> {
    if let Some(path) = endpoint.strip_prefix("unix://") {
        return Ok(PathBuf::from(path));
    }
    let Some(host) = endpoint.strip_prefix("ssh://") else {
        return Err(Error::Protocol(format!("can't reach {endpoint} yet")));
    };
    let ssh = |args: &[&str]| {
        let mut c = std::process::Command::new("ssh");
        c.args(["-o", "BatchMode=yes", "-o", "ExitOnForwardFailure=yes"])
            .args(args)
            .stdin(std::process::Stdio::null());
        c
    };
    let remote = ssh(&[
        host,
        "printf %s \"${REX_SERVER:-$XDG_RUNTIME_DIR/rex/server.sock}\"",
    ])
    .output()?;
    let remote = String::from_utf8_lossy(&remote.stdout)
        .trim_start_matches("unix://")
        .to_owned();
    if remote.is_empty() || !remote.starts_with('/') {
        return Err(Error::Protocol(format!("no Rex found on {host}")));
    }
    let dir = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("seesaw");
    std::fs::create_dir_all(&dir)?;
    let local = dir.join(format!(
        "{}.sock",
        host.replace(|c: char| !c.is_ascii_alphanumeric(), "-")
    ));
    if local.exists() && listening(&local) {
        return Ok(local);
    }
    let _ = std::fs::remove_file(&local);
    let forward = format!("{}:{remote}", local.display());
    ssh(&[
        "-N",
        "-o",
        "StreamLocalBindUnlink=yes",
        "-L",
        &forward,
        host,
    ])
    .spawn()?;
    let end = std::time::Instant::now() + std::time::Duration::from_millis(wait_ms);
    while std::time::Instant::now() < end {
        if listening(&local) {
            return Ok(local);
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    Err(Error::Protocol(format!(
        "ssh to {host} didn't forward Rex in time"
    )))
}
