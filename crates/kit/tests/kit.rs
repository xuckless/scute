#![cfg(unix)]
use scute_config::{Design, Tool};
use scute_kit::dotfile::{self, Line};
use scute_kit::skill::remove_skill;
use scute_kit::*;
use serde_json::json;
use std::path::{Path, PathBuf};

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("scute-kit-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch dir");
    dir
}

/// (env, files under home, what is found).
const HOSTS: &[(&[(&str, &str)], &[&str], &[Kit])] = &[
    (&[("SHELL", "/bin/bash")], &[], &[Kit::Bash]),
    // Their own program where their shell's startup files put it, not on the app's PATH (started from the launcher).
    (
        &[("SHELL", "/bin/bash")],
        &[".local/bin/sheldon"],
        &[Kit::Bash, Kit::Sheldon],
    ),
    (
        &[("SHELL", "/usr/bin/zsh")],
        &[".oh-my-zsh/oh-my-zsh.sh", ".p10k.zsh"],
        &[Kit::Zsh, Kit::OhMyZsh, Kit::Powerlevel10k],
    ),
    (
        &[("SHELL", "/usr/bin/zsh"), ("ZINIT_HOME", "/x")],
        &[".zprezto/init.zsh"],
        &[Kit::Zsh, Kit::Prezto, Kit::Zinit],
    ),
    (
        &[("SHELL", "/opt/fish")],
        &["bin/starship", ".config/sheldon/plugins.toml"],
        &[Kit::Fish, Kit::Starship, Kit::Sheldon],
    ),
    (
        &[("SHELL", "/bin/bash"), ("XDG_CONFIG_HOME", "@/cfg")],
        &["cfg/sheldon/plugins.toml"],
        &[Kit::Bash, Kit::Sheldon],
    ),
    (
        &[("SHELL", "/usr/bin/nu"), ("STARSHIP_SHELL", "nu")],
        &[],
        &[Kit::Nu, Kit::Starship],
    ),
];

#[test]
fn detects_from_env_and_files_here_and_over_a_probe() {
    for (i, (vars, files, want)) in HOSTS.iter().enumerate() {
        let home = scratch(&format!("host{i}"));
        for f in *files {
            let p = home.join(f);
            std::fs::create_dir_all(p.parent().expect("parent")).expect("dir");
            std::fs::write(&p, "").expect("file");
            // A program has to be one for `command -v`.
            std::fs::set_permissions(&p, std::os::unix::fs::PermissionsExt::from_mode(0o755))
                .expect("chmod");
        }
        let path = home.join("bin").display().to_string();
        let env = |k: &str| match k {
            "HOME" => Some(home.display().to_string()),
            "PATH" => Some(path.clone()),
            // `@` stands for the scratch home.
            _ => (vars.iter().find(|v| v.0 == k))
                .map(|v| v.1.replace('@', &home.display().to_string())),
        };
        assert_eq!(detect(&env, &|p: &Path| p.exists()), *want, "host {i} here");

        let mut sh = std::process::Command::new("/bin/sh");
        sh.arg("-c")
            .arg(probe_script())
            .env_clear()
            .env("HOME", &home)
            .env("PATH", &path);
        for (k, v) in *vars {
            sh.env(k, v.replace('@', &home.display().to_string()));
        }
        let out = sh.output().expect("sh runs");
        assert_eq!(
            parse_probe(&String::from_utf8_lossy(&out.stdout)),
            *want,
            "host {i} over a probe"
        );
    }
}

#[test]
fn offer_line_names_what_was_found() {
    let kit = Design::defaults().expect("design").shell;
    assert_eq!(found_line(&kit, &[Kit::Bash]), "A plain bash");
    assert_eq!(
        found_line(&kit, &[Kit::Zsh, Kit::OhMyZsh, Kit::Powerlevel10k]),
        "Found Oh My Zsh, Powerlevel10k"
    );
}

#[test]
fn configs_come_from_the_data_and_the_theme() {
    let design = Design::defaults().expect("design");
    let roles = design.themes[0].roles(&design.ui.derive);
    let toml = starship_toml(&design.shell, &roles);
    assert!(toml.contains(
        "format = \"$directory$git_branch$git_status$cmd_duration$line_break$character\""
    ));
    assert!(
        toml.contains(&format!("accent = \"{}\"", roles.accent.hex())),
        "{toml}"
    );
    assert!(toml.contains("[directory]\nstyle = \"accent\""));
    let plugins = sheldon_toml(&design.shell);
    assert!(plugins.contains("[plugins.zsh-autosuggestions]\ngithub = \"zsh-users/zsh-autosuggestions\"\ntag = \"v0.7.1\""));
    assert!(
        !plugins.contains("fzf-tab"),
        "plugins that are off stay out"
    );
    for tool in &design.shell.tools {
        for a in tool.assets.values() {
            assert!(
                a.url.starts_with("https://github.com/") && a.sha256.len() == 64,
                "{a:?}"
            );
        }
    }
}

#[test]
fn kit_switches_and_goes_away_whole() {
    let design = Design::defaults().expect("design");
    let data = scratch("data");
    assert_eq!(state(&data), State::Missing);
    std::fs::create_dir_all(data.join("kit")).expect("kit");
    repaint(
        &design.shell,
        &design.themes[0].roles(&design.ui.derive),
        &data,
    )
    .expect("repaint");
    // A folder with no finished install: the next Set up installs, never only switches it on.
    assert_eq!(state(&data), State::Missing);
    switch(&data, true).expect("on");
    assert_eq!(state(&data), State::On);
    switch(&data, false).expect("off");
    assert_eq!(state(&data), State::Off);
    uninstall(&data).expect("uninstall");
    assert_eq!(state(&data), State::Missing);
    assert!(
        install_plan(&design.shell, &data)
            .iter()
            .any(|(_, p)| p.ends_with("starship.toml"))
    );
}

#[test]
fn answers_are_kept_per_host() {
    let dir = scratch("state");
    assert_eq!(answer(&dir, "local"), None);
    remember(&dir, "local", Answer::Later).expect("write");
    remember(&dir, "box", Answer::Switched).expect("write");
    assert_eq!(answer(&dir, "local"), Some(Answer::Later));
    assert_eq!(answer(&dir, "box"), Some(Answer::Switched));
}

#[test]
fn hooks_merge_into_theirs_and_come_out_clean() {
    let theirs = json!({"model": "x", "hooks": {"Stop": [{"hooks": [{"type": "command", "command": "their.sh"}]}]}});
    let with = with_hooks(theirs.clone(), "/d/claude-status.sh");
    assert_eq!(
        with_hooks(with.clone(), "/d/claude-status.sh"),
        with,
        "twice is once"
    );
    assert_eq!(with["hooks"]["Stop"].as_array().map(Vec::len), Some(2));
    assert_eq!(
        with["hooks"]["UserPromptSubmit"].as_array().map(Vec::len),
        Some(1)
    );
    assert_eq!(without_hooks(with, "/d/claude-status.sh"), theirs);
}

#[test]
fn agents_set_up_and_come_out_in_a_scratch_home() {
    // Never the person's own ~/.claude, and never Rex's real setup: no rex on this PATH.
    // SAFETY: the only test in this file that reads PATH, and it sets it before anything else here does.
    unsafe { std::env::set_var("PATH", "/usr/bin:/bin") };
    let (home, data) = (scratch("home"), scratch("agents"));
    let settings = home.join(".claude/settings.json");
    std::fs::create_dir_all(settings.parent().expect("parent")).expect("dir");
    std::fs::write(&settings, r#"{"theme": "dark"}"#).expect("theirs");
    assert!(
        agents_plan(&home, &data)
            .iter()
            .any(|(_, p)| *p == settings)
    );
    setup_agents(&home, &data).expect("setup");
    // One real copy, and a link to it for each kind of agent here: Codex isn't.
    let link = home.join(".claude/skills/scute");
    assert!(link.join("SKILL.md").exists() && data.join("agents/scute/SKILL.md").exists());
    assert_eq!(link.is_symlink(), cfg!(unix));
    assert!(!home.join(".agents").exists());
    let text = std::fs::read_to_string(&settings).expect("settings");
    assert!(
        text.contains("claude-status.sh") && text.contains("\"theme\": \"dark\""),
        "{text}"
    );
    remove_agents(&home, &data).expect("remove");
    let back: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&settings).expect("settings")).expect("json");
    assert_eq!(back, json!({"theme": "dark"}));
    assert!(
        !home.join(".claude/skills/scute").exists()
            && !data.join("agents/claude-status.sh").exists()
    );
    // Settings that can't be cleaned keep the hook they point at: nothing of ours is deleted under them.
    setup_agents(&home, &data).expect("setup");
    std::fs::write(&settings, "{ nope").expect("broken");
    assert!(remove_agents(&home, &data).is_err());
    assert!(
        home.join(".claude/skills/scute").exists() && data.join("agents/claude-status.sh").exists()
    );
    std::fs::write(&settings, "{}").expect("mended");
    remove_agents(&home, &data).expect("remove");
    // Settings we can't safely change stay byte for byte, and no hook is left behind.
    // (name, what is on disk)
    let rows: [(&str, &[u8]); 6] = [
        ("not an object", b"[1]"),
        ("hooks is a string", br#"{"hooks": "mine"}"#),
        ("an event is not a list", br#"{"hooks": {"Stop": {}}}"#),
        ("not json", b"{ nope"),
        ("not utf-8", &[0xff, 0xfe, 0x00]),
        ("not json, a list", b"[1,"),
    ];
    for (name, disk) in rows {
        std::fs::write(&settings, disk).expect("theirs");
        assert!(setup_agents(&home, &data).is_err(), "{name}");
        assert_eq!(std::fs::read(&settings).expect("settings"), disk, "{name}");
        assert!(!data.join("agents/claude-status.sh").exists(), "{name}");
    }
    // A file that can't be read at all (a folder where it goes) is an error, not an empty `{}` to overwrite.
    std::fs::remove_file(&settings).expect("rm");
    std::fs::create_dir(&settings).expect("dir");
    assert!(setup_agents(&home, &data).is_err(), "unreadable");
    assert!(settings.is_dir() && !data.join("agents/claude-status.sh").exists());
    // What an older version put there becomes the link when Scute starts; a skill of the person's own by our name stays.
    let codex = home.join(".agents/skills/scute");
    for (dir, text) in [(&link, "---\nname: scute\n---\nold"), (&codex, "theirs")] {
        std::fs::create_dir_all(dir).expect("dir");
        std::fs::write(dir.join("SKILL.md"), text).expect("a skill");
    }
    renew_agents(&home, &data).expect("renew");
    assert_eq!(link.is_symlink(), cfg!(unix));
    let read = |dir: &Path| std::fs::read_to_string(dir.join("SKILL.md")).expect("a skill");
    assert!(!read(&link).ends_with("old") && read(&codex) == "theirs");
    remove_skill(&home, &data).expect("remove");
    renew_agents(&home, &data).expect("renew");
    assert!(!link.exists() && !link.is_symlink() && !data.join("agents/scute").exists());
    assert_eq!(read(&codex), "theirs");
    // A failure after the hooks went in puts the settings back as they were.
    std::fs::remove_dir(&settings).expect("rm");
    std::fs::write(&settings, r#"{"theme": "dark"}"#).expect("theirs");
    std::fs::create_dir_all(data.join("agents/scute/SKILL.md")).expect("blocks the skill");
    assert!(setup_agents(&home, &data).is_err(), "skill write fails");
    assert_eq!(
        std::fs::read_to_string(&settings).expect("settings"),
        r#"{"theme": "dark"}"#
    );
    assert!(!data.join("agents/claude-status.sh").exists());
}

#[test]
fn a_tool_name_that_leaves_its_folder_touches_nothing() {
    let design = Design::defaults().expect("design");
    let data = scratch("names");
    let outside = data.join("keep");
    std::fs::create_dir_all(&outside).expect("keep");
    let asset = design.shell.tools[0]
        .assets
        .values()
        .next()
        .expect("asset")
        .clone();
    let plat = platform();
    for name in [
        "../keep", "..", "/abs", "a/b", "", "nul", "tool.", "CON.txt",
    ] {
        let tool = Tool {
            name: name.into(),
            version: "1".into(),
            licence: String::new(),
            assets: [(plat.clone(), asset.clone())].into(),
        };
        assert_eq!(have(&tool, &data), Have::Missing, "{name:?}");
        assert!(install_tool(&tool, &data).is_err(), "{name:?}");
        assert!(remove_tool(&tool, &data).is_err(), "{name:?}");
    }
    assert!(outside.exists() && !data.join("kit").exists());
}

/// Downloads the pinned Starship and Sheldon into a scratch folder: `cargo test -p scute-kit -- --ignored`.
#[test]
#[ignore = "downloads from GitHub"]
fn installs_the_pinned_tools_for_real() {
    let design = Design::defaults().expect("design");
    let data = scratch("install");
    install(
        &design.shell,
        &design.themes[0].roles(&design.ui.derive),
        &data,
    )
    .expect("install");
    assert_eq!(state(&data), State::On);
    let skink = design
        .shell
        .tools
        .iter()
        .find(|t| t.name == "skink")
        .expect("skink");
    install_tool(skink, &data).expect("skink");
    for tool in ["starship", "sheldon", "skink"] {
        let out = std::process::Command::new(data.join("kit/bin").join(tool))
            .arg("--version")
            .output()
            .expect(tool);
        assert!(
            String::from_utf8_lossy(&out.stdout).contains(tool),
            "{tool} runs"
        );
    }
    let out = std::process::Command::new(data.join("kit/bin/starship"))
        .args(["prompt"])
        .env("STARSHIP_CONFIG", data.join("kit/starship.toml"))
        .output()
        .expect("starship prompt");
    assert!(
        out.status.success() && !out.stdout.is_empty(),
        "our config parses: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        data.join("kit/nushell/vendor/autoload/starship.nu")
            .exists()
    );
    uninstall(&data).expect("uninstall");
    assert!(!data.join("kit").exists());
}

#[test]
fn removing_starship_takes_the_script_that_calls_it() {
    let design = Design::defaults().expect("design");
    let starship = design.shell.tools.iter().find(|t| t.name == "starship");
    let data = scratch("nu-script");
    let script = data.join("kit/nushell/vendor/autoload/starship.nu");
    std::fs::create_dir_all(script.parent().expect("parent")).expect("dir");
    std::fs::write(&script, "starship prompt").expect("script");
    remove_tool(starship.expect("starship is pinned"), &data).expect("remove");
    assert!(!script.exists());
    let _ = std::fs::remove_dir_all(&data);
}

#[test]
fn an_oh_my_zsh_theme_picks_its_twin() {
    let mut kit = Design::defaults().expect("design").shell;
    let zshrc = "# ZSH_THEME=\"robbyrussell\"\nZSH_THEME=\"agnoster\"\n";
    assert_eq!(omz_theme(zshrc), Some("agnoster"));
    assert!(preset(&kit, zshrc).is_some_and(|p| p.contains("\\ue0b0")));
    assert_eq!(kit.preset, "agnoster", "everyone's default");
    // (setting, .zshrc, whether it picks the agnoster preset)
    for (name, rc, picked) in [
        ("agnoster", "ZSH_THEME=robbyrussell", true),
        ("auto", zshrc, true),
        ("auto", "ZSH_THEME=robbyrussell", false),
        ("plain", zshrc, false),
        ("scute", zshrc, false),
    ] {
        kit.preset = name.into();
        assert_eq!(preset(&kit, rc).is_some(), picked, "{name} {rc}");
    }
}

#[test]
fn a_tool_on_path_is_theirs_and_ours_comes_and_goes() {
    let design = Design::defaults().expect("design");
    let skink = design
        .shell
        .tools
        .iter()
        .find(|t| t.name == "skink")
        .expect("skink is pinned");
    let data = scratch("tools");
    // Not on PATH, not ours: missing.
    let path = std::env::var_os("PATH");
    if which_in(&path, "skink") {
        assert!(
            matches!(have(skink, &data), Have::Theirs { .. }),
            "one from elsewhere is theirs"
        );
        assert!(
            !install_plan(&design.shell, &data)
                .iter()
                .any(|(w, _)| w.starts_with("skink")),
            "and never downloaded"
        );
    }
    let bin = data.join("kit/bin");
    std::fs::create_dir_all(&bin).expect("bin");
    std::fs::write(bin.join("skink"), "").expect("ours");
    std::fs::write(bin.join("skink.version"), "1.0.0").expect("version");
    assert_eq!(
        have(skink, &data),
        Have::Ours {
            version: "1.0.0".into()
        }
    );
    remove_tool(skink, &data).expect("remove");
    assert!(!bin.join("skink").exists() && !bin.join("skink.version").exists());
}

fn which_in(path: &Option<std::ffi::OsString>, name: &str) -> bool {
    path.as_ref()
        .is_some_and(|p| std::env::split_paths(p).any(|d| d.join(name).is_file()))
}

#[test]
fn updates_compare_versions_and_know_how_a_copy_came() {
    use scute_kit::update::{How, how, newer};
    // (running, out, out is newer).
    for (have, out, want) in [
        ("1.0.0", "1.0.1", true),
        ("1.0.1", "1.0.1", false),
        ("1.9.2", "1.10.0", true),
        ("2.0.0", "1.99.99", false),
        ("1.0", "1.0.1", true),
    ] {
        assert_eq!(newer(have, out), want, "{have} -> {out}");
    }
    let home = Path::new("/home/me");
    let scripted = match std::env::consts::OS {
        "macos" => "/home/me/Applications/Scute.app/Contents/MacOS/scute",
        _ => "/home/me/.local/bin/scute",
    };
    let page = match std::env::consts::OS {
        "linux" | "macos" => How::Script,
        _ => How::Page,
    };
    // (where it runs from, $APPIMAGE, how it updates).
    let rows: [(&str, Option<&str>, How); 3] = [
        (scripted, None, page),
        ("/usr/bin/scute", None, How::Page),
        (
            "/tmp/.mount_x/usr/bin/scute",
            Some("/home/me/Apps/Scute.AppImage"),
            How::AppImage("/home/me/Apps/Scute.AppImage".into()),
        ),
    ];
    for (exe, appimage, want) in rows {
        assert_eq!(
            how(Path::new(exe), Some(home), appimage.map(Into::into)),
            want,
            "{exe}"
        );
    }
    // A home reached through a link: the program's own path comes resolved.
    let root = scratch("linked-home");
    let real = root
        .canonicalize()
        .expect("scratch")
        .join("var/me")
        .join(scripted.trim_start_matches("/home/me/"));
    std::fs::create_dir_all(real.parent().expect("parent")).expect("dir");
    std::fs::write(&real, "").expect("program");
    std::os::unix::fs::symlink(root.join("var/me"), root.join("me")).expect("link");
    assert_eq!(how(&real, Some(&root.join("me")), None), How::Script);
    let _ = std::fs::remove_dir_all(&root);
}

const ZSH: &str = r#"eval "$(scee --init zsh)""#;

#[test]
fn the_shell_line_goes_in_once_and_comes_out_to_the_same_bytes() {
    // (name, the file before)
    let files: &[(&str, &str)] = &[
        ("empty", ""),
        ("ends a line", "export A=1\n"),
        ("ends mid-line", "export A=1\nalias l=ls"),
        ("windows ends", "export A=1\r\nalias l=ls\r\n"),
        ("windows, mid-line", "export A=1\r\nalias l=ls"),
        ("blank lines", "a\n\n\n"),
    ];
    for (name, before) in files {
        let after = dotfile::with_line(before.as_bytes(), ZSH);
        assert_eq!(dotfile::line_in(&after, ZSH), Line::Ours, "{name}");
        assert!(after.starts_with(before.as_bytes()), "{name}");
        let crlf = |t: &[u8]| String::from_utf8_lossy(t).matches('\r').count();
        assert_eq!(crlf(&after) > 0, before.contains('\r'), "{name}");
        assert_eq!(
            dotfile::without_line(&after, ZSH),
            before.as_bytes(),
            "{name}"
        );
        // What the person adds after it stays.
        let more = [&after[..], b"\nlater\n"].concat();
        let left = dotfile::without_line(&more, ZSH);
        assert!(
            left.ends_with(b"later\n") && left.starts_with(before.as_bytes()),
            "{name}"
        );
    }
}

#[test]
fn the_shell_line_is_told_from_the_persons_own() {
    let ours = String::from_utf8(dotfile::with_line(b"", ZSH)).expect("utf8");
    let changed = ours.replace(ZSH, "eval \"$(scee --init zsh)\" || true");
    let rows: &[(&str, &str, Line)] = &[
        ("nothing", "", Line::Absent),
        ("other things", "export A=1\n", Line::Absent),
        ("a comment", "# eval \"$(scee --init zsh)\"\n", Line::Absent),
        (
            "their line",
            "  eval \"$(scee --init zsh)\"\n",
            Line::Theirs,
        ),
        (
            "the printed line",
            "source ~/.local/share/scute/shell/zsh/scute.zsh\n",
            Line::Theirs,
        ),
        ("ours", &ours, Line::Ours),
        ("ours, changed", &changed, Line::Theirs),
    ];
    for (name, text, want) in rows {
        assert_eq!(dotfile::line_in(text.as_bytes(), ZSH), *want, "{name}");
    }
}

#[cfg(unix)]
#[test]
fn the_shell_file_keeps_its_link_and_mode() {
    use std::os::unix::fs::{PermissionsExt as _, symlink};
    let home = scratch("rc");
    let (real, link) = (home.join("dots/zshrc"), home.join(".zshrc"));
    std::fs::create_dir_all(home.join("dots")).expect("dots");
    std::fs::write(&real, "a\n").expect("rc");
    std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o600)).expect("mode");
    symlink(&real, &link).expect("link");
    let env = |k: &str| match k {
        "HOME" => Some(home.display().to_string()),
        "SHELL" => Some("/bin/zsh".to_owned()),
        _ => None,
    };
    let found = dotfile::startups(&env);
    assert_eq!(found.len(), 1, "{found:?}");
    let zsh = &found[0];
    zsh.add().expect("add");
    zsh.add().expect("add again");
    let text = std::fs::read_to_string(&real).expect("rc");
    assert_eq!(text.matches("scee --init").count(), 1, "{text}");
    assert!(link.is_symlink());
    let mode = std::fs::metadata(&real).expect("meta").permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
    zsh.remove().expect("remove");
    assert_eq!(std::fs::read_to_string(&real).expect("rc"), "a\n");
    // A second hard link is not cut off.
    std::fs::hard_link(&real, home.join("other")).expect("hard link");
    assert!(zsh.add().is_err());
    assert_eq!(std::fs::read_to_string(&real).expect("rc"), "a\n");
}
