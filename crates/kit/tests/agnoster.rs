#![cfg(unix)]
//! Seesaw's agnoster preset for Starship against Oh My Zsh's agnoster itself: the same scripted states through a PTY
//! in both, the prompt row compared cell by cell (character, foreground, background) through seesaw-vt. Runs where
//! Oh My Zsh (`$OMZ`, else `~/.oh-my-zsh`) and Starship (`$STARSHIP`, else on PATH) are; skipped elsewhere. Reads
//! Oh My Zsh only: its cache goes to the scratch folder.

use portable_pty::{CommandBuilder, PtySize, native_pty_system};
use seesaw_vt::{Replies, Term};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

const COLS: u16 = 120;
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
];

fn scratch() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("seesaw-agnoster-{}", std::process::id()));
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

fn prompt(
    zdotdir: &Path,
    home: &Path,
    cwd: &Path,
    starship: &Path,
    typed: &str,
) -> (Cells, Vec<u8>) {
    let pair = native_pty_system()
        .openpty(PtySize {
            rows: ROWS,
            cols: COLS,
            pixel_width: 0,
            pixel_height: 0,
        })
        .expect("pty");
    let mut cmd = CommandBuilder::new("zsh");
    cmd.arg("-i");
    cmd.env_clear();
    let path = format!(
        "{}:/usr/bin:/bin",
        starship.parent().unwrap_or(Path::new("/")).display()
    );
    for (k, v) in [
        ("HOME", home.display().to_string()),
        ("ZDOTDIR", zdotdir.display().to_string()),
        ("PATH", path),
        ("TERM", "xterm-256color".into()),
        ("LANG", "en_US.UTF-8".into()),
        ("USER", std::env::var("USER").unwrap_or_default()),
        ("LOGNAME", std::env::var("USER").unwrap_or_default()),
    ] {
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
    let root = scratch();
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

    let mut differ = Vec::new();
    for (i, (state, setup, under, typed)) in STATES.iter().enumerate() {
        let repo = root.join(format!("repo{i}"));
        std::fs::create_dir_all(&repo).expect("repo");
        sh(
            &repo,
            "git init -q -b main && echo a > a && git add a && git commit -q -m a",
        );
        if !setup.is_empty() {
            sh(&repo, setup);
        }
        let cwd = repo.join(under);
        let (a, raw_a) = prompt(&zomz, &home, &cwd, &starship, typed);
        let (b, raw_b) = prompt(&zkit, &home, &cwd, &starship, typed);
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
