//! What the kit's shell tests share: the kinds of home people's zsh lives in, starting `zsh` the way a pane does, and a
//! scratch home. Each test file is its own program, so the environment each sets is its own.
#![allow(dead_code)]

use seesaw_session::{Backend, Input, Output};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub const OMZ_RC: &str = "export ZSH=$HOME/.oh-my-zsh\nZSH_THEME=robbyrussell\nplugins=(git)\nsource $ZSH/oh-my-zsh.sh\n";

/// (home, files in it as (path, text), whether Oh My Zsh is copied in). Add a row for another way people's zsh is set up.
pub const HOMES: &[(&str, &[(&str, &str)], bool)] = &[
    ("no zsh files at all", &[], false),
    (
        "their own prompt, and a PATH built from scratch",
        &[(".zshrc", "PROMPT='mine> '\nexport PATH=/usr/bin:/bin\n")],
        false,
    ),
    (
        "a ZDOTDIR set in .zshenv",
        &[
            (".zshenv", "export ZDOTDIR=$HOME/zd\n"),
            ("zd/.zshrc", "PROMPT='mine> '\nprint -r -- their-zdotdir\n"),
        ],
        false,
    ),
    (
        "a theme that rebuilds the prompt before every prompt",
        &[(".zshrc", "precmd() { PS1='theme%# ' }\n")],
        false,
    ),
    ("Oh My Zsh", &[(".zshrc", OMZ_RC)], true),
];

/// Starts `zsh` in the process's current environment and returns how long the first prompt took and everything shown
/// up to the probe's answer.
pub fn start(probe: &str) -> (Duration, String) {
    let pane = seesaw_session::open(
        &Backend::Local {
            cwd: None,
            command: vec!["zsh".into()],
        },
        400,
        20,
    )
    .expect("zsh starts");
    let (began, deadline) = (Instant::now(), Instant::now() + Duration::from_secs(30));
    let (mut seen, mut first, mut probed) = (Vec::new(), None, false);
    while Instant::now() < deadline {
        match pane.output.try_recv() {
            Ok(Output::Bytes(b)) => seen.extend(b),
            Ok(Output::Closed(_)) => break,
            Ok(_) => {}
            Err(_) => std::thread::sleep(Duration::from_millis(5)),
        }
        let shown = String::from_utf8_lossy(&seen);
        if first.is_none() && shown.contains("\x1b]133;B") {
            first = Some(began.elapsed());
        }
        if first.is_some() && !probed {
            probed = true;
            pane.input
                .send_blocking(Input::Bytes(probe.as_bytes().to_vec()))
                .expect("input");
        }
    }
    (
        first.expect("a first prompt"),
        String::from_utf8_lossy(&seen).into_owned(),
    )
}

pub fn sh(args: &[&str]) {
    let ok = std::process::Command::new(args[0])
        .args(&args[1..])
        .status()
        .is_ok_and(|s| s.success());
    assert!(ok, "{args:?}");
}

/// Points the process at a fresh home and data folder under `root`: nothing of the real ones is read or written.
pub fn use_home(root: &Path, name: &str) -> PathBuf {
    let home = root.join(name);
    std::fs::create_dir_all(&home).expect("home");
    // SAFETY: the only test in this binary, and no other thread is running yet.
    unsafe {
        std::env::set_var("XDG_DATA_HOME", root.join("data"));
        for (k, sub) in [
            ("HOME", ""),
            ("XDG_CONFIG_HOME", ".config"),
            ("XDG_STATE_HOME", ".state"),
            ("XDG_CACHE_HOME", ".cache"),
        ] {
            std::env::set_var(k, home.join(sub));
        }
        for k in ["ZDOTDIR", "SEESAW_ZDOTDIR", "SEESAW_KIT", "STARSHIP_CONFIG"] {
            std::env::remove_var(k);
        }
    }
    home
}
