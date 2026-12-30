#![cfg(unix)]
//! Installing the plugins with stand-in programs, in a scratch home. Its own program: it points HOME there.
mod common;
use common::use_home;
use scute_config::Design;
use scute_kit::*;

/// `install` with stand-ins for the pinned programs (already at their pinned versions, so nothing is downloaded): the
/// plugins are fetched there and then, a failure says Sheldon's own last line and leaves Starship on and the plugin
/// file as it was, and the next click finishes the job.
#[test]
fn plugins_are_fetched_at_install_and_a_failure_is_said() {
    use std::os::unix::fs::PermissionsExt as _;
    let design = Design::defaults().expect("design");
    let roles = design.themes[0].roles(&design.ui.derive);
    let root = std::env::temp_dir().join(format!("scute-kit-fetch-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    // A home of no one's: a Sheldon config of the person running the tests would keep the kit's plugins out.
    let data = root.join("data");
    use_home(&root, "home");
    let (bin, sheldon) = (data.join("kit/bin"), data.join("kit/sheldon"));
    std::fs::create_dir_all(&bin).expect("bin");
    std::fs::create_dir_all(&sheldon).expect("sheldon");
    // Sheldon's stand-in prints what its mode file says for `source` and fails the way Sheldon does offline.
    let program = "#!/bin/sh\nmode=$(cat \"$SHELDON_CONFIG_DIR/mode\")\n\
        [ \"$mode\" = fail ] && { printf 'ERROR: x\\n  due to: no route to github.com\\n' >&2; exit 2; }\n\
        [ \"$2\" = source ] && printf '%s\\n' \"$mode\"\nexit 0\n";
    let mut kit = design.shell.clone();
    kit.tools
        .retain(|t| t.name == "starship" || t.name == "sheldon");
    for tool in &kit.tools {
        let path = bin.join(&tool.name);
        std::fs::write(
            &path,
            if tool.name == "sheldon" {
                program
            } else {
                "#!/bin/sh\n"
            },
        )
        .expect("program");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("mode");
        std::fs::write(bin.join(format!("{}.version", tool.name)), &tool.version).expect("version");
    }
    // (what happened, Sheldon's mode, plugins on, the click's result, plugins.zsh after).
    let rows: &[(&str, &str, bool, Result<(), &str>, Option<&str>)] = &[
        ("fetched", "source one", true, Ok(()), Some("source one\n")),
        (
            "offline: said, and the file stays",
            "fail",
            true,
            Err("the plugins could not be fetched: due to: no route to github.com"),
            Some("source one\n"),
        ),
        (
            "online again",
            "source two",
            true,
            Ok(()),
            Some("source two\n"),
        ),
        (
            "none wanted: the file goes",
            "source three",
            false,
            Ok(()),
            None,
        ),
    ];
    for (name, mode, on, want, file) in rows {
        std::fs::write(sheldon.join("mode"), mode).expect("mode");
        kit.plugins.iter_mut().for_each(|p| p.on = *on);
        let got = install(&kit, &roles, &data).map_err(|e| e.to_string());
        assert_eq!(
            got.as_ref().map_err(String::as_str),
            want.as_ref().map_err(|e| *e),
            "{name}"
        );
        assert_eq!(state(&data), State::On, "{name}: Starship is on either way");
        assert_eq!(
            std::fs::read_to_string(sheldon.join("plugins.zsh"))
                .ok()
                .as_deref(),
            *file,
            "{name}"
        );
        assert_eq!(
            std::fs::read_to_string(bin.join("starship")).expect("starship"),
            "#!/bin/sh\n",
            "{name}: a program at its pinned version is not downloaded again"
        );
    }
    // A switch pressed later: (what, Sheldon's mode, plugins on, plugins.zsh after).
    let rows: &[(&str, &str, bool, Option<&str>)] = &[
        ("on again", "source four", true, Some("source four\n")),
        (
            "nothing changed, nothing run",
            "fail",
            true,
            Some("source four\n"),
        ),
        ("off", "source five", false, None),
        (
            "offline: the old list stays, to try again",
            "fail",
            true,
            None,
        ),
        ("tried again", "source six", true, Some("source six\n")),
    ];
    for (name, mode, on, file) in rows {
        std::fs::write(sheldon.join("mode"), mode).expect("mode");
        kit.plugins.iter_mut().for_each(|p| p.on = *on);
        let _ = replugin(&kit, &data);
        assert_eq!(
            std::fs::read_to_string(sheldon.join("plugins.zsh"))
                .ok()
                .as_deref(),
            *file,
            "{name}"
        );
    }
}
