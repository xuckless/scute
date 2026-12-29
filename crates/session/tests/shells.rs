//! Real shells through a real PTY, with a scratch HOME: each one Scute integrates must mark its prompts (OSC 133),
//! report its folder (OSC 7) and keep the marks when a prompt theme rebuilds the prompt before every command or the
//! terminal changes size. A shell that isn't installed is skipped.

use scute_session::{Backend, Input, Output, Pane};
use std::time::{Duration, Instant};

/// (shell, its startup file in the scratch HOME, a prompt theme in it that rebuilds the prompt before each one).
const SHELLS: [(&str, &str, &str); 4] = [
    ("zsh", ".zshrc", "precmd() { PS1='theme%# ' }\n"),
    ("bash", ".bashrc", "PROMPT_COMMAND='PS1=\"theme\\$ \"'\n"),
    (
        "fish",
        ".config/fish/config.fish",
        "function fish_prompt; printf 'theme> '; end\n",
    ),
    (
        "nu",
        ".config/nushell/config.nu",
        "$env.PROMPT_COMMAND = {|| 'theme' }\n",
    ),
];

/// What each step writes and the marks that must follow it, in order.
const STEPS: [(&str, &[&str]); 4] = [
    ("", &["\x1b]7;file://", "\x1b]133;A", "theme", "\x1b]133;B"]),
    (
        "echo hi\r",
        &[
            "\x1b]133;C;cmdline_url=echo%20hi",
            "hi\r\n",
            "\x1b]133;D;0",
            "\x1b]133;A",
            "theme",
        ],
    ),
    ("false\r", &["\x1b]133;D;1", "\x1b]133;A", "theme"]),
    (
        "echo $TERM_PROGRAM $SCUTE $LC_TERMINAL\r",
        &["Scute 1 Scute\r\n", "\x1b]133;D;0"],
    ),
];
/// Our own prompt's mark for a failed command, and (what is typed, whether the prompt after it shows the mark). The first
/// row is the prompt a new shell draws, after a startup file whose last command failed.
const FAILED: &str = "✘";
const MARKS: [(&str, bool); 4] = [
    ("", false),
    ("false\r", true),
    ("\r", true),
    ("true\r", false),
];
/// The shells whose own default prompt ours replaces, with their startup file.
const PROMPTS: [(&str, &str); 2] = [("zsh", ".zshrc"), ("bash", ".bashrc")];
const WAIT: Duration = Duration::from_secs(10);

/// Reads until every needle has shown up in order, or the wait runs out, and gives what was read up to the last one.
fn expect(pane: &Pane, seen: &mut Vec<u8>, needles: &[&str], shell: &str) -> String {
    let deadline = Instant::now() + WAIT;
    let mut at = 0;
    for needle in needles {
        loop {
            let found = seen[at..]
                .windows(needle.len())
                .position(|w| w == needle.as_bytes());
            if let Some(i) = found {
                at += i + needle.len();
                break;
            }
            assert!(
                Instant::now() < deadline,
                "{shell}: no {needle:?} in {:?}",
                String::from_utf8_lossy(seen)
            );
            match pane.output.try_recv() {
                Ok(Output::Bytes(b)) => seen.extend(b),
                Ok(other) => panic!("{shell}: {other:?} in {:?}", String::from_utf8_lossy(seen)),
                Err(_) => std::thread::sleep(Duration::from_millis(10)),
            }
        }
    }
    String::from_utf8_lossy(&seen.drain(..at).collect::<Vec<_>>()).into_owned()
}

fn open(shell: &str) -> Pane {
    let backend = Backend::Local {
        cwd: None,
        command: vec![shell.into()],
    };
    scute_session::open(&backend, 80, 24).expect("the shell starts")
}

fn send(pane: &Pane, input: Input) {
    pane.input
        .send_blocking(input)
        .expect("the pane takes input");
}

#[test]
fn shells_mark_prompts_through_themes_and_resizes() {
    let home = std::env::temp_dir().join(format!("scute-shells-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    for (_, file, theme) in SHELLS {
        let path = home.join(file);
        std::fs::create_dir_all(path.parent().expect("a folder")).expect("scratch HOME");
        std::fs::write(path, theme).expect("theme file");
    }
    // SAFETY: the only test in this binary, and no other thread has started yet.
    unsafe {
        for (k, sub) in [
            ("HOME", ""),
            ("XDG_DATA_HOME", ".local/share"),
            ("XDG_CONFIG_HOME", ".config"),
            ("XDG_STATE_HOME", ".local/state"),
        ] {
            std::env::set_var(k, home.join(sub));
        }
        for k in ["ZDOTDIR", "SCUTE_KIT", "PROMPT_COMMAND", "XDG_DATA_DIRS"] {
            std::env::remove_var(k);
        }
        std::env::set_var("REX_BLOCK", "block:another-pane");
    }
    let on_path = |s: &str| {
        std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
            .any(|d| d.join(s).is_file())
    };
    for (shell, _, _) in SHELLS {
        if !on_path(shell) {
            eprintln!("{shell} is not installed: skipped");
            continue;
        }
        // The command mark needs PS0; macOS still ships bash 3.2.
        let older = std::process::Command::new(shell)
            .args([
                "-c",
                "[ -n \"$BASH_VERSION\" ] && ((BASH_VERSINFO[0] * 100 + BASH_VERSINFO[1] < 404))",
            ])
            .status()
            .is_ok_and(|s| s.success());
        if older {
            eprintln!("this bash is older than 4.4: only its prompt is tried");
            continue;
        }
        let pane = open(shell);
        let mut seen = Vec::new();
        for (keys, marks) in STEPS {
            send(&pane, Input::Bytes(keys.into()));
            expect(&pane, &mut seen, marks, shell);
        }
        // A narrower window: the next command still runs between marks and the next prompt is marked again.
        send(
            &pane,
            Input::Resize {
                cols: 50,
                rows: 20,
                cell_w: 8,
                cell_h: 16,
            },
        );
        send(&pane, Input::Bytes(b"echo after\r".to_vec()));
        expect(
            &pane,
            &mut seen,
            &["after\r\n", "\x1b]133;D;0", "\x1b]133;A", "theme"],
            shell,
        );
        send(&pane, Input::Bytes(b"exit\r".to_vec()));
    }
    for (shell, file) in PROMPTS.into_iter().filter(|(s, _)| on_path(s)) {
        std::fs::write(home.join(file), "false\n").expect("startup file");
        let pane = open(shell);
        let mut seen = Vec::new();
        for (keys, marked) in MARKS {
            send(&pane, Input::Bytes(keys.into()));
            // Enter ends the line first: bash may still draw the prompt it stands at once more, in place.
            let marks = match keys {
                "" => &["\x1b]133;A", "\x1b]133;B"][..],
                _ => &["\n", "\x1b]133;A", "\x1b]133;B"],
            };
            let read = expect(&pane, &mut seen, marks, shell);
            let drawn = read.rsplit(marks[marks.len() - 2]).next().unwrap_or(&read);
            assert_eq!(
                drawn.contains(FAILED),
                marked,
                "{shell} after {keys:?}: {drawn:?}"
            );
        }
        send(&pane, Input::Bytes(b"echo \"[$REX_BLOCK]\"\r".to_vec()));
        expect(&pane, &mut seen, &["[]\r\n"], shell);
        send(&pane, Input::Bytes(b"exit\r".to_vec()));
    }
    let _ = std::fs::remove_dir_all(&home);
}
