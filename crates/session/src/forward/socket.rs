//! `ssh -N -L` forwards another machine's Rex socket to one of ours, for as long as the app runs. The forwards are owned
//! here, so none is orphaned, zombied or left behind when the app ends.

use super::{NOTICE, ssh, within};
use crate::Error;
use crate::rex::runtime_dir;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Mutex, MutexGuard, OnceLock};

/// The most bytes of a socket path we make: `sun_path` holds 108 on Linux and 104 on macOS, with its NUL.
const SOCKET_PATH_MAX: usize = 100;
/// What follows a forward socket's host in its name: `.`, eight hex digits, `.sock`.
const SOCKET_TAIL: usize = 14;
/// Runs the command it is given and ends it once our end of its input closes, which the system does for us however
/// we end. Where a child can't be tied to its parent (macOS), ssh runs under this.
#[cfg_attr(target_os = "linux", allow(dead_code))]
const TETHER: &str = r#"exec 3<&0; "$@" </dev/null 3<&- & c=$!; { read -r _ <&3; kill $c; } 2>/dev/null & w=$!; wait $c; s=$?; kill $w 2>/dev/null; exit $s"#;

/// `command` under `TETHER`, with the input that holds it.
#[cfg_attr(target_os = "linux", allow(dead_code))]
fn tethered(command: &Command) -> Command {
    let mut c = Command::new("/bin/sh");
    c.args(["-c", TETHER, "sh"])
        .arg(command.get_program())
        .args(command.get_args())
        .stdin(Stdio::piped());
    c
}

/// A running `ssh -N`, ended (and reaped) when dropped, with the machine and the socket there it reaches.
struct Forward {
    child: Child,
    host: String,
    remote: String,
}

impl Forward {
    fn alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }
}

impl Drop for Forward {
    fn drop(&mut self) {
        // A tethered one ends ssh itself once its input closes; killing it first would leave ssh running.
        if self.child.stdin.take().is_none() {
            let _ = self.child.kill();
        }
        let _ = self.child.wait();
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

/// Starts the forward behind `local` again when its ssh has ended (the network went, the computer slept). Nothing for a
/// socket that is no forward of ours, or whose ssh still runs.
pub(crate) fn revive(local: &Path) {
    let mut forwards = forwards();
    let Some(f) = forwards.get_mut(local) else {
        return;
    };
    if f.alive() {
        return;
    }
    match spawn(&f.host, local, &f.remote) {
        Ok(child) => f.child = child,
        Err(e) => log::warn!("ssh to {}: {e}", f.host),
    }
}

/// Whether something answers on the Unix socket at `path`.
fn listening(path: &Path) -> bool {
    std::os::unix::net::UnixStream::connect(path).is_ok()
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
    use std::os::unix::fs::{DirBuilderExt as _, MetadataExt as _, PermissionsExt as _};
    // SAFETY: geteuid(2) only reads, and cannot fail.
    let me = unsafe { libc::geteuid() };
    let dir = runtime_dir().map_or_else(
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

/// The socket of ours that reaches `remote` on `host`.
pub fn carry(host: &str, remote: &str, wait_ms: u64) -> Result<PathBuf, Error> {
    let dir = private_dir()?;
    let local = forward_socket(&dir, host, remote)?;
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
            spawn(host, &local, remote).map(|child| {
                let (host, remote) = (host.to_owned(), remote.to_owned());
                forwards.insert(
                    local.clone(),
                    Forward {
                        child,
                        host,
                        remote,
                    },
                );
            })
        }
    };
    started?;
    if within(wait_ms, || listening(&local)) {
        Ok(local)
    } else {
        Err(Error::Protocol(format!(
            "ssh to {host} didn't forward Rex in time"
        )))
    }
}

/// Starts `ssh -N` forwarding `local` to `remote` on `host`, which ends with us however we end: on Linux by the
/// parent's death signal, which is why it starts on our runtime's own thread (the signal follows the starting
/// *thread*, and callers' threads come and go); on other Unixes under `TETHER`.
fn spawn(host: &str, local: &Path, remote: &str) -> Result<Child, Error> {
    let forward = format!("{}:{remote}", local.display());
    let mut args = NOTICE.to_vec();
    args.extend([
        "-N",
        "-o",
        "StreamLocalBindUnlink=yes",
        "-L",
        &forward,
        "--",
        host,
    ]);
    #[cfg_attr(not(target_os = "linux"), allow(unused_mut))]
    let mut cmd = ssh(&args);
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
    #[cfg(not(target_os = "linux"))]
    let mut cmd = tethered(&cmd);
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

    /// The tether holds on every Unix, though only those without a parent's death signal use it.
    #[test]
    fn a_tethered_child_ends_when_our_end_closes() {
        let said = std::env::temp_dir().join(format!("scute-tether-{}", std::process::id()));
        let script = format!("echo $$ >'{}'; exec sleep 30", said.display());
        let mut child = Command::new("sh");
        child.args(["-c", &script]);
        let held = Forward {
            child: tethered(&child).spawn().expect("sh"),
            host: String::new(),
            remote: String::new(),
        };
        let mut pid = None;
        assert!(within(2000, || {
            pid = (std::fs::read_to_string(&said).ok())
                .and_then(|p| p.trim().parse::<libc::pid_t>().ok());
            pid.is_some()
        }));
        let _ = std::fs::remove_file(said);
        drop(held);
        // SAFETY: signal 0 only asks whether the process is there.
        assert!(within(2000, || pid
            .is_some_and(|p| unsafe { libc::kill(p, 0) } != 0)));
    }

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
