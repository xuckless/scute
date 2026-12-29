//! A person with their own Starship and Sheldon: the kit finds their programs where their shell puts them, and leaves
//! their configs to them. Its own program: it points HOME at a scratch home.
#![cfg(unix)]
use scute_config::Design;
use scute_kit::*;
use std::os::unix::fs::PermissionsExt as _;

#[test]
fn their_own_setup_is_found_and_left_alone() {
    let root = std::env::temp_dir().join(format!("scute-kit-theirs-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let (home, data) = (root.join("home"), root.join("data"));
    for (path, text) in [
        (".local/bin/starship", "#!/bin/sh\n"),
        (".config/starship.toml", "format = \"mine\"\n"),
        (".config/sheldon/plugins.toml", "shell = \"zsh\"\n"),
    ] {
        let path = home.join(path);
        std::fs::create_dir_all(path.parent().expect("folder")).expect("folder");
        std::fs::write(&path, text).expect("file");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("mode");
    }
    // SAFETY: the only test in this binary, and no other thread is running yet.
    unsafe {
        std::env::set_var("HOME", &home);
        std::env::set_var("PATH", "/nonexistent");
    }
    let design = Design::defaults().expect("design");
    let starship = design
        .shell
        .tools
        .iter()
        .find(|t| t.name == "starship")
        .expect("starship");
    assert_eq!(
        have(starship, &data),
        Have::Theirs {
            path: home.join(".local/bin/starship")
        }
    );

    std::fs::create_dir_all(data.join("kit/sheldon")).expect("kit");
    std::fs::write(data.join("kit/starship.toml"), "ours").expect("ours");
    repaint(
        &design.shell,
        &design.themes[0].roles(&design.ui.derive),
        &data,
    )
    .expect("repaint");
    assert!(
        !data.join("kit/starship.toml").exists(),
        "their starship.toml wins"
    );
    assert_eq!(state(&data), State::Missing, "no install has finished here");
    let _ = std::fs::remove_dir_all(&root);
}
