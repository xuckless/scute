//! A shell on this machine through a PTY. Two threads: one reads the program, one writes to it.

use crate::{Answers, Error, Input, Output, Pane};
use portable_pty::{CommandBuilder, PtySize, native_pty_system};
use std::io::{Read, Write};

fn pty_err(e: impl std::fmt::Display) -> Error {
    Error::Pty(e.to_string())
}

pub fn open(program: Option<&str>, cols: u16, rows: u16) -> Result<Pane, Error> {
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
    if let Ok(home) = std::env::var("HOME") {
        cmd.cwd(home);
    }
    let mut child = pair.slave.spawn_command(cmd).map_err(pty_err)?;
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
        })?;

    Ok(Pane {
        input: in_tx,
        output: out_rx,
        answers: Answers::Us,
        place: "local".into(),
    })
}
