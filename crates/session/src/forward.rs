//! Reaching another machine's Rex through the system's ssh: where its server listens is asked first, then the way there
//! is made (`way`), which differs because Windows' ssh can't listen on a socket of ours.

#[cfg(unix)]
#[path = "forward/socket.rs"]
mod way;
#[cfg(windows)]
#[path = "forward/stdio.rs"]
mod way;

pub use way::end_forwards;
pub(crate) use way::revive;
#[cfg(windows)]
pub(crate) use way::through;

use crate::Error;
use crate::rex::socket_path;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

const WAIT_STEP: Duration = Duration::from_millis(50);
/// Asks a machine where its Rex listens, in the order Rex itself decides (Linux with a runtime folder, without one, a
/// Mac). Run by `sh`, whatever the login shell is, so no quote `'` and no line break in it; the answer is marked, since
/// a login may print things of its own.
const FIND: &str = r#"if [ -n "$REX_SERVER" ]; then echo "rex-at:$REX_SERVER"; else for s in "$XDG_RUNTIME_DIR/rex/server.sock" "${XDG_STATE_HOME:-$HOME/.local/state}/rex/run/server.sock" "$HOME/Library/Application Support/rex/server.sock" "/run/user/$(id -u)/rex/server.sock"; do if [ -S "$s" ]; then echo "rex-at:$s"; break; fi; done; fi"#;
/// What marks it.
const FOUND: &str = "rex-at:";

/// Waits until `done`, or `wait_ms` passes.
fn within(wait_ms: u64, mut done: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + Duration::from_millis(wait_ms);
    while Instant::now() < end {
        if done() {
            return true;
        }
        std::thread::sleep(WAIT_STEP);
    }
    false
}

/// What `command` says, ended when it has said nothing for `wait_ms`: ssh by itself waits for a silent host far longer.
/// For short answers only, as its output is read once it has ended.
fn answer(mut command: Command, wait_ms: u64) -> Result<Output, Error> {
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    if !within(wait_ms, || !matches!(child.try_wait(), Ok(None))) {
        let _ = child.kill();
        let _ = child.wait();
        return Err(Error::Unreachable("ssh didn't answer in time".into()));
    }
    Ok(child.wait_with_output()?)
}

/// Notices a network that went without a word, and ends, so that the way can be made again.
const NOTICE: [&str; 4] = [
    "-o",
    "ServerAliveInterval=15",
    "-o",
    "ServerAliveCountMax=2",
];

fn ssh(args: &[&str]) -> Command {
    let mut c = scute_config::helper("ssh");
    c.args(["-o", "BatchMode=yes", "-o", "ExitOnForwardFailure=yes"])
        .args(args)
        .stdin(Stdio::null());
    c
}

/// The local address of a Rex server at `endpoint`: `unix:///path` (a pipe, on Windows) as it is, or `ssh://[user@]host`
/// by a way through ssh that lasts as long as the app runs. Tailscale and TCP endpoints aren't reached yet.
pub fn reach(endpoint: &str, wait_ms: u64) -> Result<PathBuf, Error> {
    if ["unix://", "npipe://"]
        .iter()
        .any(|s| endpoint.starts_with(s))
    {
        return Ok(socket_path(endpoint));
    }
    let Some(host) = endpoint.strip_prefix("ssh://") else {
        return Err(Error::Unreachable(format!("can't reach {endpoint} yet")));
    };
    let ask = ssh(&["--", host, &format!("exec sh -c '{FIND}'")]);
    let remote = answer(ask, wait_ms)?;
    if !remote.status.success() {
        // ssh's own last line says why (a refused key, an unknown host, no route).
        let why = String::from_utf8_lossy(&remote.stderr);
        let why = why
            .lines()
            .rfind(|l| !l.trim().is_empty())
            .unwrap_or("ssh failed");
        return Err(Error::Unreachable(why.trim().to_owned()));
    }
    let said = String::from_utf8_lossy(&remote.stdout).into_owned();
    let remote = (said.lines().find_map(|l| l.strip_prefix(FOUND)))
        .map(|at| socket_path(at).to_string_lossy().into_owned())
        .filter(|at| at.starts_with('/'));
    let Some(remote) = remote else {
        return Err(Error::Unreachable(format!("Rex isn't running on {host}")));
    };
    way::carry(host, &remote, wait_ms)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn a_silent_host_is_given_up_in_time() {
        let mut silent = Command::new("sleep");
        silent.arg("5");
        let asked = Instant::now();
        assert!(answer(silent, 100).is_err());
        assert!(asked.elapsed() < Duration::from_secs(2));
    }

    /// What a machine answers, by where a socket stands on it.
    #[cfg(unix)]
    #[test]
    fn a_machine_says_where_its_rex_listens() {
        // Not in the temporary folder: a Mac's is so long that no socket fits under it.
        let home = PathBuf::from(format!("/tmp/scute-find-{}", std::process::id()));
        let (run, state, mac) = (
            home.join("run"),
            home.join(".local/state/rex/run"),
            home.join("Library/Application Support/rex"),
        );
        // (what, the folder its socket is in, REX_SERVER, the answer)
        let rows = [
            (
                "a runtime folder",
                Some(run.join("rex")),
                "",
                format!("{}/rex/server.sock", run.display()),
            ),
            (
                "without one",
                Some(state.clone()),
                "",
                format!("{}/server.sock", state.display()),
            ),
            (
                "a Mac",
                Some(mac.clone()),
                "",
                format!("{}/server.sock", mac.display()),
            ),
            (
                "said by the person",
                None,
                "unix:///x/a%20b.sock",
                "unix:///x/a%20b.sock".into(),
            ),
        ];
        for (what, at, server, want) in rows {
            let _ = std::fs::remove_dir_all(&home);
            let _socket = at.map(|dir| {
                std::fs::create_dir_all(&dir).expect("a folder");
                std::os::unix::net::UnixListener::bind(dir.join("server.sock")).expect("a socket")
            });
            let mut sh = Command::new("sh");
            sh.args(["-c", FIND])
                .env("HOME", &home)
                .env("XDG_RUNTIME_DIR", &run)
                .env("REX_SERVER", server)
                .env_remove("XDG_STATE_HOME");
            let said = sh.output().expect("sh");
            let said = String::from_utf8_lossy(&said.stdout).trim().to_owned();
            assert_eq!(said, format!("{FOUND}{want}"), "{what}");
        }
        let _ = std::fs::remove_dir_all(&home);
        assert!(
            !FIND.contains(['\'', '\n']),
            "it goes between single quotes"
        );
    }
}
