//! One Scute for each config folder and display: a later start hands what it was asked for to the one running, which
//! opens a window for it, and ends. One that gets no answer starts as if it were alone.

use crate::args::{LAUNCH, Launch};
use crate::restore::{Saved, SavedTab, State};
use parallax::gpui::App;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// What another start was asked for, and where it was run.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Ask {
    pub cwd: PathBuf,
    pub launch: Launch,
}

impl Ask {
    /// The window it opens: what its tabs start as, and what the command line leaves for the first pane. A bare
    /// `scute` is a new window like any other, in that folder; a folder or a program starts it as a first start would.
    fn opens(self) -> (State, Launch) {
        let Ask { cwd, mut launch } = self;
        if launch == Launch::default() {
            let tab = SavedTab {
                name: None,
                panes: Saved::Pane(cwd.display().to_string()),
            };
            let state = State {
                tabs: vec![tab],
                ..State::beside()
            };
            return (state, launch);
        }
        launch.folder = Some(launch.folder.map_or(cwd.clone(), |f| cwd.join(f)));
        (State::beside(), launch)
    }

    fn open(self, cx: &mut App) {
        let (state, launch) = self.opens();
        if let Ok(mut l) = LAUNCH.lock() {
            *l = launch;
        }
        crate::shell::another(state, cx);
    }
}

/// Opens `folder` as the system handed it over (the Finder's menu, the Dock): in the first window while Scute starts,
/// else in one of its own.
pub fn open_folder(folder: PathBuf, cx: &mut App) {
    let launch = Launch {
        folder: Some(folder.clone()),
        command: Vec::new(),
    };
    if cx.has_global::<crate::live::Live>() {
        let cwd = folder;
        return Ask { cwd, launch }.open(cx);
    }
    if let Ok(mut l) = LAUNCH.lock() {
        *l = launch;
    }
}

#[cfg(unix)]
mod socket {
    use super::Ask;
    use std::fs::File;
    use std::io::{ErrorKind, Read, Write};
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::{Path, PathBuf};
    use std::time::Duration;

    /// How long a start waits for the running one to answer before it goes on alone.
    pub const WAIT: Duration = Duration::from_secs(2);
    /// The most an ask may be: a folder and a command line.
    const MOST: u64 = 1 << 20;

    /// What a start finds at the socket.
    pub enum Claim {
        /// Nobody was there: later starts will come to this one.
        First(UnixListener),
        /// The one running took it over.
        Handed,
        /// Nobody can be listened for, or the one there didn't answer.
        Alone,
    }

    /// Where the Scute of this config folder, on this display, listens.
    pub fn path() -> Option<PathBuf> {
        let config = scute_config::store::config_dir()?;
        let of = [
            Some(config.clone().into_os_string()),
            std::env::var_os("WAYLAND_DISPLAY"),
            std::env::var_os("DISPLAY"),
        ];
        let name = of.iter().flatten().flat_map(|o| o.as_encoded_bytes());
        let hash = name.fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
            (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3)
        });
        let dir = std::env::var_os("XDG_RUNTIME_DIR").map_or(config, PathBuf::from);
        Some(dir.join(format!("scute-{hash:016x}.sock")))
    }

    pub fn claim(socket: &Path, ask: &Ask, wait: Duration) -> Claim {
        // Held while looking and binding, so two starts at once can't both be the first.
        let guard = socket
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| {
                File::options()
                    .create(true)
                    .append(true)
                    .mode(0o600)
                    .open(socket.with_extension("lock"))
            })
            .and_then(|f| f.lock().map(|()| f));
        let claimed = guard.and_then(|guard| match UnixStream::connect(socket) {
            Ok(stream) => {
                drop(guard);
                hand(stream, ask, wait).map(|()| Claim::Handed)
            }
            // A socket left by one that is gone, or none.
            Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::ConnectionRefused) => {
                let _ = std::fs::remove_file(socket);
                let listener = UnixListener::bind(socket)?;
                std::fs::set_permissions(socket, std::fs::Permissions::from_mode(0o600))?;
                Ok(Claim::First(listener))
            }
            Err(e) => Err(e),
        });
        claimed.unwrap_or_else(|e| {
            log::warn!("another Scute: {e}");
            Claim::Alone
        })
    }

    /// Sends `ask` and waits for the byte that says it will be opened.
    fn hand(mut stream: UnixStream, ask: &Ask, wait: Duration) -> std::io::Result<()> {
        stream.set_read_timeout(Some(wait))?;
        stream.set_write_timeout(Some(wait))?;
        stream.write_all(&serde_json::to_vec(ask)?)?;
        stream.shutdown(std::net::Shutdown::Write)?;
        stream.read_exact(&mut [0])
    }

    /// Each ask that arrives, with the line to answer it on, read off the window's thread.
    pub fn serve(listener: UnixListener) -> async_channel::Receiver<(Ask, UnixStream)> {
        let (asks, heard) = async_channel::unbounded();
        let thread = std::thread::Builder::new().name("another-scute".into());
        let served = thread.spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let mut said = Vec::new();
                let read = stream
                    .set_read_timeout(Some(WAIT))
                    .and_then(|()| (&mut stream).take(MOST).read_to_end(&mut said));
                let ask = read.and_then(|_| Ok(serde_json::from_slice(&said)?));
                match ask.map(|ask| asks.send_blocking((ask, stream))) {
                    Ok(Ok(())) => {}
                    // Nobody takes them any more.
                    Ok(Err(_)) => break,
                    Err(e) => log::warn!("another Scute: {e}"),
                }
            }
        });
        if let Err(e) = served {
            log::warn!("another Scute: {e}");
        }
        heard
    }
}

/// Runs the app, or hands this start to the one already running.
#[cfg(unix)]
pub fn run(launch: Launch) -> Result<(), parallax::platform::Error> {
    use socket::Claim;
    use std::io::Write;
    let ask = std::env::current_dir().map(|cwd| Ask { cwd, launch });
    let claim = match (socket::path(), &ask) {
        (Some(path), Ok(ask)) => socket::claim(&path, ask, socket::WAIT),
        (None, _) | (_, Err(_)) => Claim::Alone,
    };
    let asks = match claim {
        Claim::Handed => {
            log::info!("the running Scute opens a window for this start");
            return Ok(());
        }
        Claim::First(listener) => Some(socket::serve(listener)),
        Claim::Alone => None,
    };
    parallax::run(move |cx| {
        crate::shell::open(cx);
        let Some(asks) = asks else { return };
        cx.spawn(async move |cx| {
            while let Ok((ask, mut line)) = asks.recv().await {
                // Answered by the window's thread, so only a Scute that still works takes a start over. One that gave
                // up waiting has shut its end: its window is its own.
                if line.write_all(&[1]).is_ok() {
                    cx.update(|cx| ask.open(cx));
                }
            }
        })
        .detach();
    })
}

/// Windows: Parallax's single instance (a named mutex and a window message).
#[cfg(windows)]
pub fn run(_: Launch) -> Result<(), parallax::platform::Error> {
    use crate::args::Parsed;
    use parallax_desktop_app_lifecycle::{Error, claim_single_instance};
    parallax::run(|cx| {
        let config = scute_config::store::config_dir().unwrap_or_default();
        let hash = (config.as_os_str().as_encoded_bytes().iter())
            .fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
                (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3)
            });
        let claim = claim_single_instance(
            &format!("cc.skink.Scute.{hash:016x}"),
            |other, cx| {
                let words = other.arguments.into_iter().skip(1);
                if let Ok(Parsed::Run(launch)) = crate::args::parse(words) {
                    let cwd = other.working_directory.into();
                    Ask { cwd, launch }.open(cx)
                }
            },
            cx,
        );
        cx.spawn(async move |cx| match claim.await {
            Err(Error::AnotherCopyIsRunning) => cx.update(|cx| cx.quit()),
            claimed => {
                cx.update(crate::shell::open);
                // The claim holds as long as it is kept: for as long as the app runs.
                let _held = claimed.inspect_err(|e| log::warn!("another Scute: {e}"));
                std::future::pending::<()>().await
            }
        })
        .detach();
    })
}

#[cfg(all(test, unix))]
mod tests {
    use super::socket::{Claim, claim, serve};
    use super::*;
    use std::io::Write;
    use std::time::Duration;

    fn ask(folder: Option<&str>, command: &[&str]) -> Ask {
        Ask {
            cwd: "/here".into(),
            launch: Launch {
                folder: folder.map(PathBuf::from),
                command: command.iter().map(|w| w.to_string()).collect(),
            },
        }
    }

    /// What is at the socket when a start comes.
    enum There {
        Nobody,
        LeftOver,
        Answers,
        Hangs,
    }

    #[test]
    fn a_start_finds_the_running_one() {
        let dir = std::env::temp_dir().join(format!("scute-instance-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a folder to test in");
        let rows = [
            ("nobody", There::Nobody, "first"),
            ("left over", There::LeftOver, "first"),
            ("running", There::Answers, "handed"),
            ("hung", There::Hangs, "alone"),
        ];
        let said = |c: &Claim| match c {
            Claim::First(_) => "first",
            Claim::Handed => "handed",
            Claim::Alone => "alone",
        };
        for (name, there, want) in rows {
            let path = dir.join(name);
            let wait = Duration::from_millis(300);
            let asked = ask(Some("a b"), &["ls", "-l"]);
            let first = || match claim(&path, &asked, wait) {
                Claim::First(l) => l,
                _ => panic!("{name}: no first"),
            };
            let running = match there {
                There::Nobody => None,
                There::LeftOver => {
                    drop(first());
                    None
                }
                There::Hangs => Some(first()),
                There::Answers => {
                    let asks = serve(first());
                    let want = asked.clone();
                    std::thread::spawn(move || {
                        let (got, mut line) = asks.recv_blocking().expect("an ask");
                        assert_eq!(got, want);
                        line.write_all(&[1]).expect("an answer");
                    });
                    None
                }
            };
            assert_eq!(said(&claim(&path, &asked, wait)), want, "{name}");
            drop(running);
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn another_start_opens_from_its_folder() {
        let pane = |dir: &str| {
            vec![SavedTab {
                name: None,
                panes: Saved::Pane(dir.into()),
            }]
        };
        // name, what was asked, the window's tabs, the folder left for its first pane
        let rows = [
            ("bare", ask(None, &[]), pane("/here"), None),
            ("a folder", ask(Some("src"), &[]), vec![], Some("/here/src")),
            ("a full one", ask(Some("/tmp"), &[]), vec![], Some("/tmp")),
            ("a program", ask(None, &["htop"]), vec![], Some("/here")),
        ];
        for (name, asked, tabs, folder) in rows {
            let command = asked.launch.command.clone();
            let (state, launch) = asked.opens();
            assert_eq!(state.tabs, tabs, "{name}");
            assert_eq!(launch.folder, folder.map(PathBuf::from), "{name}");
            assert_eq!(launch.command, command, "{name}");
        }
    }
}
