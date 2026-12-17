//! Where a terminal's program runs: a Rex server, or a local PTY when there is no Rex.
//! Either way a pane is two channels: bytes and size changes in, program output and events out.

mod local;
mod rex;

pub use local::install_zsh;
pub use rex::default_socket;
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Backend {
    /// A shell on this machine (`$SHELL`, or the given program).
    /// `cwd` is where it starts (home when `None`).
    Local {
        program: Option<String>,
        cwd: Option<PathBuf>,
    },
    /// A Rex server at a Unix socket. The pane is the first block of the session with `label`, made if missing.
    Rex { socket: PathBuf, label: String },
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
    #[error("PTY: {0}")]
    Pty(String),
}

/// Start a pane of `cols` × `rows`. Returns once the program runs and output can flow.
pub fn open(backend: &Backend, cols: u16, rows: u16) -> Result<Pane, Error> {
    match backend {
        Backend::Local { program, cwd } => {
            local::open(program.as_deref(), cwd.as_deref(), cols, rows)
        },
        Backend::Rex { socket, label } => rex::open(socket, label, cols, rows),
    }
}

/// Rex if its server answers at `socket`, else a local shell in `cwd`. This is the fallback the app starts with.
pub fn open_best(
    socket: Option<PathBuf>,
    cwd: Option<PathBuf>,
    label: &str,
    cols: u16,
    rows: u16,
) -> Result<Pane, Error> {
    if let Some(socket) = socket.filter(|s| s.exists()) {
        match open(
            &Backend::Rex {
                socket,
                label: label.to_owned(),
            },
            cols,
            rows,
        ) {
            Ok(p) => return Ok(p),
            Err(e) => eprintln!("seesaw: Rex unavailable ({e}); using a local shell"),
        }
    }
    open(&Backend::Local { program: None, cwd }, cols, rows)
}
