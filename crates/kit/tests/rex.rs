//! What Scute puts in `~/.local/bin` for Rex is what it takes out again, in a scratch home with a stand-in script.
#![cfg(unix)]

use scute_config::{Design, RexHow};
use scute_kit::rex;

#[test]
fn only_what_scute_put_there_is_taken_out() {
    let home = std::env::temp_dir().join(format!("scute-rex-home-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    let (bin, data) = (home.join(".local/bin"), home.join("data"));
    std::fs::create_dir_all(&bin).expect("bin");
    std::fs::create_dir_all(&data).expect("data");
    // SAFETY: the only test in this file, set before anything here reads them.
    unsafe {
        std::env::set_var("HOME", &home);
        std::env::set_var("PATH", "/usr/bin:/bin");
    }
    let design = Design::defaults().expect("design");
    let mut source = design.shell.rex.sources["linux"].clone();
    source.how = RexHow::Script;
    let script = home.join("install.sh");
    std::fs::write(
        &script,
        r#"b=$HOME/.local/bin
printf '#!/bin/sh\necho "$*" >>"$HOME/calls"\ncase "$1" in version) echo "rex 9.9.9";; esac\n' >"$b/rex"
chmod +x "$b/rex"
echo helper >"$b/rex-net-ts"
ln -sf rex "$b/rex-open"
"#,
    )
    .expect("script");
    std::fs::write(bin.join("rex-net-theirs"), "theirs").expect("theirs");
    let has = |name: &str| std::fs::symlink_metadata(bin.join(name)).is_ok();

    rex::install(&source, &script, &data).expect("install");
    assert!(rex::find(&source, &data).expect("there").ours);
    // A rex put in its place since is not ours, and stays.
    std::fs::write(bin.join("rex"), "#!/bin/sh\necho 'rex 10.0.0'\n").expect("their rex");
    assert!(!rex::find(&source, &data).expect("there").ours);
    rex::remove(&source, &data).expect("remove");
    assert!(has("rex") && has("rex-net-theirs"), "theirs stay");
    assert!(!has("rex-net-ts") && !has("rex-open"), "ours go");

    std::fs::remove_file(bin.join("rex")).expect("gone");
    rex::install(&source, &script, &data).expect("install again");
    rex::remove(&source, &data).expect("remove again");
    assert!(!has("rex") && !has("rex-net-ts") && !has("rex-open") && has("rex-net-theirs"));
    let calls = std::fs::read_to_string(home.join("calls")).expect("calls");
    assert!(
        calls.contains("server uninstall --help\nserver uninstall\n"),
        "{calls}"
    );
    let _ = std::fs::remove_dir_all(home);
}
