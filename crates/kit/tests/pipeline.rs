#![cfg(unix)]
//! The shell kit end to end, the way the app runs it: install into a scratch data folder through the public API, then
//! start `zsh` through the session crate (same environment and ZDOTDIR wrapper as a pane) in each kind of home and
//! read what it shows. Needs the network and zsh, git and curl: `cargo test -p seesaw-kit --test pipeline -- --ignored
//! --nocapture` (the start times print). Everything lives under a scratch folder, never the real home.

use seesaw_config::Design;
use seesaw_kit::*;

mod common;
use common::{HOMES, sh, start, use_home};
use std::time::Duration;

/// What the probe prints when the kit is fully there: autosuggestions already wrapping the keys at the first prompt,
/// syntax highlighting loaded, the kit's `bin` among the first two on PATH (counted: 1), Starship's config named.
const PROBE: &str = "print -r -- \"KIT-${${widgets[self-insert]}:#*autosuggest*}-${+ZSH_HIGHLIGHT_VERSION}-${(M)#path[1,2]:#*/kit/bin}-${STARSHIP_CONFIG:t}-END\"; exit\r";
const FULL: &str = "KIT--1-1-starship.toml-END";
const FIRST_PROMPT_LIMIT: Duration = Duration::from_secs(4);

#[test]
#[ignore = "downloads from GitHub"]
fn the_kit_installs_and_every_kind_of_home_starts_with_it() {
    let root = std::env::temp_dir().join(format!("seesaw-pipeline-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let design = Design::defaults().expect("design");
    let roles = design.themes[0].roles(&design.ui.derive);
    let omz = root.join("omz");
    sh(&[
        "git",
        "clone",
        "-q",
        "--depth",
        "1",
        "https://github.com/ohmyzsh/ohmyzsh",
        &omz.display().to_string(),
    ]);

    // The first home also holds the data folder (`root/data`, the same for every home).
    use_home(&root, "h0");
    let data = data_dir().expect("data folder");
    install(&design.shell, &roles, &data).expect("install");
    assert_eq!(state(&data), State::On);
    let lock = data.join("kit/sheldon-data/plugins.lock");
    let (locked, written) = (
        std::fs::metadata(&lock)
            .and_then(|m| m.modified())
            .expect("locked"),
        std::fs::read(data.join("kit/sheldon/plugins.zsh")).expect("plugins.zsh"),
    );

    for (i, (name, files, with_omz)) in HOMES.iter().enumerate() {
        let home = use_home(&root, &format!("h{}", i + 1));
        for (path, text) in *files {
            let path = home.join(path);
            std::fs::create_dir_all(path.parent().expect("folder")).expect("folder");
            std::fs::write(path, text).expect("file");
        }
        if *with_omz {
            sh(&[
                "cp",
                "-R",
                &omz.display().to_string(),
                &home.join(".oh-my-zsh").display().to_string(),
            ]);
        }
        let (took, shown) = start(PROBE);
        eprintln!("{name}: first prompt in {took:?}");
        assert!(shown.contains(FULL), "{name}: {shown:?}");
        assert!(shown.contains('\u{276f}'), "{name}: our prompt: {shown:?}");
        for bad in ["ERROR", "zsh:", "not found", "No such file", "(eval)"] {
            assert!(!shown.contains(bad), "{name}: {bad} in {shown:?}");
        }
        assert!(took < FIRST_PROMPT_LIMIT, "{name}: {took:?}");
    }
    assert_eq!(
        std::fs::metadata(&lock).and_then(|m| m.modified()).ok(),
        Some(locked),
        "starting shells never locks again"
    );
    assert_eq!(
        std::fs::read(data.join("kit/sheldon/plugins.zsh")).ok(),
        Some(written)
    );

    // Offline: a fresh kit folder with the programs but no plugins fetched. The click says why and leaves Starship on;
    // shells start at once, quiet, with the prompt; once the network is back the same click finishes the job.
    sh(&[
        "cp",
        "-R",
        &root.join("data").display().to_string(),
        &root.join("data-offline").display().to_string(),
    ]);
    let offline = root.join("data-offline");
    sh(&[
        "rm",
        "-rf",
        &offline
            .join("seesaw/kit/sheldon-data")
            .display()
            .to_string(),
        &offline
            .join("seesaw/kit/sheldon/plugins.zsh")
            .display()
            .to_string(),
    ]);
    let home = use_home(&root, "h-offline");
    // SAFETY: as above.
    unsafe {
        std::env::set_var("XDG_DATA_HOME", &offline);
        std::env::set_var("https_proxy", "http://127.0.0.1:9");
    }
    let data = data_dir().expect("data folder");
    let why = install(&design.shell, &roles, &data).expect_err("no network");
    assert!(
        why.to_string()
            .starts_with("the plugins could not be fetched: "),
        "{why}"
    );
    assert_eq!(state(&data), State::On, "Starship is on all the same");
    let (took, shown) = start(PROBE);
    eprintln!("offline: first prompt in {took:?}");
    assert!(
        shown.contains('\u{276f}') && shown.contains("-END"),
        "{shown:?}"
    );
    for bad in ["ERROR", "zsh:", "not found", "No such file"] {
        assert!(!shown.contains(bad), "offline: {bad} in {shown:?}");
    }
    assert!(took < FIRST_PROMPT_LIMIT, "offline: {took:?}");
    assert!(!shown.contains(FULL), "no plugins without a fetch");
    // SAFETY: as above.
    unsafe { std::env::remove_var("https_proxy") };
    install(&design.shell, &roles, &data).expect("the same click, online");
    let (_, shown) = start(PROBE);
    assert!(shown.contains(FULL), "{shown:?}");
    drop(home);
    let _ = std::fs::remove_dir_all(&root);
}
