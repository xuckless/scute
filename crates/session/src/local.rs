//! A shell on this machine through a PTY. Two threads: one reads the program, one writes to it.

use crate::prefer::preferred;
use crate::{Answers, Error, IN_CAP, Input, OUT_CAP, Output, Pane};
use portable_pty::{CommandBuilder, PtySize, native_pty_system};
use scute_config::store::{KIT_BIN, KIT_DIR, KIT_ENV, KIT_ON, PROMPT_FILE, data_dir};
use std::io::{Read, Write};
#[cfg(unix)]
use std::os::fd::{AsRawFd as _, BorrowedFd};
use std::path::{Path, PathBuf};
use std::sync::mpsc::RecvTimeoutError;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

/// How long the output the reader already holds may keep coming once the child has exited, before the exit is told
/// (a grandchild may hold the terminal open for ever).
const DRAIN_WAIT: Duration = Duration::from_millis(250);

/// Terminals are made one at a time: macOS refuses some of those made at once, and their tabs were lost.
static ONE_PTY: Mutex<()> = Mutex::new(());

fn pty_err(e: impl std::fmt::Display) -> Error {
    Error::Pty(e.to_string())
}

/// Our shell integrations (data/shell), each written under `<data>/scute/shell` at these paths, and how Scute gets
/// each shell to read its file without touching any of the person's own: zsh through ZDOTDIR (whose .zshenv puts
/// theirs back), bash through `--rcfile` (which reads ~/.bashrc first), fish and nushell through XDG_DATA_DIRS
/// (vendor folders they read at start; the scripts take our folders out again), PowerShell through `-Command`.
const SHELLS: [(&str, Inject, &[(&str, &str)]); 6] = [
    (
        "zsh",
        Inject::ZDotDir("zsh"),
        &[
            (
                "zsh/.zshenv",
                include_str!("../../../data/shell/zsh/.zshenv"),
            ),
            (
                "zsh/scute.zsh",
                include_str!("../../../data/shell/zsh/scute.zsh"),
            ),
        ],
    ),
    (
        "bash",
        Inject::RcFile("bash/scute.bash"),
        &[(
            "bash/scute.bash",
            include_str!("../../../data/shell/bash/scute.bash"),
        )],
    ),
    (
        "fish",
        Inject::DataDirs,
        &[(
            "fish/vendor_conf.d/scute.fish",
            include_str!("../../../data/shell/fish/vendor_conf.d/scute.fish"),
        )],
    ),
    (
        "nu",
        Inject::DataDirs,
        &[(
            "nushell/vendor/autoload/scute.nu",
            include_str!("../../../data/shell/nushell/vendor/autoload/scute.nu"),
        )],
    ),
    (
        "powershell",
        Inject::Command(POWERSHELL),
        &[(
            POWERSHELL,
            include_str!("../../../data/shell/powershell/scute.ps1"),
        )],
    ),
    // PowerShell 7 reads the same file.
    ("pwsh", Inject::Command(POWERSHELL), &[]),
];

const POWERSHELL: &str = "powershell/scute.ps1";

/// Written with the integrations, for every shell: the Starship preset they point a Starship with no config at.
const SHARED: [(&str, &str); 1] = [(
    "starship/agnoster.toml",
    include_str!("../../../data/shell/starship/agnoster.toml"),
)];

/// The shells macOS terminals start as login shells, so `.zprofile` and `path_helper` run. Not bash: a login bash
/// ignores `--rcfile`, where our marks come from.
const LOGIN: [&str; 2] = ["zsh", "fish"];

/// How a shell is made to read our file.
#[derive(Clone, Copy)]
enum Inject {
    /// ZDOTDIR on this folder; the person's own ZDOTDIR rides along in SCUTE_ZDOTDIR.
    ZDotDir(&'static str),
    /// `--rcfile` on this file, when the shell was started with no arguments of its own.
    RcFile(&'static str),
    /// This file's text run after the profile, when the shell was started with no arguments of its own. Run as text, or
    /// Windows' usual execution policy would refuse it.
    Command(&'static str),
    /// Our folder (and the shell setup's, when on) first in XDG_DATA_DIRS, named in SCUTE_XDG_DIR.
    DataDirs,
}

/// Every local shell's environment. TERM stays what libghostty answers to.
/// LC_TERMINAL rides over ssh (servers accept LC_* by default), so `scee --init`'s line knows Scute there too.
const ENV: [(&str, &str); 7] = [
    ("TERM", "xterm-256color"),
    ("COLORTERM", "truecolor"),
    ("TERM_PROGRAM", "Scute"),
    ("TERM_PROGRAM_VERSION", env!("CARGO_PKG_VERSION")),
    ("SCUTE", "1"),
    ("LC_TERMINAL", "Scute"),
    ("LC_TERMINAL_VERSION", env!("CARGO_PKG_VERSION")),
];

/// What Rex tells the shells in its own panes: Scute started from one hands these on, and `rex` typed in our shell would
/// act on that pane.
const ANOTHER_PANE: [&str; 2] = ["REX_BLOCK", "REX_SESSION"];

/// Folders under `<data>/scute`: the integrations, the `scee` helper, Scute's shell setup (Starship and Sheldon,
/// written by the app; on while `kit/on` exists) and its binaries.
const SHELL_DIR: &str = "shell";
const BIN_DIR: &str = "bin";
const SCEE: &str = if cfg!(windows) { "scee.exe" } else { "scee" };
/// XDG_DATA_DIRS when unset, per the XDG base directory spec.
const XDG_DEFAULT: &str = "/usr/local/share:/usr/share";

/// Writes every shell integration under `<data>/scute/shell` (where a shell Scute doesn't start, such as Rex's or
/// one over ssh, sources it from: `scee --init <shell>`) and gives that folder; `None` when it can't be written.
pub fn install() -> Option<PathBuf> {
    let root = data_dir()?.join(SHELL_DIR);
    let written = SHELLS
        .iter()
        .flat_map(|(_, _, files)| files.iter())
        .map(|(path, text)| (root.join(path), text))
        // The app writes the shared ones again in the theme's colours: only a missing one is ours to write.
        .chain(
            (SHARED.iter())
                .map(|(path, text)| (root.join(path), text))
                .filter(|(path, _)| !path.exists()),
        )
        .try_for_each(|(path, text)| {
            if std::fs::read_to_string(&path).is_ok_and(|t| t == *text) {
                return Ok(());
            }
            std::fs::create_dir_all(path.parent().unwrap_or(&root))?;
            std::fs::write(&path, text)
        });
    match written {
        Ok(()) => Some(root),
        Err(e) => {
            log::warn!("shell integration not written to {}: {e}", root.display());
            None
        }
    }
}

/// The zsh integration's folder (see `install`).
pub fn install_zsh() -> Option<PathBuf> {
    install().map(|root| root.join("zsh"))
}

/// Copies the `scee` built beside this program (the app's folder, or cargo's target folder in development) into
/// `<data>/scute/bin` when it is missing or older, and gives that folder; `None` when there is no `scee` to copy.
fn install_see(data: &Path) -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let here = exe.parent()?;
    let src = [here.join(SCEE), here.parent()?.join(SCEE)]
        .into_iter()
        .find(|p| p.is_file())?;
    let bin = data.join(BIN_DIR);
    let dst = bin.join(SCEE);
    let stamp = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    if stamp(&dst) < stamp(&src) {
        // Through a new name, so a `scee` running from the old copy keeps its file.
        let fresh = bin.join(format!("{SCEE}.new"));
        let copied = std::fs::create_dir_all(&bin)
            .and_then(|_| std::fs::copy(&src, &fresh))
            .and_then(|_| std::fs::rename(&fresh, &dst));
        if let Err(e) = copied {
            log::warn!("scee not copied to {}: {e}", dst.display());
        }
    }
    dst.is_file().then_some(bin)
}

/// A program's name without its folder, nor Windows' ending.
fn name_of(program: &Path) -> Option<String> {
    let name = program.file_name()?.to_str()?;
    Some(name.trim_end_matches(".exe").to_owned())
}

/// PowerShell's arguments to run the text of `file` and stay.
fn run_text(file: &Path) -> [String; 3] {
    let file = file.display().to_string().replace('\'', "''");
    [
        "-NoExit".into(),
        "-Command".into(),
        format!("Invoke-Expression (Get-Content -Raw -Encoding UTF8 -LiteralPath '{file}')"),
    ]
}

/// How a Rex on this machine starts `shell` with our integration, where only its arguments bring that in: PowerShell,
/// whose profile the usual execution policy keeps from running, so the person can't add a line to it.
pub(crate) fn command(shell: &str) -> Option<Vec<String>> {
    let name = name_of(Path::new(shell))?;
    let (_, inject, _) = SHELLS.iter().find(|(n, _, _)| *n == name)?;
    match *inject {
        Inject::Command(file) => {
            let run = run_text(&install()?.join(file));
            Some(std::iter::once(shell.to_owned()).chain(run).collect())
        }
        Inject::ZDotDir(_) | Inject::RcFile(_) | Inject::DataDirs => None,
    }
}

/// Sets up `cmd` for its shell (`own`: the default one, no command given): our environment, `scee` and the shell setup
/// on PATH, and the shell's integration.
fn integrate(cmd: &mut CommandBuilder, own: bool) {
    for (k, v) in ENV {
        cmd.env(k, v);
    }
    for k in ANOTHER_PANE {
        cmd.env_remove(k);
    }
    let Some(data) = data_dir() else { return };
    // The chosen prompt, as the app last wrote it; unset (nothing written yet) is the shells' own default, agnoster.
    if let Ok(prompt) = std::fs::read_to_string(data.join(PROMPT_FILE)) {
        cmd.env("SCUTE_PROMPT", prompt);
    }
    let kit = data.join(KIT_DIR);
    let kit_on = kit.join(KIT_ON).exists();
    let mut path: Vec<PathBuf> = install_see(&data).into_iter().collect();
    if kit_on {
        path.push(kit.join(KIT_BIN));
        // Only what the kit wrote: where the person has their own config, the kit wrote none.
        let ours = KIT_ENV.iter().filter(|(_, v)| kit.join(v).exists());
        for (k, v) in ours.filter(|(k, _)| std::env::var_os(k).is_none()) {
            cmd.env(k, kit.join(v));
        }
        cmd.env("SCUTE_KIT", "1");
    }
    let old = std::env::var_os("PATH").unwrap_or_default();
    if let Ok(joined) = std::env::join_paths(path.into_iter().chain(std::env::split_paths(&old))) {
        cmd.env("PATH", joined);
    }

    let argv = cmd.get_argv();
    let name = argv.first().and_then(|a| name_of(Path::new(a)));
    let bare = argv.len() == 1;
    // Only the person's own shell: a command asked for runs as written.
    if cfg!(target_os = "macos") && own && name.as_deref().is_some_and(|n| LOGIN.contains(&n)) {
        cmd.arg("-l");
    }
    let Some((_, inject, _)) = SHELLS.iter().find(|(n, _, _)| Some(*n) == name.as_deref()) else {
        return;
    };
    let Some(root) = install() else { return };
    match *inject {
        Inject::ZDotDir(dir) => {
            if let Ok(own) = std::env::var("ZDOTDIR") {
                cmd.env("SCUTE_ZDOTDIR", own);
            }
            cmd.env("ZDOTDIR", root.join(dir));
        }
        Inject::RcFile(file) if bare => {
            cmd.arg("--rcfile");
            cmd.arg(root.join(file));
        }
        Inject::Command(file) if bare => {
            cmd.args(run_text(&root.join(file)));
        }
        Inject::RcFile(_) | Inject::Command(_) => {}
        Inject::DataDirs => {
            let ours: Vec<PathBuf> = std::iter::once(root).chain(kit_on.then_some(kit)).collect();
            let theirs = std::env::var_os("XDG_DATA_DIRS")
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| XDG_DEFAULT.into());
            let all = ours.iter().cloned().chain(std::env::split_paths(&theirs));
            if let (Ok(all), Ok(ours)) = (std::env::join_paths(all), std::env::join_paths(&ours)) {
                cmd.env("XDG_DATA_DIRS", all);
                cmd.env("SCUTE_XDG_DIR", ours);
            }
        }
    }
}

/// The most a command line and its environment take on macOS (`kern.argmax`).
#[cfg(target_os = "macos")]
const ARGS_MOST: usize = 1 << 20;

/// The words process `pid` was started with; none where the system won't say.
fn command_line(pid: i32) -> Vec<String> {
    let said = |line: &[u8], most: usize| {
        line.split(|b| *b == 0)
            .filter(|w| !w.is_empty())
            .take(most)
            .map(|w| String::from_utf8_lossy(w).into_owned())
            .collect()
    };
    #[cfg(not(target_os = "macos"))]
    return said(
        &std::fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default(),
        usize::MAX,
    );
    // macOS has no /proc. KERN_PROCARGS2 gives how many words there are, the file that runs, then the words and the
    // environment, all ended by zeros; it refuses for another user's process (`sudo`), whose file alone is told.
    #[cfg(target_os = "macos")]
    {
        let mut what = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid];
        let mut room = vec![0u8; ARGS_MOST];
        let mut size = room.len();
        // SAFETY: `what` is three ints and `room` is `size` bytes, both live for the call.
        let got = unsafe {
            libc::sysctl(
                what.as_mut_ptr(),
                what.len() as libc::c_uint,
                room.as_mut_ptr().cast(),
                &mut size,
                std::ptr::null_mut(),
                0,
            )
        };
        if let (0, Some((count, rest))) = (got, room[..size].split_first_chunk::<4>()) {
            let file = rest.iter().position(|b| *b == 0).unwrap_or(rest.len());
            return said(
                &rest[file..],
                usize::try_from(i32::from_ne_bytes(*count)).unwrap_or(0),
            );
        }
        // SAFETY: `room` is that many bytes and live for the call.
        let got = unsafe {
            libc::proc_pidpath(
                pid,
                room.as_mut_ptr().cast(),
                libc::PROC_PIDPATHINFO_MAXSIZE as u32,
            )
        };
        said(&room[..usize::try_from(got).unwrap_or(0)], 1)
    }
}

pub fn open(
    command: &[String],
    cwd: Option<&std::path::Path>,
    cols: u16,
    rows: u16,
) -> Result<Pane, Error> {
    let pair = {
        let _one = ONE_PTY.lock().unwrap_or_else(PoisonError::into_inner);
        native_pty_system().openpty(PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        })
    }
    .map_err(pty_err)?;
    let chosen = Some(preferred().shell).filter(|s| !s.is_empty());
    let shell = (command.first().cloned())
        .or(chosen)
        .unwrap_or_else(scute_config::store::default_shell);
    let mut cmd = CommandBuilder::new(shell);
    cmd.args(command.iter().skip(1));
    match cwd.filter(|d| d.is_dir()) {
        Some(dir) => cmd.cwd(dir),
        None => {
            if let Some(home) = scute_config::store::home_dir() {
                cmd.cwd(home);
            }
        }
    }
    integrate(&mut cmd, command.is_empty());
    let mut child = pair.slave.spawn_command(cmd).map_err(pty_err)?;
    let pid = child.process_id().and_then(|p| i32::try_from(p).ok());
    let mut killer = child.clone_killer();
    drop(pair.slave);

    let (out_tx, out_rx) = async_channel::bounded(OUT_CAP);
    let (in_tx, in_rx) = async_channel::bounded::<Input>(IN_CAP);
    let mut reader = pair.master.try_clone_reader().map_err(pty_err)?;
    // The merger holds one end while it listens: once it lets go, the reader stops and closes its side.
    #[cfg(unix)]
    let (stopped, stop) = std::io::pipe()?;
    // A handle of the reader's own to wait on: the master's closes with the writer, and its number is used again.
    #[cfg(unix)]
    let fd = (pair.master.as_raw_fd())
        // SAFETY: the master is open here, and lent only for this copy.
        .map(|fd| unsafe { BorrowedFd::borrow_raw(fd) }.try_clone_to_owned())
        .transpose()?;
    let mut writer = pair.master.take_writer().map_err(pty_err)?;
    let master = pair.master;
    let looks = out_tx.clone();

    // Reader, waiter and merger: exit is told when the child is gone and the reader has said all it will (its end, or
    // `DRAIN_WAIT` after the child, if a grandchild still holds the PTY open). The reader waits when the pane's
    // output is full, so the kernel's buffer fills and the program waits too.
    enum FromPty {
        Bytes(Vec<u8>),
        Eof,
        Exited(Option<i32>),
    }
    // Where the merger is: every row of `merge` below is one of these with one message.
    enum Phase {
        Running,
        ReaderDone,
        ChildGone { code: Option<i32>, until: Instant },
    }
    let (ptx, prx) = std::sync::mpsc::sync_channel::<FromPty>(OUT_CAP);
    let read_tx = ptx.clone();
    std::thread::Builder::new()
        .name("scute-pty-read".into())
        .spawn(move || {
            let mut buf = vec![0u8; 64 * 1024];
            loop {
                // Wait for bytes (or their end), or for the merger to let go: a grandchild may hold the terminal open
                // for ever, and a plain read would wait with it.
                #[cfg(unix)]
                if let Some(fd) = &fd {
                    let mut fds = [fd.as_raw_fd(), stopped.as_raw_fd()].map(|fd| libc::pollfd {
                        fd,
                        events: libc::POLLIN,
                        revents: 0,
                    });
                    // SAFETY: two descriptors held open for as long as this loop runs, and their count.
                    while unsafe { libc::poll(fds.as_mut_ptr(), 2, -1) } < 0
                        && std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted
                    {
                    }
                    if fds[1].revents != 0 {
                        return;
                    }
                }
                match reader.read(&mut buf) {
                    Ok(0) | Err(_) => {
                        let _ = read_tx.send(FromPty::Eof);
                        return;
                    }
                    Ok(n) => {
                        if read_tx.send(FromPty::Bytes(buf[..n].to_vec())).is_err() {
                            return;
                        }
                    }
                }
            }
        })?;
    std::thread::Builder::new()
        .name("scute-pty-wait".into())
        .spawn(move || {
            let code = child.wait().ok().map(|s| s.exit_code() as i32);
            let _ = ptx.send(FromPty::Exited(code));
        })?;
    std::thread::Builder::new()
        .name("scute-pty-out".into())
        .spawn(move || {
            #[cfg(unix)]
            let _stop = stop;
            let mut phase = Phase::Running;
            let code = loop {
                let got = match &phase {
                    Phase::ChildGone { until, .. } => {
                        prx.recv_timeout(until.saturating_duration_since(Instant::now()))
                    }
                    Phase::Running | Phase::ReaderDone => {
                        prx.recv().map_err(|_| RecvTimeoutError::Disconnected)
                    }
                };
                phase = match (phase, got) {
                    (phase, Ok(FromPty::Bytes(b))) => {
                        if out_tx.send_blocking(Output::Bytes(b)).is_err() {
                            return;
                        }
                        phase
                    }
                    (Phase::Running, Ok(FromPty::Eof)) => Phase::ReaderDone,
                    (Phase::ReaderDone, Ok(FromPty::Eof)) => Phase::ReaderDone,
                    (Phase::ChildGone { code, .. }, Ok(FromPty::Eof)) => break code,
                    (Phase::Running, Ok(FromPty::Exited(code))) => Phase::ChildGone {
                        code,
                        until: Instant::now() + DRAIN_WAIT,
                    },
                    (Phase::ReaderDone, Ok(FromPty::Exited(code))) => break code,
                    (phase @ Phase::ChildGone { .. }, Ok(FromPty::Exited(_))) => phase,
                    (Phase::ChildGone { code, .. }, Err(_)) => break code,
                    (Phase::Running | Phase::ReaderDone, Err(_)) => break None,
                };
            };
            let _ = out_tx.send_blocking(Output::Exited(code));
            let _ = out_tx.send_blocking(Output::Closed("the program ended".into()));
        })?;

    std::thread::Builder::new()
        .name("scute-pty-write".into())
        .spawn(move || {
            while let Ok(input) = in_rx.recv_blocking() {
                let ok = match input {
                    Input::Bytes(b) => writer.write_all(&b).and_then(|_| writer.flush()).is_ok(),
                    Input::Resize {
                        cols,
                        rows,
                        cell_w,
                        cell_h,
                    } => {
                        if let Err(e) = master.resize(PtySize {
                            rows,
                            cols,
                            // u32 math, saturated: u16 products overflow past 65535px panes.
                            pixel_width: (u32::from(cols) * u32::from(cell_w))
                                .min(u32::from(u16::MAX))
                                as u16,
                            pixel_height: (u32::from(rows) * u32::from(cell_h))
                                .min(u32::from(u16::MAX))
                                as u16,
                        }) {
                            // A size the PTY won't take is no reason to end the shell.
                            log::warn!("PTY resize failed: {e}");
                        }
                        true
                    }
                    // A local shell has no other client to take it back from.
                    Input::Claim => true,
                    // The terminal's foreground process group leader: its command line, and whether it is the shell itself.
                    Input::Look => {
                        #[cfg(unix)]
                        let leader = master.process_group_leader();
                        #[cfg(not(unix))]
                        let leader: Option<i32> = None;
                        let words = leader.map(command_line).unwrap_or_default();
                        let name = "foreground".to_owned();
                        let first = leader.is_none_or(|l| Some(l) == pid);
                        let payload = serde_json::json!({"words": words, "first": first});
                        looks.send_blocking(Output::Event { name, payload }).is_ok()
                    }
                };
                if !ok {
                    break;
                }
            }
            // The pane is gone (its tab or window closed, or the app quit): end its shell with it.
            let _ = killer.kill();
        })?;

    Ok(Pane {
        input: in_tx,
        output: out_rx,
        answers: Answers::Us,
        place: "local".into(),
        remote: None,
        pid,
    })
}

#[cfg(all(test, unix))]
mod tests {
    #[test]
    fn a_process_says_what_it_was_started_with() {
        let mut child = std::process::Command::new("sleep")
            .args(["5", "0"])
            .spawn()
            .unwrap();
        // The system tells a process's words a moment after it starts.
        let words = (0..100)
            .map(|_| {
                std::thread::sleep(std::time::Duration::from_millis(5));
                super::command_line(child.id() as i32)
            })
            .find(|words| !words.is_empty())
            .unwrap_or_default();
        child.kill().unwrap();
        child.wait().unwrap();
        assert_eq!(words, ["sleep", "5", "0"]);
        assert!(super::command_line(-1).is_empty());
    }
}
