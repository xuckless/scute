//! Reaching another machine's Rex: `ssh -N -L` forwards its server socket to one of ours, for as long as the app runs.
//! The forwards are owned here, so none is orphaned, zombied or left behind when the app ends.

use crate::Error;
use crate::rex::socket_path;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

/// The most bytes of a socket path we make: `sun_path` holds 108 on Linux and 104 on macOS, with its NUL.
const SOCKET_PATH_MAX: usize = 100;
/// What follows a forward socket's host in its name: `.`, eight hex digits, `.sock`.
const SOCKET_TAIL: usize = 14;
const WAIT_STEP: Duration = Duration::from_millis(50);
/// Asks a machine where its Rex listens, in the order Rex itself decides (Linux with a runtime folder, without one, a
/// Mac). Run by `sh`, whatever the login shell is, so no quote `'` and no line break in it; the answer is marked, since
/// a login may print things of its own.
const FIND: &str = r#"if [ -n "$REX_SERVER" ]; then echo "rex-at:$REX_SERVER"; else for s in "$XDG_RUNTIME_DIR/rex/server.sock" "${XDG_STATE_HOME:-$HOME/.local/state}/rex/run/server.sock" "$HOME/Library/Application Support/rex/server.sock" "/run/user/$(id -u)/rex/server.sock"; do if [ -S "$s" ]; then echo "rex-at:$s"; break; fi; done; fi"#;
/// What marks it.
const FOUND: &str = "rex-at:";

/// Runs the command it is given and ends it once our end of its input closes, which the system does for us however
/// we end. Where a child can't be tied to its parent (macOS), ssh runs under this.
#[cfg(unix)]
#[cfg_attr(target_os = "linux", allow(dead_code))]
const TETHER: &str = r#"exec 3<&0; "$@" </dev/null 3<&- & c=$!; { read -r _ <&3; kill $c; } 2>/dev/null & w=$!; wait $c; s=$?; kill $w 2>/dev/null; exit $s"#;

/// `command` under `TETHER`, with the input that holds it.
#[cfg(unix)]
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
    if endpoint.starts_with("unix://") {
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
                let (host, remote) = (host.to_owned(), remote.clone());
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
    #[cfg_attr(not(target_os = "linux"), allow(unused_mut))]
    let mut cmd = ssh(&[
        "-N",
        "-o",
        "StreamLocalBindUnlink=yes",
        // A network that went without a word is noticed, and the forward ends so that it can start again.
        "-o",
        "ServerAliveInterval=15",
        "-o",
        "ServerAliveCountMax=2",
        "-L",
        &forward,
        "--",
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
    #[cfg(all(unix, not(target_os = "linux")))]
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

    #[test]
    fn a_silent_host_is_given_up_in_time() {
        let mut silent = Command::new("sleep");
        silent.arg("5");
        let asked = Instant::now();
        assert!(answer(silent, 100).is_err());
        assert!(asked.elapsed() < Duration::from_secs(2));
    }

    /// The tether holds on every Unix, though only those without a parent's death signal use it.
    #[cfg(unix)]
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
