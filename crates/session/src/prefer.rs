//! What the settings say about shells and servers. The app says it once at start and again when it changes.

use crate::Error;
use crate::rex::{default_socket, runtime_socket};
use std::path::Path;
use std::process::{Command, Output, Stdio};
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
    let mut cmd = scute_config::helper(rex_program().unwrap_or_else(|| "rex".into()));
    cmd.arg("server").args(what).arg("--autostart=false");
    if let Some(socket) = default_socket() {
        cmd.arg("--server").arg(address(&socket));
    }
    cmd.stdin(Stdio::null());
    cmd
}

/// A socket's path, or a pipe's, as the address `rex` takes (a Mac's has a space in it).
fn address(socket: &Path) -> String {
    let path = socket.to_string_lossy();
    if path.starts_with(r"\\") {
        return format!("npipe://{}", path.replace('\\', "/"));
    }
    let path = path.replace('%', "%25").replace(' ', "%20");
    format!("unix://{path}")
}

/// The units `rex server install` writes on Linux: systemd holds the server's socket and starts the server for whoever
/// connects, a question about how it is included.
const UNITS: [&str; 2] = ["rex.socket", "rex.service"];

/// Who starts the server Scute uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Keeper {
    /// Nobody but a `rex` command.
    Nobody,
    /// systemd listens for it; the server is not running.
    Listening,
    /// systemd listens for it, and it runs.
    Running,
}

/// What `systemctl is-active` says of the socket and the service, a line each.
fn keeper(said: &str) -> Keeper {
    let mut lines = said.lines();
    match (lines.next(), lines.next()) {
        (Some("active"), Some("inactive" | "failed")) => Keeper::Listening,
        (Some("active"), _) => Keeper::Running,
        _ => Keeper::Nobody,
    }
}

/// `systemctl --user <what>`, only where the server Scute uses is the one those units run. `None`: it isn't, or there is
/// no systemd.
fn units(what: &[&str]) -> Option<Output> {
    if default_socket()? != runtime_socket()? {
        return None;
    }
    let mut cmd = Command::new("systemctl");
    cmd.arg("--user").args(what).stdin(Stdio::null());
    cmd.output().ok()
}

fn kept_by() -> Keeper {
    units(&["is-active", UNITS[0], UNITS[1]]).map_or(Keeper::Nobody, |said| {
        keeper(&String::from_utf8_lossy(&said.stdout))
    })
}

fn worked(done: &Output) -> Result<(), Error> {
    match done.status.success() {
        true => Ok(()),
        false => {
            let why = String::from_utf8_lossy(&done.stderr).trim().to_owned();
            Err(Error::Unreachable(why))
        }
    }
}

/// Asks `rex` how its server is, unless asking would start it. It runs a program: never call it on a window's thread.
pub fn rex_server() -> Server {
    if kept_by() == Keeper::Listening {
        return Server::Stopped;
    }
    match server(&["status", "--json"]).output() {
        Err(_) => Server::Missing,
        Ok(said) if !said.status.success() => Server::Stopped,
        Ok(said) => serde_json::from_slice::<serde_json::Value>(&said.stdout)
            .ok()
            .and_then(|v| v["session_count"].as_u64())
            .map_or(Server::Stopped, |sessions| Server::Running { sessions }),
    }
}

/// Starts this machine's Rex server with its documented command, `rex server start`, and waits for it. Where its units
/// are installed systemd listens again first, so the server is the one it keeps. Never call it on a window's thread.
pub fn start_rex() -> Result<(), Error> {
    if units(&["is-enabled", UNITS[0]]).is_some_and(|said| said.status.success())
        && let Some(done) = units(&["start", UNITS[0]])
    {
        worked(&done)?;
    }
    let rex = rex_program().unwrap_or_else(|| "rex".into());
    let mut cmd = scute_config::helper(rex);
    cmd.args(["server", "start"]).stdin(Stdio::null());
    worked(&cmd.output()?)
}

/// Stops it as Rex documents, which ends the programs in its sessions. systemd stops listening too, or the next to
/// connect would start it again; it listens again at the next login. Never call it on a window's thread.
pub fn stop_rex() -> Result<(), Error> {
    match kept_by() {
        Keeper::Nobody => worked(&server(&["stop"]).output()?),
        Keeper::Listening | Keeper::Running => {
            units(&["stop", UNITS[0], UNITS[1]]).map_or(Ok(()), |done| worked(&done))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn systemd_says_who_starts_the_server() {
        for (said, want) in [
            ("active\ninactive\n", Keeper::Listening),
            ("active\nfailed\n", Keeper::Listening),
            ("active\nactive\n", Keeper::Running),
            ("active\nactivating\n", Keeper::Running),
            ("inactive\nactive\n", Keeper::Nobody),
            ("inactive\ninactive\n", Keeper::Nobody),
            ("", Keeper::Nobody),
        ] {
            assert_eq!(keeper(said), want, "{said}");
        }
    }
}
