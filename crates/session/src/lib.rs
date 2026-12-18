//! Where a terminal's program runs: a Rex server, or a local PTY when there is no Rex.
//! Either way a pane is two channels: bytes and size changes in, program output and events out.

mod kill;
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
    /// A new session's, with the first free label (`seesaw`, `seesaw-2`, ...): never a shell already running.
    Fresh,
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
    pub fn kill(&self) -> std::sync::mpsc::Receiver<()> {
        let (done, gone) = std::sync::mpsc::channel();
        if let Some(pid) = self.pid {
            kill::kill_tree(pid);
        }
        if let (Some(r), Ok(rt)) = (self.remote.clone(), rex::runtime()) {
            rt.spawn(async move {
                r.kill().await;
                let _ = done.send(());
            });
        }
        gone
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

/// Start a pane of `cols` × `rows`. Returns once the program runs and output can flow.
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

/// Rex if its server answers at `socket`, else a local shell in `cwd`. This is the fallback the app starts with.
pub fn open_best(
    socket: Option<PathBuf>,
    cwd: Option<PathBuf>,
    label: &str,
    on: On,
    tuning: &Tuning,
    cols: u16,
    rows: u16,
) -> Result<Pane, Error> {
    if let Some(socket) = socket.filter(|s| s.exists()) {
        match open(
            &Backend::Rex {
                socket,
                label: label.to_owned(),
                on,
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
        return Err(Error::Unreachable(format!("can't reach {endpoint} yet")));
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
    if !remote.status.success() {
        // ssh's own last line says why (a refused key, an unknown host, no route).
        let why = String::from_utf8_lossy(&remote.stderr);
        let why = why
            .lines()
            .rfind(|l| !l.trim().is_empty())
            .unwrap_or("ssh failed");
        return Err(Error::Unreachable(why.trim().to_owned()));
    }
    let remote = String::from_utf8_lossy(&remote.stdout)
        .trim_start_matches("unix://")
        .to_owned();
    if remote.is_empty() || !remote.starts_with('/') {
        return Err(Error::Unreachable(format!("no Rex found on {host}")));
    }
    let dir = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("seesaw");
    std::fs::create_dir_all(&dir)?;
    // The socket is named for the endpoint, hash included: sanitised names alone collide
    // (`me@box.example.com` vs `me-box@example.com`), which would reach the wrong host's Rex.
    let local = {
        use std::hash::{Hash as _, Hasher as _};
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        (host, remote.as_str()).hash(&mut hash);
        dir.join(format!(
            "{}.sock",
            host.replace(|c: char| !c.is_ascii_alphanumeric(), "-")
        ))
        .with_extension(format!("{:08x}.sock", hash.finish() as u32))
    };
    if local.exists() && listening(&local) {
        return Ok(local);
    }
    let _ = std::fs::remove_file(&local);
    let forward = format!("{}:{remote}", local.display());
    let mut child = ssh(&[
        "-N",
        "-o",
        "StreamLocalBindUnlink=yes",
        "-L",
        &forward,
        host,
    ])
    .spawn()?;
    // Forwards are owned: kept here (reaped when found dead, replaced when dead), never dropped
    // mid-flight to zombify or outlive the app unnoticed.
    static FORWARDS: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<PathBuf, std::process::Child>>> =
        std::sync::OnceLock::new();
    let forwards = FORWARDS.get_or_init(std::sync::Mutex::default);
    {
        let mut forwards = forwards.lock().unwrap_or_else(|e| e.into_inner());
        let mut alive_existing = false;
        if let Some(old) = forwards.get_mut(&local) {
            alive_existing = matches!(old.try_wait(), Ok(None));
        }
        if alive_existing {
            let _ = child.kill();
            let _ = child.wait();
        } else {
            forwards.insert(local.clone(), child);
            return wait_listen(&local, wait_ms).map_err(|_| {
                Error::Protocol(format!("ssh to {host} didn't forward Rex in time"))
            });
        }
    }
    wait_listen(&local, wait_ms)
        .map_err(|_| Error::Protocol(format!("ssh to {host} didn't forward Rex in time")))
}

/// Waits until something answers on `path`, or `wait_ms` passes.
fn wait_listen(local: &std::path::Path, wait_ms: u64) -> Result<PathBuf, ()> {
    let end = std::time::Instant::now() + std::time::Duration::from_millis(wait_ms);
    while std::time::Instant::now() < end {
        if listening(local) {
            return Ok(local.to_owned());
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    Err(())
}

/// Whether a `rex` program is on the `PATH`.
pub fn rex_installed() -> bool {
    std::env::var_os("PATH")
        .is_some_and(|p| std::env::split_paths(&p).any(|d| d.join("rex").is_file()))
}

/// Starts this machine's Rex server with its documented command, `rex server start`, and waits for it.
pub fn start_rex() -> Result<(), Error> {
    let done = std::process::Command::new("rex")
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
