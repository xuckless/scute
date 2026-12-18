#![cfg(unix)]
//! What a zsh Seesaw starts does with the kit, with no network: stand-ins for Starship and the plugins in a scratch kit
//! folder, `zsh` started through the session crate in each kind of home. Skipped where zsh isn't installed. The same
//! with the real tools and Oh My Zsh is `pipeline.rs`.

mod common;
use common::{HOMES, start, use_home};
use std::os::unix::fs::PermissionsExt as _;

/// Starship's stand-in sets the prompt once and has a prompt hook, as the real one does. The plugins' stand-in starts from a
/// prompt hook that removes itself, as zsh-autosuggestions does.
const FILES: &[(&str, &str, u32)] = &[
    ("kit/on", "", 0o644),
    ("kit/starship.toml", "", 0o644),
    (
        "kit/bin/starship",
        "#!/bin/sh\n[ \"$1\" = init ] && echo 'PS1=\"fake> \"; fake_p() { HOOKED=1 }; precmd_functions+=(fake_p)'\n",
        0o755,
    ),
    (
        "kit/sheldon/plugins.zsh",
        "autoload -Uz add-zsh-hook\n_p_start() { add-zsh-hook -d precmd _p_start; PLUGGED=1 }\nadd-zsh-hook precmd _p_start\n",
        0o644,
    ),
];
/// Typed at the first prompt, answered at the second: the plugins and Starship's hook started by the first prompt, the
/// kit's `bin` is among the first two on PATH, Starship's config is named and its prompt is still the one shown.
const PROBE: &str = "true\rprint -r -- \"KIT-${PLUGGED}-${HOOKED}-${(M)#path[1,2]:#*/kit/bin}-${STARSHIP_CONFIG:t}-${${(M)PS1:#*fake> *}:+themed}-END\"; exit\r";
const WANT: &str = "KIT-1-1-1-starship.toml-themed-END";

#[test]
fn every_kind_of_home_gets_the_kit_at_its_first_prompt() {
    if !std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
        .any(|d| d.join("zsh").is_file())
    {
        eprintln!("zsh is not installed: skipped");
        return;
    }
    let root = std::env::temp_dir().join(format!("seesaw-zsh-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    for (i, (name, files, with_omz)) in HOMES.iter().enumerate() {
        if *with_omz {
            continue;
        }
        let home = use_home(&root, &format!("h{i}"));
        for (path, text) in *files {
            let path = home.join(path);
            std::fs::create_dir_all(path.parent().expect("folder")).expect("folder");
            std::fs::write(path, text).expect("file");
        }
        for (path, text, mode) in FILES {
            let path = root.join("data/seesaw").join(path);
            std::fs::create_dir_all(path.parent().expect("folder")).expect("folder");
            std::fs::write(&path, text).expect("file");
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(*mode)).expect("mode");
        }
        let (_, shown) = start(PROBE);
        assert!(shown.contains(WANT), "{name}: {shown:?}");
        for bad in ["zsh:", "not found", "No such file", "(eval)"] {
            assert!(!shown.contains(bad), "{name}: {bad} in {shown:?}");
        }
    }
    let _ = std::fs::remove_dir_all(&root);
}
