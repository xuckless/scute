//! Reaching another machine's Rex: `ssh -N -L` forwards its server socket to one of ours, for as long as the app runs.
//! The forwards are owned here, so none is orphaned, zombied or left behind when the app ends.

use crate::Error;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

/// The most bytes of a socket path we make: `sun_path` holds 108 on Linux and 104 on macOS, with its NUL.
const SOCKET_PATH_MAX: usize = 100;
/// What follows a forward socket's host in its name: `.`, eight hex digits, `.sock`.
const SOCKET_TAIL: usize = 14;
const WAIT_STEP: Duration = Duration::from_millis(50);

/// A running `ssh -N`, ended (and reaped) when dropped.
struct Forward(Child);

impl Forward {
    fn alive(&mut self) -> bool {
        matches!(self.0.try_wait(), Ok(None))
    }
}

impl Drop for Forward {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn forwards() -> MutexGuard<'static, HashMap<PathBuf, Forward>> {
    static FORWARDS: OnceLock<Mutex<HashMap<PathBuf, Forward>>> = OnceLock::new();
    FORWARDS
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

/// Ends every forward we made. Call when the app quits (Linux also has ssh end with its parent).
pub fn end_forwards() {
    forwards().clear();
}

/// Whether something answers on the Unix socket at `path` (never, where there are none).
fn listening(path: &Path) -> bool {
    #[cfg(unix)]
    return std::os::unix::net::UnixStream::connect(path).is_ok();
    #[cfg(not(unix))]
    return {
        let _ = path;
        false
    };
}

/// Waits until something answers on `path`, or `wait_ms` passes.
fn wait_listen(local: &Path, wait_ms: u64) -> bool {
    let end = Instant::now() + Duration::from_millis(wait_ms);
    while Instant::now() < end {
        if listening(local) {
            return true;
        }
        std::thread::sleep(WAIT_STEP);
    }
    false
}

fn ssh(args: &[&str]) -> Command {
    let mut c = Command::new("ssh");
    c.args(["-o", "BatchMode=yes", "-o", "ExitOnForwardFailure=yes"])
        .args(args)
        .stdin(Stdio::null());
    c
}

/// The socket of ours that reaches `remote` on `host`, in `dir`. Named for the endpoint, hash included: sanitised
/// names alone collide (`me@box.example.com` vs `me-box@example.com`), which would reach the wrong host's Rex. The
/// host part is cut so the whole path fits a socket address.
fn forward_socket(dir: &Path, host: &str, remote: &str) -> Result<PathBuf, Error> {
    use std::hash::{Hash as _, Hasher as _};
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    (host, remote).hash(&mut hash);
    let room = SOCKET_PATH_MAX.saturating_sub(dir.as_os_str().len() + 1 + SOCKET_TAIL);
    let name: String = host
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .take(room)
        .collect();
    let local = dir.join(format!("{name}.{:08x}.sock", hash.finish() as u32));
    if local.as_os_str().len() > SOCKET_PATH_MAX {
        return Err(Error::Unreachable(format!(
            "{} is too long a folder for a socket",
            dir.display()
        )));
    }
    Ok(local)
}

/// Our folder for forward sockets, open to us alone: under the runtime folder, or else in the temporary one, which
/// everyone shares, so there it is named for us and refused when it is someone else's, or a link.
fn private_dir() -> Result<PathBuf, Error> {
    let runtime = crate::rex::runtime_dir();
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt as _, MetadataExt as _, PermissionsExt as _};
        // SAFETY: geteuid(2) only reads, and cannot fail.
        let me = unsafe { libc::geteuid() };
        let dir = runtime.map_or_else(
            || std::env::temp_dir().join(format!("scute-{me}")),
            |d| d.join("scute"),
        );
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&dir)?;
        let found = std::fs::symlink_metadata(&dir)?;
        if !found.is_dir() || found.uid() != me {
            return Err(Error::Unreachable(format!(
                "{} is not our own folder",
                dir.display()
            )));
        }
        // One made before, or under a loose umask.
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))?;
        Ok(dir)
    }
    #[cfg(not(unix))]
    {
        let dir = runtime.unwrap_or_else(std::env::temp_dir).join("scute");
        std::fs::create_dir_all(&dir)?;
        Ok(dir)
    }
}

/// The local socket that reaches a Rex server at `endpoint`: `unix:///path` as it is, or `ssh://[user@]host` through
/// the system ssh, which forwards a socket of ours (in `private_dir`) to the host's own server
/// socket for as long as the app runs. Tailscale and TCP endpoints aren't reached yet.
pub fn reach(endpoint: &str, wait_ms: u64) -> Result<PathBuf, Error> {
    if let Some(path) = endpoint.strip_prefix("unix://") {
        return Ok(PathBuf::from(path));
    }
    let Some(host) = endpoint.strip_prefix("ssh://") else {
        return Err(Error::Unreachable(format!("can't reach {endpoint} yet")));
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
    let dir = private_dir()?;
    let local = forward_socket(&dir, host, &remote)?;
    if local.exists() && listening(&local) {
        return Ok(local);
    }
    // One forward per socket: a live one still starting is waited for, a dead one is replaced.
    let started = {
        let mut forwards = forwards();
        if forwards.get_mut(&local).is_some_and(Forward::alive) {
            Ok(())
        } else {
            forwards.remove(&local);
            let _ = std::fs::remove_file(&local);
            spawn(host, &local, &remote).map(|child| {
                forwards.insert(local.clone(), Forward(child));
            })
        }
    };
    started?;
    if wait_listen(&local, wait_ms) {
        Ok(local)
    } else {
        Err(Error::Protocol(format!(
            "ssh to {host} didn't forward Rex in time"
        )))
    }
}

/// Starts `ssh -N` forwarding `local` to `remote` on `host`. On Linux it ends with the process that started it, which
/// is why it starts on our runtime's own thread: that signal follows the starting *thread*, and callers' threads
/// come and go.
fn spawn(host: &str, local: &Path, remote: &str) -> Result<Child, Error> {
    let forward = format!("{}:{remote}", local.display());
    #[cfg_attr(not(target_os = "linux"), allow(unused_mut))]
    let mut cmd = ssh(&[
        "-N",
        "-o",
        "StreamLocalBindUnlink=yes",
        "-L",
        &forward,
        host,
    ]);
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::process::CommandExt as _;
        // SAFETY: between fork and exec only prctl(2) runs, which is async-signal-safe.
        unsafe {
            cmd.pre_exec(|| {
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
                Ok(())
            });
        }
    }
    let (tx, rx) = std::sync::mpsc::channel();
    crate::rex::runtime()?.spawn(async move {
        let _ = tx.send(cmd.spawn());
    });
    rx.recv()
        .map_err(|_| Error::Protocol("ssh was not started".into()))?
        .map_err(Error::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn socket_names_fit_and_differ() {
        let long_host = format!("me@{}.example.com", "h".repeat(200));
        let dirs = [
            "/run/user/1000/scute",
            "/tmp/a-rather-long-runtime-folder/scute",
        ];
        for dir in dirs.map(Path::new) {
            let cases = [
                ("me@box.example.com", "/r/server.sock"),
                ("me-box@example.com", "/r/server.sock"),
                ("me@box.example.com", "/other.sock"),
                (long_host.as_str(), "/r/server.sock"),
            ];
            let names: Vec<PathBuf> = cases
                .iter()
                .map(|(h, r)| forward_socket(dir, h, r).expect("a name"))
                .collect();
            for n in &names {
                assert!(n.as_os_str().len() <= SOCKET_PATH_MAX, "{n:?}");
                assert!(n.starts_with(dir) && n.extension().is_some_and(|e| e == "sock"));
            }
            for (i, a) in names.iter().enumerate() {
                assert!(names[i + 1..].iter().all(|b| a != b), "{a:?} repeats");
            }
        }
        let deep = Path::new("/").join("d".repeat(120));
        assert!(forward_socket(&deep, "host", "/r").is_err());
    }
}
