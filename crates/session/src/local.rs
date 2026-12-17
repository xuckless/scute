//! A shell on this machine through a PTY. Two threads: one reads the program, one writes to it.

use crate::{Answers, Error, Input, Output, Pane};
use portable_pty::{CommandBuilder, PtySize, native_pty_system};
use std::io::{Read, Write};

fn pty_err(e: impl std::fmt::Display) -> Error {
    Error::Pty(e.to_string())
}

/// The file name of the program a command runs.
fn shell_name(argv: &[std::ffi::OsString]) -> Option<&str> {
    std::path::Path::new(argv.first()?).file_name()?.to_str()
}

/// Our zsh integration (data/shell): zsh starts with ZDOTDIR on our directory, whose .zshenv puts the owner's own
/// ZDOTDIR back, reads their files and adds the OSC 133 prompt marks. No file of theirs is touched. Without a place
/// to write it, zsh starts plain.
fn mark_zsh_prompts(cmd: &mut CommandBuilder) {
    const FILES: [(&str, &str); 2] = [
        (".zshenv", include_str!("../../../data/shell/.zshenv")),
        ("seesaw.zsh", include_str!("../../../data/shell/seesaw.zsh")),
    ];
    let Some(dir) = dirs_data().map(|d| d.join("seesaw/shell/zsh")) else {
        return;
    };
    let written = std::fs::create_dir_all(&dir).and_then(|_| {
        FILES
            .iter()
            .try_for_each(|(name, text)| std::fs::write(dir.join(name), text))
    });
    if let Err(e) = written {
        log::warn!("zsh integration not written to {}: {e}", dir.display());
        return;
    }
    if let Ok(own) = std::env::var("ZDOTDIR") {
        cmd.env("SEESAW_ZDOTDIR", own);
    }
    cmd.env("ZDOTDIR", dir);
}

/// Writes our zsh integration to `~/.local/share/seesaw/shell/zsh` (where a shell Seesaw doesn't start, such as
/// Rex's, sources it from) and gives the directory; `None` when it can't be written.
pub fn install_zsh() -> Option<std::path::PathBuf> {
    const FILES: [(&str, &str); 2] = [
        (".zshenv", include_str!("../../../data/shell/.zshenv")),
        ("seesaw.zsh", include_str!("../../../data/shell/seesaw.zsh")),
    ];
    let dir = dirs_data()?.join("seesaw/shell/zsh");
    let written = std::fs::create_dir_all(&dir).and_then(|_| {
        FILES
            .iter()
            .try_for_each(|(name, text)| std::fs::write(dir.join(name), text))
    });
    match written {
        Ok(()) => Some(dir),
        Err(e) => {
            log::warn!("zsh integration not written to {}: {e}", dir.display());
            None
        }
    }
}

/// `$XDG_DATA_HOME`, else `~/.local/share`.
fn dirs_data() -> Option<std::path::PathBuf> {
    std::env::var_os("XDG_DATA_HOME")
        .map(Into::into)
        .or_else(|| {
            std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".local/share"))
        })
}

pub fn open(
    program: Option<&str>,
    cwd: Option<&std::path::Path>,
    cols: u16,
    rows: u16,
) -> Result<Pane, Error> {
    let pair = native_pty_system()
        .openpty(PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(pty_err)?;
    let shell = program
        .map(str::to_owned)
        .or_else(|| std::env::var("SHELL").ok())
        .unwrap_or_else(|| "/bin/sh".into());
    let mut cmd = CommandBuilder::new(shell);
    cmd.env("TERM", "xterm-256color");
    cmd.env("COLORTERM", "truecolor");
    cmd.env("TERM_PROGRAM", "seesaw");
    cmd.env("TERM_PROGRAM_VERSION", env!("CARGO_PKG_VERSION"));
    match cwd.filter(|d| d.is_dir()) {
        Some(dir) => cmd.cwd(dir),
        None => {
            if let Ok(home) = std::env::var("HOME") {
                cmd.cwd(home);
            }
        }
    }
    if shell_name(cmd.get_argv()) == Some("zsh") {
        mark_zsh_prompts(&mut cmd);
    }
    let mut child = pair.slave.spawn_command(cmd).map_err(pty_err)?;
    let mut killer = child.clone_killer();
    drop(pair.slave);

    let (out_tx, out_rx) = async_channel::unbounded();
    let (in_tx, in_rx) = async_channel::unbounded::<Input>();
    let mut reader = pair.master.try_clone_reader().map_err(pty_err)?;
    let mut writer = pair.master.take_writer().map_err(pty_err)?;
    let master = pair.master;

    std::thread::Builder::new()
        .name("seesaw-pty-read".into())
        .spawn(move || {
            let mut buf = vec![0u8; 64 * 1024];
            loop {
                match reader.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        if out_tx
                            .send_blocking(Output::Bytes(buf[..n].to_vec()))
                            .is_err()
                        {
                            return;
                        }
                    }
                }
            }
            let code = child.wait().ok().map(|s| s.exit_code() as i32);
            let _ = out_tx.send_blocking(Output::Exited(code));
            let _ = out_tx.send_blocking(Output::Closed("the program ended".into()));
        })?;

    std::thread::Builder::new()
        .name("seesaw-pty-write".into())
        .spawn(move || {
            while let Ok(input) = in_rx.recv_blocking() {
                let ok = match input {
                    Input::Bytes(b) => writer.write_all(&b).and_then(|_| writer.flush()).is_ok(),
                    Input::Resize {
                        cols,
                        rows,
                        cell_w,
                        cell_h,
                    } => master
                        .resize(PtySize {
                            rows,
                            cols,
                            pixel_width: cols * cell_w,
                            pixel_height: rows * cell_h,
                        })
                        .is_ok(),
                    // A local shell has no other client to take it back from.
                    Input::Claim => true,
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
    })
}
