#![cfg(unix)]
//! Scute's own agnoster (what a plain zsh or bash shows) against the Starship preset, who gets which prompt, and
//! Scute's agnoster preset for Starship against Oh My Zsh's agnoster itself: the same scripted states through a PTY
//! in both, the prompt row compared cell by cell (character, foreground, background) through scute-vt. Runs where
//! Oh My Zsh (`$OMZ`, else `~/.oh-my-zsh`) and Starship (`$STARSHIP`, else on PATH) are; skipped elsewhere. Reads
//! Oh My Zsh only: its cache goes to the scratch folder.

use portable_pty::{CommandBuilder, PtySize, native_pty_system};
use scute_vt::{Replies, Term};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// Wide enough that a Mac's long temporary folders stay in the prompt's row.
const COLS: u16 = 240;
const ROWS: u16 = 6;
const PRESET: &str = include_str!("../../../data/shell/starship/agnoster.toml");

/// (state, shell commands that set it up in the repo before the shell starts, folder under the repo to start in,
/// line typed before the prompt is read).
const STATES: &[(&str, &str, &str, &str)] = &[
    ("clean repo", "", "", ""),
    ("dirty", "echo more >> a", "", ""),
    ("staged", "echo more >> a && git add a", "", ""),
    (
        "staged and dirty",
        "echo more >> a && git add a && echo again >> a",
        "",
        "",
    ),
    ("untracked", "touch new", "", ""),
    ("detached", "git checkout -q --detach", "", ""),
    (
        "detached on a tag",
        "git tag v1 && git checkout -q v1",
        "",
        "",
    ),
    ("merging", "touch .git/MERGE_HEAD", "", ""),
    ("deep path in the repo", "mkdir -p d/e/f/g", "d/e/f/g", ""),
    ("failed command", "", "", "false"),
    ("background job", "", "", "sleep 30 &"),
    ("outside a repo", "", "../", ""),
    (
        "a branch name that looks like code",
        "git checkout -qb '$(id)%n`id`'",
        "",
        "",
    ),
];
/// States Scute's own agnoster shows differently: it asks git once, so no tag name and no merge mark.
const NOT_NATIVE: &[&str] = &["detached on a tag", "merging"];

fn text_of(path: &Path) -> &str {
    path.to_str().expect("a UTF-8 scratch path")
}

fn folder(program: &Path) -> &str {
    program.parent().map_or("/", text_of)
}

fn starship() -> Option<PathBuf> {
    std::env::var_os("STARSHIP")
        .map(PathBuf::from)
        .or_else(|| which("starship"))
}

/// A repository with one commit under `root`, then `setup`.
fn repo(root: &Path, i: usize, setup: &str) -> PathBuf {
    let repo = root.join(format!("repo{i}"));
    std::fs::create_dir_all(&repo).expect("repo");
    sh(
        &repo,
        "git init -q -b main && echo a > a && git add a && git commit -q -m a",
    );
    if !setup.is_empty() {
        sh(&repo, setup);
    }
    repo
}

/// Scute's shell folder as it writes it, copied under `root`.
fn integrations(root: &Path) -> PathBuf {
    sh(
        root,
        &format!("cp -r '{}/../../data/shell' .", env!("CARGO_MANIFEST_DIR")),
    );
    root.join("shell")
}

/// A shell started the way a Scute pane starts it, with `preset` chosen.
fn pane(
    shell: &str,
    ours: &Path,
    home: &Path,
    preset: &str,
    path: &str,
    cwd: &Path,
    typed: &str,
) -> (Cells, Vec<u8>) {
    let (zsh, rc) = (ours.join("zsh"), ours.join("bash/scute.bash"));
    let argv = match shell {
        "bash" => vec!["bash", "--rcfile", text_of(&rc)],
        other => vec![other, "-i"],
    };
    let env = [
        ("HOME", text_of(home)),
        ("ZDOTDIR", text_of(&zsh)),
        ("SCUTE_PROMPT", preset),
        ("PATH", path),
        ("COLORTERM", "truecolor"),
    ];
    let env = env
        .iter()
        .filter(|(k, _)| *k != "ZDOTDIR" || shell == "zsh")
        .copied()
        .collect::<Vec<_>>();
    prompt(&argv, &env, cwd, typed)
}

#[test]
fn a_plain_shell_draws_agnoster_like_the_preset() {
    let (Some(starship), Some(_), Some(_)) = (starship(), which("zsh"), which("bash")) else {
        eprintln!("skipped: needs zsh, bash and Starship");
        return;
    };
    let root = scratch("native");
    let (home, kit) = (root.join("home"), root.join("starship"));
    for d in [&home, &kit] {
        std::fs::create_dir_all(d).expect("dir");
    }
    let ours = integrations(&root);
    std::fs::write(home.join(".zshrc"), "setopt promptsubst\n").expect("zshrc");
    std::fs::write(
        kit.join(".zshrc"),
        format!(
            "export STARSHIP_CONFIG={}/starship/agnoster.toml\neval \"$(starship init zsh)\"\n",
            ours.display()
        ),
    )
    .expect("kit zshrc");
    let path = format!("{}:/usr/bin:/bin", folder(&starship));
    let mut differ = Vec::new();
    for (i, (state, setup, under, typed)) in STATES.iter().enumerate() {
        if NOT_NATIVE.contains(state) {
            continue;
        }
        let cwd = repo(&root, i, setup).join(under);
        let env = [
            ("HOME", text_of(&home)),
            ("ZDOTDIR", text_of(&kit)),
            ("PATH", path.as_str()),
        ];
        let (want, _) = prompt(&["zsh", "-i"], &env, &cwd, typed);
        for shell in ["zsh", "bash"] {
            let (got, raw) = pane(
                shell,
                &ours,
                &home,
                "agnoster",
                "/usr/bin:/bin",
                &cwd,
                typed,
            );
            if got != want || got.is_empty() {
                differ.push(format!(
                    "{shell}, {state}:\n  starship {want:?}\n  native   {got:?}\n  raw {:?}",
                    String::from_utf8_lossy(&raw[raw.len().saturating_sub(400)..])
                ));
            }
        }
    }
    let _ = std::fs::remove_dir_all(&root);
    assert!(differ.is_empty(), "{}", differ.join("\n"));
}

/// What a person's prompt row holds: ours (Powerline arrows), or theirs.
const ARROW: &str = "\u{e0b0}";
const MINE: &str = "mine>";
const ETC_RC: &str = ". /etc/bashrc\n";
const THEIR_TOML: (&str, &str) = (".config/starship.toml", "format = \"mine> \"\n");

/// (who, shell, files in their home, the chosen preset, the prompt row holds this; for [`ARROW`] false: it must not).
/// Rows that run Starship are skipped without it, fish rows without fish.
type Case = (
    &'static str,
    &'static str,
    &'static [(&'static str, &'static str)],
    &'static str,
    (&'static str, bool),
);
const CASES: &[Case] = &[
    (
        "plain zsh",
        "zsh",
        &[(".zshrc", "")],
        "agnoster",
        (ARROW, true),
    ),
    ("plain zsh, no files", "zsh", &[], "agnoster", (ARROW, true)),
    ("plain bash", "bash", &[], "agnoster", (ARROW, true)),
    (
        "plain bash on a distribution",
        "bash",
        &[(".bashrc", ETC_RC)],
        "agnoster",
        (ARROW, true),
    ),
    ("plain fish", "fish", &[], "agnoster", (ARROW, true)),
    (
        "zsh with set -u",
        "zsh",
        &[(".zshrc", "set -u\n")],
        "agnoster",
        (ARROW, true),
    ),
    (
        "bash with set -u",
        "bash",
        &[(".bashrc", "set -u\n")],
        "agnoster",
        (ARROW, true),
    ),
    (
        "preset plain, zsh",
        "zsh",
        &[(".zshrc", "")],
        "plain",
        (ARROW, false),
    ),
    ("preset plain, bash", "bash", &[], "plain", (ARROW, false)),
    (
        "their PROMPT",
        "zsh",
        &[(".zshrc", "PROMPT='mine> '\n")],
        "agnoster",
        (MINE, true),
    ),
    (
        "their theme hook",
        "zsh",
        &[(".zshrc", "precmd() { PS1='mine> ' }\n")],
        "agnoster",
        (MINE, true),
    ),
    (
        "their PS1",
        "bash",
        &[(".bashrc", "PS1='mine> '\n")],
        "agnoster",
        (MINE, true),
    ),
    (
        "their PROMPT_COMMAND",
        "bash",
        &[(".bashrc", "PROMPT_COMMAND='PS1=\"mine> \"'\n")],
        "agnoster",
        (MINE, true),
    ),
    (
        "their fish_prompt",
        "fish",
        &[(
            ".config/fish/config.fish",
            "function fish_prompt; printf 'mine> '; end\n",
        )],
        "agnoster",
        (MINE, true),
    ),
    (
        "their Starship config, zsh",
        "zsh",
        &[(".zshrc", "eval \"$(starship init zsh)\"\n"), THEIR_TOML],
        "agnoster",
        (MINE, true),
    ),
    (
        "their Starship config, bash",
        "bash",
        &[(".bashrc", "eval \"$(starship init bash)\"\n"), THEIR_TOML],
        "agnoster",
        (MINE, true),
    ),
    (
        "their STARSHIP_CONFIG",
        "zsh",
        &[
            (
                ".zshrc",
                "export STARSHIP_CONFIG=$HOME/s.toml\neval \"$(starship init zsh)\"\n",
            ),
            ("s.toml", "format = \"mine> \"\n"),
        ],
        "agnoster",
        (MINE, true),
    ),
    (
        "plain Starship, zsh",
        "zsh",
        &[(".zshrc", "eval \"$(starship init zsh)\"\n")],
        "agnoster",
        (ARROW, true),
    ),
    (
        "plain Starship, bash",
        "bash",
        &[(".bashrc", "eval \"$(starship init bash)\"\n")],
        "agnoster",
        (ARROW, true),
    ),
    (
        "plain Starship, preset plain",
        "zsh",
        &[(".zshrc", "eval \"$(starship init zsh)\"\n")],
        "plain",
        (ARROW, false),
    ),
];

#[test]
fn only_a_prompt_nobody_chose_is_replaced() {
    let root = scratch("cases");
    let ours = integrations(&root);
    let starship = starship();
    let path = match &starship {
        Some(s) => format!("{}:/usr/bin:/bin", folder(s)),
        None => "/usr/bin:/bin".into(),
    };
    for (i, (name, shell, files, preset, (text, shown))) in CASES.iter().enumerate() {
        let needs_starship = files.iter().any(|f| f.1.contains("starship init"));
        if which(shell).is_none() || (needs_starship && starship.is_none()) {
            eprintln!("{name}: skipped");
            continue;
        }
        let home = root.join(format!("home{i}"));
        std::fs::create_dir_all(&home).expect("home");
        for (file, content) in *files {
            let file = home.join(file);
            std::fs::create_dir_all(file.parent().expect("folder")).expect("folder");
            std::fs::write(file, content).expect("file");
        }
        let (cells, raw) = pane(shell, &ours, &home, preset, &path, &home, "");
        let row = cells.iter().map(|c| c.0.as_str()).collect::<String>();
        let raw = String::from_utf8_lossy(&raw);
        assert_eq!(row.contains(text), *shown, "{name}: {row:?} in {raw:?}");
        for bad in ["unbound variable", "parameter not set", "command not found"] {
            assert!(!raw.contains(bad), "{name}: {raw:?}");
        }
    }
    let _ = std::fs::remove_dir_all(&root);
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("scute-agnoster-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch");
    dir
}

fn which(name: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|d| d.join(name))
        .find(|p| p.is_file())
}

fn sh(dir: &Path, script: &str) {
    let ok = std::process::Command::new("/bin/sh")
        .arg("-c")
        .arg(script)
        .current_dir(dir)
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@t")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@t")
        .status()
        .expect("sh")
        .success();
    assert!(ok, "{script}");
}

/// Output until the shell has been quiet for a moment.
fn settle(rx: &mpsc::Receiver<Vec<u8>>, out: &mut Vec<u8>) {
    let end = Instant::now() + Duration::from_secs(8);
    while Instant::now() < end {
        match rx.recv_timeout(Duration::from_millis(1500)) {
            Ok(b) => out.extend(b),
            Err(_) if !out.is_empty() => return,
            Err(_) => {}
        }
    }
}

/// The cells left of the cursor on its row: (character, foreground, background).
type Cells = Vec<(String, Option<[u8; 3]>, Option<[u8; 3]>)>;

/// Runs `argv` with only `env` (and the basics) in `cwd`: the cells of the prompt, and everything it wrote.
fn prompt(argv: &[&str], env: &[(&str, &str)], cwd: &Path, typed: &str) -> (Cells, Vec<u8>) {
    let pair = native_pty_system()
        .openpty(PtySize {
            rows: ROWS,
            cols: COLS,
            pixel_width: 0,
            pixel_height: 0,
        })
        .expect("pty");
    let mut cmd = CommandBuilder::new(argv[0]);
    cmd.args(&argv[1..]);
    cmd.env_clear();
    let user = std::env::var("USER").unwrap_or_default();
    for (k, v) in [
        ("PATH", "/usr/bin:/bin"),
        ("TERM", "xterm-256color"),
        ("LANG", "en_US.UTF-8"),
        ("USER", &user),
        ("LOGNAME", &user),
    ]
    .iter()
    .chain(env)
    {
        cmd.env(k, v);
    }
    cmd.cwd(cwd);
    let mut child = pair.slave.spawn_command(cmd).expect("zsh");
    drop(pair.slave);
    let mut reader = pair.master.try_clone_reader().expect("reader");
    let mut writer = pair.master.take_writer().expect("writer");
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut buf = [0u8; 65536];
        while let Ok(n) = reader.read(&mut buf) {
            if n == 0 || tx.send(buf[..n].to_vec()).is_err() {
                break;
            }
        }
    });
    let mut out = Vec::new();
    settle(&rx, &mut out);
    if !typed.is_empty() {
        writer
            .write_all(format!("{typed}\r").as_bytes())
            .expect("type");
        settle(&rx, &mut out);
    }
    let _ = child.kill();
    let mut term = Term::new(COLS, ROWS, 100, Replies::Drop).expect("term");
    term.feed(&out);
    let frame = term.frame().expect("frame").expect("a frame");
    let cursor = frame.cursor.expect("cursor");
    let cells = frame.rows[usize::from(cursor.row)]
        .iter()
        .filter(|r| r.col < cursor.col)
        .flat_map(|r| {
            r.text.chars().map(move |c| {
                (
                    c.to_string(),
                    r.look.fg.map(|c| [c.0, c.1, c.2]),
                    r.look.bg.map(|c| [c.0, c.1, c.2]),
                )
            })
        })
        .collect::<Cells>();
    // Blank cells at the end are the same nothing in both.
    let end = cells
        .iter()
        .rposition(|c| c.0 != " " || c.2.is_some())
        .map_or(0, |i| i + 1);
    (cells[..end].to_vec(), out)
}

#[test]
fn starship_agnoster_matches_oh_my_zsh_cell_by_cell() {
    let omz = std::env::var_os("OMZ")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".oh-my-zsh")))
        .filter(|p| p.join("themes/agnoster.zsh-theme").exists());
    let starship = std::env::var_os("STARSHIP")
        .map(PathBuf::from)
        .or_else(|| which("starship"));
    let (Some(omz), Some(starship), Some(_)) = (omz, starship, which("zsh")) else {
        eprintln!("skipped: needs zsh, Oh My Zsh and Starship");
        return;
    };
    let root = scratch("omz");
    let home = root.join("home");
    let (zomz, zkit) = (root.join("omz"), root.join("kit"));
    for d in [&home, &zomz, &zkit] {
        std::fs::create_dir_all(d).expect("dir");
    }
    std::fs::write(
        zomz.join(".zshrc"),
        format!(
            "export ZSH={omz}\nZSH_CACHE_DIR={c}\nZSH_COMPDUMP={c}/zcompdump\nDISABLE_AUTO_UPDATE=true\n\
             ZSH_DISABLE_COMPFIX=true\nZSH_THEME=agnoster\nplugins=(git)\nsource $ZSH/oh-my-zsh.sh\n",
            omz = omz.display(),
            c = root.join("cache").display()
        ),
    )
    .expect("omz zshrc");
    std::fs::write(zkit.join("agnoster.toml"), PRESET).expect("preset");
    std::fs::write(
        zkit.join(".zshrc"),
        format!(
            "export STARSHIP_CONFIG={}\neval \"$(starship init zsh)\"\n",
            zkit.join("agnoster.toml").display()
        ),
    )
    .expect("kit zshrc");

    let path = format!("{}:/usr/bin:/bin", folder(&starship));
    let run = |zdotdir: &Path, cwd: &Path, typed| {
        let env = [
            ("HOME", text_of(&home)),
            ("ZDOTDIR", text_of(zdotdir)),
            ("PATH", path.as_str()),
        ];
        prompt(&["zsh", "-i"], &env, cwd, typed)
    };
    let mut differ = Vec::new();
    for (i, (state, setup, under, typed)) in STATES.iter().enumerate() {
        let cwd = repo(&root, i, setup).join(under);
        let (a, raw_a) = run(&zomz, &cwd, typed);
        let (b, raw_b) = run(&zkit, &cwd, typed);
        if a != b || a.is_empty() {
            let text = |c: &Cells| c.iter().map(|c| c.0.as_str()).collect::<String>();
            differ.push(format!(
                "{state}:\n  omz  {:?}\n  kit  {:?}\n  omz cells {a:?}\n  kit cells {b:?}\n  raw omz {:?}\n  raw kit {:?}",
                text(&a),
                text(&b),
                String::from_utf8_lossy(&raw_a[raw_a.len().saturating_sub(300)..]),
                String::from_utf8_lossy(&raw_b[raw_b.len().saturating_sub(300)..]),
            ));
        }
    }
    let _ = std::fs::remove_dir_all(&root);
    assert!(differ.is_empty(), "{}", differ.join("\n"));
}
