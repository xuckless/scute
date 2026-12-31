//! The shell kit: what a host already has (shell, prompt, plugin manager), Starship and Sheldon installed into
//! Scute's own data folder on one click, and one-click agent setup. Nothing here edits a dotfile of the person's:
//! the shells Scute starts find the kit through `STARSHIP_CONFIG` and `SHELDON_CONFIG_DIR` (see `scute-session`
//! `local`), and every change is undone by removing what was added. The one exception is [`dotfile`], on the
//! person's press.

use scute_config::store::{
    AGNOSTER_FILE, COLOURS_FILE, KIT_BIN as BIN, KIT_DIR as KIT, KIT_ENV, KIT_ON as ON,
    PROMPT_FILE, USER_BINS, program, write_atomic,
};
use scute_config::{Roles, ShellKit, Tool, tool_name_ok};
use serde_json::{Map, Value, json};
use skill::{SKILL_DIR, add_skill, links, ours, remove_skill};
use std::path::{Path, PathBuf};
use std::process::Command;

/// Something a host has that the offer talks about. The id is the key in `shell.json` `names`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kit {
    Zsh,
    Bash,
    Fish,
    Nu,
    Starship,
    Sheldon,
    OhMyZsh,
    Prezto,
    Zinit,
    Powerlevel10k,
}

/// How each thing shows itself: (it, its id, env vars that name it, paths under home, programs on PATH).
/// Shells are found by `$SHELL`'s file name being the id. Add a row to find something new.
const SIGNS: &[(Kit, &str, &[&str], &[&str], &[&str])] = &[
    (Kit::Zsh, "zsh", &[], &[], &[]),
    (Kit::Bash, "bash", &[], &[], &[]),
    (Kit::Fish, "fish", &[], &[], &[]),
    (Kit::Nu, "nu", &[], &[], &[]),
    (
        Kit::Starship,
        "starship",
        &["STARSHIP_SHELL"],
        &[".config/starship.toml"],
        &["starship"],
    ),
    (
        Kit::Sheldon,
        "sheldon",
        &[],
        &["config/sheldon/plugins.toml"],
        &["sheldon"],
    ),
    (Kit::OhMyZsh, "ohMyZsh", &["ZSH"], &[".oh-my-zsh"], &[]),
    (Kit::Prezto, "prezto", &[], &[".zprezto", ".zpreztorc"], &[]),
    (
        Kit::Zinit,
        "zinit",
        &["ZINIT_HOME"],
        &[".local/share/zinit", ".zinit"],
        &[],
    ),
    (
        Kit::Powerlevel10k,
        "powerlevel10k",
        &["POWERLEVEL9K_MODE"],
        &[".p10k.zsh"],
        &[],
    ),
];
const SHELLS: usize = 4;

/// A file in `SIGNS` that starts so is in the config folder: `$XDG_CONFIG_HOME`, else `~/.config`. Starship only
/// ever reads `~/.config`, so its row names that.
const CONFIG: &str = "config/";

/// Where `file` of `SIGNS` is for someone with this `home` and `$XDG_CONFIG_HOME`.
fn placed(file: &str, home: &Path, xdg: Option<PathBuf>) -> PathBuf {
    match file.strip_prefix(CONFIG) {
        Some(rest) => xdg
            .filter(|x| x.is_absolute())
            .unwrap_or_else(|| home.join(".config"))
            .join(rest),
        None => home.join(file),
    }
}

/// The person has their own config for this tool (a file `SIGNS` names under home): the kit leaves the tool's
/// config to them, and writes, and points the shell at, none of its own.
fn their_config(tool: &str) -> bool {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    SIGNS.iter().filter(|s| s.1 == tool).any(|s| {
        let xdg = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from);
        home.as_ref()
            .is_some_and(|h| s.3.iter().any(|f| placed(f, h, xdg.clone()).exists()))
    })
}

impl Kit {
    pub fn id(self) -> &'static str {
        SIGNS.iter().find(|s| s.0 == self).map_or("", |s| s.1)
    }
    pub fn is_shell(self) -> bool {
        SIGNS[..SHELLS].iter().any(|s| s.0 == self)
    }
}

/// What this host has, from its environment and files. Pure: `env` reads a variable, `exists` asks about a path.
pub fn detect(env: &dyn Fn(&str) -> Option<String>, exists: &dyn Fn(&Path) -> bool) -> Vec<Kit> {
    // No home means no home files to find: an empty HOME would make the checks cwd-relative.
    let home = env("HOME").filter(|h| !h.is_empty()).map(PathBuf::from);
    let shell = env("SHELL").unwrap_or_default();
    let shell = Path::new(&shell)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("");
    let path = env("PATH").unwrap_or_default();
    let dirs: Vec<PathBuf> = std::env::split_paths(&path)
        .chain(
            home.iter()
                .flat_map(|h| USER_BINS.iter().map(|d| h.join(d))),
        )
        .collect();
    SIGNS
        .iter()
        .filter(|(kit, id, vars, files, programs)| {
            (kit.is_shell() && shell == *id)
                || vars.iter().any(|v| env(v).is_some_and(|s| !s.is_empty()))
                || home.as_ref().is_some_and(|h| {
                    let xdg = env("XDG_CONFIG_HOME").map(PathBuf::from);
                    files.iter().any(|f| exists(&placed(f, h, xdg.clone())))
                })
                || programs
                    .iter()
                    .any(|p| dirs.iter().any(|d| exists(&d.join(p))))
        })
        .map(|s| s.0)
        .collect()
}

/// A POSIX sh script that prints the id of each thing a remote host has, one a line, for `parse_probe`. Run it over
/// the session (Rex or ssh): it reads only, and only what `detect` reads here.
pub fn probe_script() -> String {
    SIGNS
        .iter()
        .map(|(kit, id, vars, files, programs)| {
            let tests = kit
                .is_shell()
                .then(|| format!("[ \"${{SHELL##*/}}\" = {id} ]"))
                .into_iter()
                .chain(vars.iter().map(|v| format!("[ -n \"${v}\" ]")))
                .chain(files.iter().map(|f| match f.strip_prefix(CONFIG) {
                    Some(rest) => format!("[ -e \"${{XDG_CONFIG_HOME:-$HOME/.config}}/{rest}\" ]"),
                    None => format!("[ -e \"$HOME/{f}\" ]"),
                }))
                .chain(programs.iter().flat_map(|p| {
                    std::iter::once(format!("command -v {p} >/dev/null 2>&1")).chain(
                        USER_BINS.iter().map(move |d| match d.starts_with('/') {
                            true => format!("[ -x {d}/{p} ]"),
                            false => format!("[ -x \"$HOME/{d}/{p}\" ]"),
                        }),
                    )
                }))
                .collect::<Vec<_>>()
                .join(" || ");
            format!("{{ {tests}; }} && echo {id}\n")
        })
        .collect()
}

/// The things a probe's output names.
pub fn parse_probe(out: &str) -> Vec<Kit> {
    SIGNS
        .iter()
        .filter(|s| out.lines().any(|l| l.trim() == s.1))
        .map(|s| s.0)
        .collect()
}

/// The offer row's text: what was found, by its names in `shell.json`.
pub fn found_line(kit: &ShellKit, found: &[Kit]) -> String {
    let name = |k: Kit| {
        kit.names
            .get(k.id())
            .cloned()
            .unwrap_or_else(|| k.id().into())
    };
    let extras: Vec<String> = found
        .iter()
        .filter(|k| !k.is_shell())
        .map(|k| name(*k))
        .collect();
    let shell = found
        .iter()
        .find(|k| k.is_shell())
        .map(|k| name(*k))
        .unwrap_or_default();
    match extras.is_empty() {
        true => kit.card.plain.replace("{shell}", &shell),
        false => kit
            .card
            .found
            .replace("{found}", &extras.join(&kit.card.join)),
    }
}

// Where things go, all under Scute's own data folder (`$XDG_DATA_HOME/scute`).
const STARSHIP_TOML: &str = "starship.toml";
const SHELDON_DIR: &str = "sheldon";
const SHELDON_DATA: &str = "sheldon-data";
const PLUGINS_TOML: &str = "plugins.toml";
/// What `sheldon source` printed once the plugins were fetched: the zsh a shell loads them with, no Sheldon at its start.
const PLUGINS_ZSH: &str = "plugins.zsh";
const SHELDON: &str = "sheldon";
const STARSHIP: &str = "starship";
/// How long the first fetch of the plugins may take (a slow link, a stalled one); then it is told as failed.
const FETCH_WAIT: std::time::Duration = std::time::Duration::from_secs(300);
pub use scute_config::store::{data_dir, state_dir};
pub mod dotfile;
pub mod rex;
pub mod skill;
pub mod update;
const OFF: &str = "off";
const DOWNLOADS: &str = "downloads";
const VERSION: &str = ".version";
const NU_AUTOLOAD: &str = "nushell/vendor/autoload";

/// Where the kit stands in `data`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// No install has finished: a kit folder left by one that failed, or by a single tool, is still this.
    Missing,
    Off,
    On,
}

pub fn state(data: &Path) -> State {
    let kit = data.join(KIT);
    match (kit.join(ON).exists(), kit.join(OFF).exists()) {
        (true, _) => State::On,
        (false, true) => State::Off,
        (false, false) => State::Missing,
    }
}

/// `os-arch`, the key of a tool's assets.
pub fn platform() -> String {
    format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH)
}

/// Starship presets that rebuild an Oh My Zsh theme, by the theme's name. Add a row (and a file) to match another.
const PRESETS: &[(&str, &str)] = &[(
    "agnoster",
    #[cfg(windows)]
    include_str!("../../../data/shell/starship/agnoster-windows.toml"),
    #[cfg(not(windows))]
    include_str!("../../../data/shell/starship/agnoster.toml"),
)];

/// Starship's names for ANSI colours 1 to 6.
const ANSI: [&str; 6] = ["red", "green", "yellow", "blue", "purple", "cyan"];

/// A preset with its blocks (folder, clean branch, changed branch: blue, green and yellow as written) in these colours.
fn coloured(preset: &str, [folder, clean, changed]: [usize; 3]) -> String {
    let name = ANSI[folder - 1];
    [
        ("fg:blue", format!("fg:{name}")),
        ("bg:blue", format!("bg:{name}")),
        ("[30;44m", format!("[30;4{folder}m")),
        ("[34;", format!("[3{folder};")),
        // The changed one first: a clean branch may take what it is written in.
        ("bg=43", format!("bg=4{changed}")),
        ("bg=42", format!("bg=4{clean}")),
        // Windows' preset names them once, in its palette.
        ("folder = \"blue\"", format!("folder = \"{name}\"")),
        (
            "clean = \"green\"",
            format!("clean = \"{}\"", ANSI[clean - 1]),
        ),
        (
            "changed = \"yellow\"",
            format!("changed = \"{}\"", ANSI[changed - 1]),
        ),
    ]
    .into_iter()
    .fold(preset.to_owned(), |text, (from, to)| {
        text.replace(from, &to)
    })
}

/// The Oh My Zsh theme a `.zshrc` sets (`ZSH_THEME="agnoster"`).
pub fn omz_theme(zshrc: &str) -> Option<&str> {
    zshrc
        .lines()
        .filter_map(|l| l.trim().strip_prefix("ZSH_THEME="))
        .map(|v| v.trim_matches(|c| c == '"' || c == '\''))
        .next_back()
}

/// The `preset` that leaves the person's prompt alone.
const OWN: &str = "own";

/// The preset `kit.preset` names; `auto` picks the twin of the Oh My Zsh theme in `zshrc` when there is one.
pub fn preset(kit: &ShellKit, zshrc: &str) -> Option<&'static str> {
    let name = match kit.preset.as_str() {
        "auto" => omz_theme(zshrc).unwrap_or(""),
        other => other,
    };
    PRESETS.iter().find(|p| p.0 == name).map(|p| p.1)
}

/// A string as a TOML basic string, quotes and escapes included (JSON's escaping is TOML's here).
fn toml_str(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_else(|_| "\"\"".to_owned())
}

/// Starship's config: the prompt parts in order, and the current theme's roles as its palette.
pub fn starship_toml(kit: &ShellKit, roles: &Roles) -> String {
    let parts: String = kit.prompt.iter().map(|p| format!("${p}")).collect();
    let colours = serde_json::to_value(roles).unwrap_or_default();
    let palette: String = colours
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(k, v)| Some(format!("{k} = {}\n", toml_str(v.as_str()?))))
        .collect();
    let role = |part: &str| kit.palette.get(part).cloned().unwrap_or_default();
    let styles: String = kit
        .palette
        .iter()
        .filter(|(part, _)| kit.prompt.contains(part))
        .map(|(part, colour)| format!("\n[{part}]\nstyle = {}\n", toml_str(colour)))
        .collect();
    format!(
        "# Written by Scute from the current theme; rewritten when the theme changes.\n\
         format = {parts}\npalette = \"scute\"\n\n[palettes.scute]\n{palette}{styles}\n[character]\n\
         success_symbol = {ok}\nerror_symbol = {bad}\n",
        parts = toml_str(&parts),
        ok = toml_str(&format!("[{}]({})", kit.symbol, role("success"))),
        bad = toml_str(&format!("[{}]({})", kit.symbol, role("error"))),
    )
}

/// Sheldon's plugin list: the plugins that are on, at their pinned tags.
pub fn sheldon_toml(kit: &ShellKit) -> String {
    let plugins: String = kit
        .plugins
        .iter()
        .filter(|p| p.on)
        .map(|p| {
            format!(
                "\n# {} ({})\n[plugins.{}]\ngithub = {}\ntag = {}\n",
                p.about.replace('\n', " "),
                p.licence.replace('\n', " "),
                p.name,
                toml_str(&p.github),
                toml_str(&p.tag)
            )
        })
        .collect();
    format!("# Written by Scute.\nshell = \"zsh\"\n{plugins}")
}

fn io(e: impl std::fmt::Display) -> std::io::Error {
    std::io::Error::other(e.to_string())
}

/// Runs a command to completion, killing it past `wait` (a hung helper must not wedge the card for the session).
/// What it printed on stdout and on stderr is collected (up to 16 MiB each kept, the rest drained and dropped).
fn run_timed(
    cmd: &mut Command,
    wait: std::time::Duration,
) -> std::io::Result<(std::process::ExitStatus, Vec<u8>, Vec<u8>)> {
    fn drain(mut from: impl std::io::Read + Send + 'static) -> std::thread::JoinHandle<Vec<u8>> {
        std::thread::spawn(move || {
            let mut kept = Vec::new();
            let mut buf = [0u8; 8192];
            loop {
                match from.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) if kept.len() <= (16 << 20) => kept.extend_from_slice(&buf[..n]),
                    Ok(_) => {}
                }
            }
            kept
        })
    }
    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    let mut child = cmd.spawn()?;
    let out = child.stdout.take().map(drain);
    let err = child.stderr.take().map(drain);
    let end = std::time::Instant::now() + wait;
    let status = loop {
        match child.try_wait()? {
            Some(s) => break s,
            None if std::time::Instant::now() < end => {
                std::thread::sleep(std::time::Duration::from_millis(50))
            }
            None => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    "took too long, gave up",
                ));
            }
        }
    };
    let got = |h: Option<std::thread::JoinHandle<Vec<u8>>>| {
        h.map(|h| h.join().unwrap_or_default()).unwrap_or_default()
    };
    Ok((status, got(out), got(err)))
}

/// What a click on "Switch" will do, before it does it: (what, where).
pub fn install_plan(kit: &ShellKit, data: &Path) -> Vec<(String, PathBuf)> {
    let dir = data.join(KIT);
    let plat = platform();
    kit.tools
        .iter()
        .filter(|t| !matches!(have(t, data), Have::Theirs { .. }))
        .filter_map(|t| {
            Some((
                format!("{} {} ({})", t.name, t.version, t.licence),
                t.assets.get(&plat)?,
            ))
        })
        .map(|(what, a)| (format!("{what} from {}", a.url), dir.join(BIN)))
        .chain([
            ("Prompt settings".to_string(), dir.join(STARSHIP_TOML)),
            (
                "Plugin list".to_string(),
                dir.join(SHELDON_DIR).join(PLUGINS_TOML),
            ),
        ])
        .collect()
}

/// Downloads each tool for this platform, checks its sha256, unpacks its program into the kit's `bin`, writes the
/// configs and turns the kit on. Run only on the person's click. A tool with no build for this platform is skipped.
pub fn install(kit: &ShellKit, roles: &Roles, data: &Path) -> std::io::Result<()> {
    let dir = data.join(KIT);
    let bin = dir.join(BIN);
    // The kit folder exists from the first step, or an all-theirs install writes configs nowhere.
    std::fs::create_dir_all(&dir)?;
    for tool in &kit.tools {
        // Bulk install skips a tool with no build here (a direct install still says so), one already at the pinned
        // version (clicking again after a failed plugin fetch must not download the programs again) and one of theirs.
        let wanted = match have(tool, data) {
            Have::Missing => true,
            Have::Ours { version } => version != tool.version,
            Have::Theirs { .. } => false,
        };
        if wanted && tool.assets.contains_key(&platform()) {
            install_tool(tool, data)?;
        }
    }
    // Nushell can't run `starship init` at its start, so it reads the script from the kit's vendor autoload folder
    // (the kit is on nu's XDG_DATA_DIRS when it's on).
    let starship = bin.join(format!("starship{}", std::env::consts::EXE_SUFFIX));
    if starship.exists() {
        let mut init = scute_config::helper(&starship);
        init.args(["init", "nu"]);
        let (_, script, _) = run_timed(&mut init, std::time::Duration::from_secs(30))?;
        write_atomic(&dir.join(NU_AUTOLOAD).join("starship.nu"), &script)?;
    }
    repaint(kit, roles, data)?;
    switch(data, true)?;
    if their_config(SHELDON) {
        for d in [SHELDON_DIR, SHELDON_DATA] {
            gone(std::fs::remove_dir_all(dir.join(d)))?;
        }
        return Ok(());
    }
    write_atomic(
        &dir.join(SHELDON_DIR).join(PLUGINS_TOML),
        sheldon_toml(kit).as_bytes(),
    )?;
    fetch_plugins(kit, data)
}

/// A removal that found nothing to remove has done its job.
fn gone(removed: std::io::Result<()>) -> std::io::Result<()> {
    removed.or_else(|e| match e.kind() {
        std::io::ErrorKind::NotFound => Ok(()),
        _ => Err(e),
    })
}

/// Fetches the plugins and writes the zsh that loads them. Sheldon clones them at their pinned tags into its own data
/// folder (`lock`) and prints what a shell sources (`source`), once, here, on the person's click. A shell never runs
/// Sheldon: starting offline, without git or in a hurry costs nothing and prints nothing. Fails with Sheldon's own
/// last line (offline, a tag gone); Starship is on by then, and clicking again tries again. The old file stays.
fn fetch_plugins(kit: &ShellKit, data: &Path) -> std::io::Result<()> {
    let dir = data.join(KIT);
    let out = dir.join(SHELDON_DIR).join(PLUGINS_ZSH);
    let Some(tool) = kit.tools.iter().find(|t| t.name == SHELDON) else {
        return Ok(());
    };
    let program = match have(tool, data) {
        Have::Ours { .. } => dir.join(BIN).join(exe(tool)),
        Have::Theirs { path } => path,
        Have::Missing => return Ok(()),
    };
    if !kit.plugins.iter().any(|p| p.on) {
        return gone(std::fs::remove_file(&out));
    }
    let mut script = Vec::new();
    for step in ["lock", "source"] {
        let mut cmd = scute_config::helper(&program);
        cmd.args(["--quiet", step]);
        for (k, v) in KIT_ENV {
            cmd.env(k, dir.join(v));
        }
        let (done, printed, said) = run_timed(&mut cmd, FETCH_WAIT)?;
        if !done.success() {
            let said = String::from_utf8_lossy(&said);
            let why = said.lines().rev().map(str::trim).find(|l| !l.is_empty());
            return Err(io(format!(
                "the plugins could not be fetched: {}",
                why.unwrap_or("sheldon failed")
                    .chars()
                    .take(300)
                    .collect::<String>()
            )));
        }
        script = printed;
    }
    write_atomic(&out, &script)
}

/// Where a tool stands on this machine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Have {
    Missing,
    /// In the kit, at this version (an older one than pinned means an update is there).
    Ours {
        version: String,
    },
    /// On PATH from somewhere else: never overwritten, never removed by us.
    Theirs {
        path: PathBuf,
    },
}

fn exe(tool: &Tool) -> String {
    format!("{}{}", tool.name, std::env::consts::EXE_SUFFIX)
}

pub fn have(tool: &Tool, data: &Path) -> Have {
    if !tool_name_ok(&tool.name) {
        return Have::Missing;
    }
    let bin = data.join(KIT).join(BIN);
    let ours = bin.join(exe(tool));
    match (ours.exists(), program(&tool.name)) {
        (true, _) => Have::Ours {
            version: std::fs::read_to_string(bin.join(format!("{}{VERSION}", tool.name)))
                .unwrap_or_default()
                .trim()
                .to_owned(),
        },
        (false, Some(path)) => Have::Theirs { path },
        (false, None) => Have::Missing,
    }
}

/// Whether the person can have a tool on this machine: it has a build for it, or it is here already.
pub fn within_reach(tool: &Tool, data: &Path) -> bool {
    tool.assets.contains_key(&platform()) || have(tool, data) != Have::Missing
}

/// Downloads one tool's pinned build for this platform, checks its sha256 and puts its program in the kit's `bin`.
/// Run only on the person's click.
pub fn install_tool(tool: &Tool, data: &Path) -> std::io::Result<()> {
    let plat = platform();
    let Some(asset) = tool.assets.get(&plat) else {
        return Err(io(format!("{} has no build for {plat}", tool.name)));
    };
    if !tool_name_ok(&tool.name) {
        return Err(io(format!("{} is not a plain tool name", tool.name)));
    }
    let bin = data.join(KIT).join(BIN);
    let unpack = data.join(KIT).join(DOWNLOADS).join(&tool.name);
    // Fresh staging: a failed earlier attempt's tree must never supply this one's program.
    if unpack.exists() {
        std::fs::remove_dir_all(&unpack)?;
    }
    std::fs::create_dir_all(&unpack)?;
    std::fs::create_dir_all(&bin)?;
    let base = asset.url.rsplit('/').next().unwrap_or_default();
    if !tool_name_ok(base) {
        return Err(io(format!("{} ends in no file name", asset.url)));
    }
    let archive = unpack.join(base);
    download(&asset.url, &archive)?;
    check_hash(&archive, &asset.sha256, &asset.url)?;
    if !scute_config::helper("tar")
        .arg("-xf")
        .arg(&archive)
        .arg("-C")
        .arg(&unpack)
        .status()?
        .success()
    {
        return Err(io(format!("could not unpack {}", archive.display())));
    }
    // The program sits at the top of the archive or in its one folder.
    let found = std::iter::once(unpack.clone())
        .chain(
            std::fs::read_dir(&unpack)?
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.is_dir()),
        )
        .map(|d| d.join(exe(tool)))
        .find(|p| p.is_file())
        .ok_or_else(|| io(format!("no {} in {}", exe(tool), asset.url)))?;
    // The version goes first: a program with no version beside it would look installed with a blank one.
    let version = bin.join(format!("{}{VERSION}", tool.name));
    std::fs::write(&version, &tool.version)?;
    std::fs::rename(found, bin.join(exe(tool))).inspect_err(|_| {
        let _ = std::fs::remove_file(&version);
    })?;
    std::fs::remove_dir_all(&unpack)
}

/// Fails unless the file at `path` hashes to `want` (sha256, lowercase hex). Hashed as it streams, never whole in
/// memory; a file that doesn't match is deleted, and only that file: an update is downloaded beside the person's
/// AppImage.
/// Downloads `url` to `to` over HTTPS only (redirects too), giving up past ten minutes or 512 MiB.
fn download(url: &str, to: &Path) -> std::io::Result<()> {
    let fetched = scute_config::helper("curl")
        .args(["-fsSL", "--proto", "=https", "--proto-redir", "=https"])
        .args(["--max-time", "600", "--max-filesize", "536870912"])
        .arg("-o")
        .arg(to)
        .arg(url)
        .status()?;
    match fetched.success() {
        true => Ok(()),
        false => Err(io(format!("could not download {url}"))),
    }
}

fn check_hash(path: &Path, want: &str, url: &str) -> std::io::Result<()> {
    use sha2::Digest;
    use std::io::Read as _;
    let mut hasher = sha2::Sha256::new();
    let mut file = std::fs::File::open(path)?;
    let mut buf = [0u8; 65536];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let sum: String = hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if sum == want {
        return Ok(());
    }
    std::fs::remove_file(path)?;
    Err(io(format!(
        "{url} is not the file we pinned (sha256 {sum})"
    )))
}

/// Takes away a tool the kit installed; one from elsewhere stays.
pub fn remove_tool(tool: &Tool, data: &Path) -> std::io::Result<()> {
    if !tool_name_ok(&tool.name) {
        return Err(io(format!("{} is not a plain tool name", tool.name)));
    }
    let bin = data.join(KIT).join(BIN);
    for f in [exe(tool), format!("{}{VERSION}", tool.name)] {
        if bin.join(&f).exists() {
            std::fs::remove_file(bin.join(f))?;
        }
    }
    // Nushell's script was written by this Starship and calls it.
    if tool.name == STARSHIP {
        gone(std::fs::remove_file(
            data.join(KIT).join(NU_AUTOLOAD).join("starship.nu"),
        ))?;
    }
    Ok(())
}

/// Writes the chosen prompt where the shells read it, and, with a kit, Starship's config again from `roles`: at start,
/// on install and whenever the design changes. `plain` leaves Starship its own look; `own` starts no Starship at all.
pub fn repaint(kit: &ShellKit, roles: &Roles, data: &Path) -> std::io::Result<()> {
    write_atomic(&data.join(PROMPT_FILE), kit.preset.as_bytes())?;
    let blocks = roles.blocks();
    let line = blocks.map(|b| b.to_string()).join(" ") + "\n";
    write_atomic(&data.join(COLOURS_FILE), line.as_bytes())?;
    let agnoster = coloured(PRESETS[0].1, blocks);
    write_atomic(&data.join(AGNOSTER_FILE), agnoster.as_bytes())?;
    let dir = data.join(KIT);
    let home = std::env::var_os("ZDOTDIR")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from);
    let zshrc = home
        .and_then(|h| std::fs::read_to_string(h.join(".zshrc")).ok())
        .unwrap_or_default();
    let text =
        preset(kit, &zshrc).map_or_else(|| starship_toml(kit, roles), |t| coloured(t, blocks));
    // Nushell reads its Starship script by name, so it is put aside under another.
    let nu = dir.join(NU_AUTOLOAD);
    let (from, to) = match kit.preset == OWN {
        true => ("starship.nu", "starship.nu.aside"),
        false => ("starship.nu.aside", "starship.nu"),
    };
    gone(std::fs::rename(nu.join(from), nu.join(to)))?;
    match (
        dir.exists(),
        their_config(STARSHIP) || kit.preset == "plain" || kit.preset == OWN,
    ) {
        (false, _) => Ok(()),
        (true, false) => write_atomic(&dir.join(STARSHIP_TOML), text.as_bytes()),
        (true, true) => gone(std::fs::remove_file(dir.join(STARSHIP_TOML))),
    }
}

/// The plugin switches changed: the list is written again and fetched, where the kit wrote one. A fetch that fails
/// leaves the old list, so the next change tries again. It runs Sheldon: never call it on a window's thread.
pub fn replugin(kit: &ShellKit, data: &Path) -> std::io::Result<()> {
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = ONE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let list = data.join(KIT).join(SHELDON_DIR).join(PLUGINS_TOML);
    let new = sheldon_toml(kit);
    let Ok(old) = std::fs::read_to_string(&list) else {
        return Ok(());
    };
    if old == new || their_config(SHELDON) {
        return Ok(());
    }
    write_atomic(&list, new.as_bytes())?;
    fetch_plugins(kit, data).inspect_err(|_| {
        let _ = write_atomic(&list, old.as_bytes());
    })
}

/// Turns the kit on or off for shells started from now on, keeping what is installed.
pub fn switch(data: &Path, on: bool) -> std::io::Result<()> {
    let dir = data.join(KIT);
    match on {
        true => {
            std::fs::write(dir.join(ON), "")?;
            gone(std::fs::remove_file(dir.join(OFF)))
        }
        false => gone(std::fs::rename(dir.join(ON), dir.join(OFF))),
    }
}

/// Removes everything the kit installed.
pub fn uninstall(data: &Path) -> std::io::Result<()> {
    gone(std::fs::remove_dir_all(data.join(KIT)))
}

/// A host's answer to the offer, remembered in `answers.json` in Scute's state folder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Switched,
    Later,
}
const ANSWERS: [(Answer, &str); 2] = [(Answer::Switched, "switched"), (Answer::Later, "later")];
const ANSWERS_FILE: &str = "kit-answers.json";

fn answers(state: &Path) -> Map<String, Value> {
    std::fs::read_to_string(state.join(ANSWERS_FILE))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

pub fn answer(state: &Path, host: &str) -> Option<Answer> {
    let word = answers(state).get(host)?.as_str()?.to_owned();
    ANSWERS.iter().find(|a| a.1 == word).map(|a| a.0)
}

pub fn remember(state: &Path, host: &str, answer: Answer) -> std::io::Result<()> {
    let mut all = answers(state);
    let word = ANSWERS.iter().find(|a| a.0 == answer).map_or("", |a| a.1);
    all.insert(host.into(), word.into());
    write_atomic(
        &state.join(ANSWERS_FILE),
        serde_json::to_string_pretty(&all).map_err(io)?.as_bytes(),
    )
}

// Agents. Claude Code reads hooks from `~/.claude/settings.json`; the skill is in `skill`.
const HOOK_SCRIPT: &str = include_str!("../../../data/agents/claude-status.sh");
/// The status hook, in the data folder: there while agents are set up.
pub const HOOK_FILE: &str = "agents/claude-status.sh";
const CLAUDE_SETTINGS: &str = ".claude/settings.json";
/// Claude Code's hook events we report, each with the state the script turns it into (the script holds the map).
const EVENTS: &[&str] = &[
    "SessionStart",
    "UserPromptSubmit",
    "PreToolUse",
    "Notification",
    "Stop",
    "SessionEnd",
];

/// The files "Set up agents" changes, shown before it runs: (what, where).
pub fn agents_plan(home: &Path, data: &Path) -> Vec<(String, PathBuf)> {
    let rex = program("rex").map(|r| {
        (
            format!("Rex's own skill and hook ({} skill setup)", r.display()),
            home.join(".claude"),
        )
    });
    [
        (
            "Hook that tells Scute what Claude is doing".to_string(),
            data.join(HOOK_FILE),
        ),
        (
            format!("Hooks added for {}", EVENTS.join(", ")),
            home.join(CLAUDE_SETTINGS),
        ),
    ]
    .into_iter()
    .chain(links(home).map(|l| ("Skill that tells agents what Scute can do".to_string(), l)))
    .chain(rex)
    .collect()
}

/// `settings` with our hook added to every event, leaving what is there alone; adding twice changes nothing.
pub fn with_hooks(mut settings: Value, command: &str) -> Value {
    let ours = json!({"hooks": [{"type": "command", "command": command}]});
    if !settings.is_object() {
        settings = json!({});
    }
    let hooks = settings.as_object_mut().and_then(|s| {
        let h = s.entry("hooks").or_insert_with(|| json!({}));
        h.is_object().then_some(h)
    });
    if let Some(Value::Object(h)) = hooks {
        for event in EVENTS {
            let list = h.entry(*event).or_insert_with(|| json!([]));
            if let Value::Array(items) = list
                && !items.iter().any(|i| mentions(i, command))
            {
                items.push(ours.clone());
            }
        }
    }
    settings
}

/// `settings` without our hook; events (and `hooks`) left empty by that go too.
pub fn without_hooks(mut settings: Value, command: &str) -> Value {
    let Some(s) = settings.as_object_mut() else {
        return settings;
    };
    if let Some(Value::Object(h)) = s.get_mut("hooks") {
        for event in EVENTS {
            if let Some(Value::Array(items)) = h.get_mut(*event) {
                items.retain(|i| !mentions(i, command));
                if items.is_empty() {
                    h.remove(*event);
                }
            }
        }
        if h.is_empty() {
            s.remove("hooks");
        }
    }
    settings
}

fn mentions(entry: &Value, command: &str) -> bool {
    entry
        .to_string()
        .contains(&serde_json::to_string(command).unwrap_or_default())
}

/// Whether the settings are a shape our hook cannot be added to (they or `hooks` not an object, or an event
/// that is not a list): setup refuses rather than reports success with no hook installed.
fn hooks_alien(home: &Path) -> bool {
    let Ok(text) = std::fs::read_to_string(home.join(CLAUDE_SETTINGS)) else {
        return false;
    };
    let Ok(settings) = serde_json::from_str::<Value>(&text) else {
        return false;
    };
    if !settings.is_object() {
        return true;
    }
    let Some(hooks) = settings.get("hooks") else {
        return false;
    };
    !hooks.is_object()
        || EVENTS
            .iter()
            .any(|e| hooks.get(*e).is_some_and(|v| !v.is_array()))
}

/// The hook's command as Claude Code will run it: the path shell-quoted, spaces and all.
fn hook_command(data: &Path) -> String {
    scute_config::scee::quote(&[data.join(HOOK_FILE).display().to_string()])
}

/// Sets agents up: Rex's skill (if Rex is here), our status hook and our skill. Run only on the person's
/// click, after `agents_plan` was shown. Safe to run again.
pub fn setup_agents(home: &Path, data: &Path) -> std::io::Result<()> {
    if hooks_alien(home) {
        return Err(io(format!(
            "{} has a hooks shape we cannot add to; left alone",
            home.join(CLAUDE_SETTINGS).display()
        )));
    }
    let hook = data.join(HOOK_FILE);
    let (hook_was, settings_path) = (hook.exists(), home.join(CLAUDE_SETTINGS));
    let settings_was = match std::fs::read(&settings_path) {
        Ok(bytes) => Some(bytes),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    // Back to how it was: only what this run made goes, and their settings come back byte for byte.
    let undo = || {
        if !hook_was {
            let _ = std::fs::remove_file(&hook);
        }
        let _ = match &settings_was {
            Some(bytes) => write_atomic(&settings_path, bytes),
            None => std::fs::remove_file(&settings_path),
        };
    };
    write_hook(&hook).inspect_err(|_| undo())?;
    let command = hook_command(data);
    edit_settings(home, |s| with_hooks(s, &command)).inspect_err(|_| undo())?;
    add_skill(home, data).inspect_err(|_| undo())?;
    // Rex's part last: nothing of ours can fail after it and leave it set up behind a failed run.
    if let Some(rex) = program("rex") {
        let mut cmd = scute_config::helper(rex);
        cmd.args(["skill", "setup"]);
        let (done, _, _) = run_timed(&mut cmd, std::time::Duration::from_secs(120))?;
        if !done.success() {
            log::warn!("rex skill setup did not finish");
        }
    }
    Ok(())
}

/// Undoes `setup_agents`, Rex's part included.
pub fn remove_agents(home: &Path, data: &Path) -> std::io::Result<()> {
    if let Some(rex) = program("rex") {
        let mut cmd = scute_config::helper(rex);
        cmd.args(["skill", "remove"]);
        let (done, _, _) = run_timed(&mut cmd, std::time::Duration::from_secs(120))?;
        if !done.success() {
            log::warn!("rex skill remove did not finish");
        }
    }
    let hook = data.join(HOOK_FILE);
    let command = hook_command(data);
    // Out of their settings first: a hook they still name must not lose its script.
    edit_settings(home, |s| without_hooks(s, &command))?;
    if hook.exists() {
        std::fs::remove_file(hook)?;
    }
    remove_skill(home, data)
}

/// Brings what is set up for agents to this version: the hook's script and the skill, each only where it is.
pub fn renew_agents(home: &Path, data: &Path) -> std::io::Result<()> {
    let hook = data.join(HOOK_FILE);
    if hook.exists() {
        write_hook(&hook)?;
    }
    // Before 1.2 the skill was a file of its own, there whenever the hook was.
    let real = data.join(SKILL_DIR);
    match real.exists() || links(home).any(|l| ours(&l, &real)) {
        true => add_skill(home, data),
        false => Ok(()),
    }
}

fn write_hook(hook: &Path) -> std::io::Result<()> {
    write_atomic(hook, HOOK_SCRIPT.as_bytes())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(hook, std::fs::Permissions::from_mode(0o755))?;
    }
    Ok(())
}

/// Reads Claude's settings (empty when missing), changes them, and writes them back only if they changed. A file that
/// isn't JSON is left alone.
fn edit_settings(home: &Path, change: impl Fn(Value) -> Value) -> std::io::Result<()> {
    let path = home.join(CLAUDE_SETTINGS);
    // Only a missing file is empty: anything else we could not read stays as it is, not overwritten with `{}`.
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(io(format!("{}: {e}", path.display()))),
    };
    let before: Value = match text.trim().is_empty() {
        true => json!({}),
        false => serde_json::from_str(&text)
            .map_err(|e| io(format!("{} is not JSON: {e}", path.display())))?,
    };
    let after = change(before.clone());
    if after == before {
        return Ok(());
    }
    write_atomic(
        &path,
        (serde_json::to_string_pretty(&after).map_err(io)? + "\n").as_bytes(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_download_must_hash_to_its_pin() {
        let dir = std::env::temp_dir().join(format!("scute-kit-hash-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("dir");
        let file = dir.join("a.tar");
        std::fs::write(&file, "abc").expect("file");
        let abc = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        // (name, pinned hash, kept?)
        let rows = [
            ("right", abc, true),
            ("wrong", &"0".repeat(64), false),
            (
                "upper case is not the pin's form",
                &abc.to_uppercase(),
                false,
            ),
            ("empty", "", false),
        ];
        for (name, want, kept) in rows {
            std::fs::create_dir_all(&dir).expect("dir");
            std::fs::write(&file, "abc").expect("file");
            // An update is downloaded beside the person's AppImage, among their own files.
            let neighbour = dir.join("theirs.txt");
            std::fs::write(&neighbour, "theirs").expect("neighbour");
            assert_eq!(check_hash(&file, want, "u").is_ok(), kept, "{name}");
            assert_eq!(file.exists(), kept, "{name}: a wrong file is deleted");
            assert!(neighbour.exists(), "{name}: nothing else is touched");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
