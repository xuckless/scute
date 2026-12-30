//! `reach` against a fake `ssh` on the PATH (never a real machine): a host that answers forwards its Rex socket,
//! one that refuses gives ssh's own reason; and typed hosts read as endpoints.

#![cfg(unix)]

use scute_session::{default_socket, host_of, reach};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

/// The fake: `ssh <opts> deny ...` fails as a refused key would; the socket query prints a path after what a login says; `-N -L local:remote`
/// listens on `local` (with python) as a forward would.
const FAKE: &str = r#"#!/bin/sh
for a in "$@"; do case "$a" in deny|*@deny) echo "debug" >&2; echo "user@deny: Permission denied (publickey)." >&2; exit 255;; esac; done
case "$*" in
  *" -L "*) for a in "$@"; do prev="$cur"; cur="$a"; [ "$prev" = "-L" ] && fwd="$a"; done
            exec python3 -c 'import socket,sys,time; s=socket.socket(socket.AF_UNIX); s.bind(sys.argv[1]); s.listen(); time.sleep(5)' "${fwd%%:*}";;
  *) printf 'Welcome to box\nrex-at:/run/user/1000/rex/server.sock\n';;
esac
"#;

#[test]
fn reaches_through_a_fake_ssh() {
    let dir = std::env::temp_dir().join(format!("scute-fake-ssh-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("dir");
    let ssh = dir.join("ssh");
    std::fs::write(&ssh, FAKE).expect("fake ssh");
    std::fs::set_permissions(&ssh, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    let path = std::env::var("PATH").unwrap_or_default();
    // SAFETY: this test binary has this one test, so nothing else reads the environment meanwhile.
    unsafe {
        std::env::set_var("PATH", format!("{}:{path}", dir.display()));
        std::env::set_var("XDG_RUNTIME_DIR", &dir);
    }
    let ok = reach("ssh://me@box", 3000).expect("forwarded");
    // The socket carries the endpoint's hash, so lookalike hosts never share one.
    let ok_name = ok.to_string_lossy();
    assert!(
        ok_name.contains("/scute/me-box.") && ok_name.ends_with(".sock"),
        "{ok:?}"
    );
    let no = reach("ssh://user@deny", 3000).expect_err("refused");
    assert!(
        no.to_string().contains("Permission denied (publickey)"),
        "{no}"
    );
    assert!(reach("tcp://x:1", 100).is_err());

    // A Mac's own REX_SERVER spells its folder's space with %20.
    let encoded = "unix:///Users/me/Library/Application%20Support/rex/server.sock";
    let plain = Path::new("/Users/me/Library/Application Support/rex/server.sock");
    assert_eq!(reach(encoded, 100).expect("a local socket"), plain);
    // SAFETY: as above, the only test in this binary.
    for (address, path) in [
        (encoded, plain),
        (plain.to_str().expect("UTF-8"), plain),
        // Only an address is encoded: a plain path keeps its `%`.
        ("/tmp/a%20b/rex.sock", Path::new("/tmp/a%20b/rex.sock")),
    ] {
        unsafe { std::env::set_var("REX_SERVER", address) };
        assert_eq!(default_socket().as_deref(), Some(path), "{address}");
    }
    #[cfg(target_os = "linux")]
    {
        // Rex keeps out of a runtime folder others can enter.
        let state = dir.join("state");
        unsafe {
            std::env::remove_var("REX_SERVER");
            std::env::set_var("XDG_STATE_HOME", &state);
        }
        for (mode, socket) in [
            (0o700, dir.join("rex/server.sock")),
            (0o755, state.join("rex/run/server.sock")),
        ] {
            std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(mode)).expect("chmod");
            assert_eq!(default_socket(), Some(socket), "{mode:o}");
        }
    }

    let typed = [
        ("ssh://me@box", Some(("ssh://me@box", "box"))),
        ("me@box", Some(("ssh://me@box", "box"))),
        ("box", Some(("ssh://box", "box"))),
        (
            "unix:///tmp/rex.sock",
            Some(("unix:///tmp/rex.sock", "rex.sock")),
        ),
        ("", None),
        ("me @box", None),
    ];
    for (t, want) in typed {
        let got = host_of(t);
        assert_eq!(
            got.as_ref().map(|(e, n)| (e.as_str(), n.as_str())),
            want,
            "{t}"
        );
    }
    let _ = std::fs::remove_dir_all(dir);
}
