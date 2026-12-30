//! What the settings say about shells and servers. The app says it once at start and again when it changes.

use crate::Error;
use crate::rex::default_socket;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{PoisonError, RwLock};

/// Which program new shells run, and where this machine's Rex listens (an empty one is the machine's own), and
/// where its program is besides the PATH.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Prefer {
    pub shell: String,
    pub server: String,
    pub places: Vec<String>,
}

static PREFER: RwLock<Prefer> = RwLock::new(Prefer {
    shell: String::new(),
    server: String::new(),
    places: Vec::new(),
});

pub fn prefer(now: Prefer) {
    *PREFER.write().unwrap_or_else(PoisonError::into_inner) = now;
}

pub(crate) fn preferred() -> Prefer {
    PREFER
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
}

/// This machine's `rex`.
pub(crate) fn rex_program() -> Option<std::path::PathBuf> {
    scute_config::store::rex_program(&preferred().places)
}

/// This machine's Rex server, as `rex` itself tells of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Server {
    Missing,
    Stopped,
    Running { sessions: u64 },
}

/// `rex server <what>`, addressed to the server Scute uses and never starting one.
fn server(what: &[&str]) -> Command {
    let mut cmd = Command::new(rex_program().unwrap_or_else(|| "rex".into()));
    cmd.arg("server").args(what).arg("--autostart=false");
    if let Some(socket) = default_socket() {
        cmd.arg("--server").arg(address(&socket));
    }
    cmd.stdin(Stdio::null());
    cmd
}

/// A socket's path as the address `rex` takes (a Mac's has a space in it).
fn address(socket: &Path) -> String {
    let path = socket.to_string_lossy();
    let path = path.replace('%', "%25").replace(' ', "%20");
    format!("unix://{path}")
}

/// Asks `rex` how its server is. It runs a program: never call it on a window's thread.
pub fn rex_server() -> Server {
    match server(&["status", "--json"]).output() {
        Err(_) => Server::Missing,
        Ok(said) if !said.status.success() => Server::Stopped,
        Ok(said) => serde_json::from_slice::<serde_json::Value>(&said.stdout)
            .ok()
            .and_then(|v| v["session_count"].as_u64())
            .map_or(Server::Stopped, |sessions| Server::Running { sessions }),
    }
}

/// Stops it with Rex's own command, which ends the programs in its sessions. Never call it on a window's thread.
pub fn stop_rex() -> Result<(), Error> {
    let done = server(&["stop"]).output()?;
    match done.status.success() {
        true => Ok(()),
        false => {
            let why = String::from_utf8_lossy(&done.stderr).trim().to_owned();
            Err(Error::Unreachable(why))
        }
    }
}
