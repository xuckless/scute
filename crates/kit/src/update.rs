//! Updates: the newest release on GitHub, how this copy of Scute was installed, and bringing it up to that release.
//! Run off the main thread, on the person's click (the check also at start). Nothing here restarts the app.

use super::{check_hash, download, io, run_timed};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

/// How long asking GitHub may take; a check that hangs is told as failed.
const ASK_WAIT: Duration = Duration::from_secs(20);
/// How long the install script may take: it downloads the whole release for this machine.
const INSTALL_WAIT: Duration = Duration::from_secs(900);

/// How this copy brings itself up to a release.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum How {
    /// Put there by `install.sh` (for one person, no sudo): the same script, for the new version, puts it there again.
    Script,
    /// An AppImage at this path: the new one is written over it.
    AppImage(PathBuf),
    /// A package the system owns (deb, dmg in /Applications, the Windows installers): the release page, to install
    /// it the way it came.
    Page,
}

/// Where `install.sh` leaves the app, under home, per system. Add a row when it installs somewhere new.
const SCRIPTED: &[(&str, &str)] = &[
    ("linux", ".local/bin/scute"),
    ("macos", "Applications/Scute.app/Contents/MacOS/scute"),
];

/// How the copy running at `exe` (links resolved) updates. `appimage` is `$APPIMAGE`, which an AppImage's runtime
/// sets to the file it was started from.
pub fn how(exe: &Path, home: Option<&Path>, appimage: Option<PathBuf>) -> How {
    let scripted = home.is_some_and(|h| {
        SCRIPTED
            .iter()
            .filter(|(os, _)| *os == std::env::consts::OS)
            // `exe` comes resolved, and a home can be reached through a link (Silverblue's `/home`).
            .any(|(_, at)| exe == h.join(at) || h.join(at).canonicalize().is_ok_and(|p| p == exe))
    });
    match (appimage, scripted) {
        (Some(file), _) => How::AppImage(file),
        (None, true) => How::Script,
        (None, false) => How::Page,
    }
}

/// The newest release's version (`1.2.3`), from where GitHub sends `releases/latest`: no API, no rate limit.
pub fn newest(repo: &str) -> std::io::Result<String> {
    // Windows' own curl has no `/dev/null`.
    let nowhere = if cfg!(windows) { "NUL" } else { "/dev/null" };
    let mut ask = scute_config::helper("curl");
    ask.args([
        "-fsSI",
        "--proto",
        "=https",
        "-o",
        nowhere,
        "-w",
        "%{redirect_url}",
    ])
    .arg(format!("https://github.com/{repo}/releases/latest"));
    let (done, said, _) = run_timed(&mut ask, ASK_WAIT)?;
    let to = String::from_utf8_lossy(&said);
    match (done.success(), to.trim().rsplit_once("/tag/v")) {
        (true, Some((_, version))) if !version.is_empty() => Ok(version.to_owned()),
        _ => Err(io("could not reach GitHub's releases")),
    }
}

/// Whether `out` is a later version than `have`, part by part (`1.10.0` is after `1.9.2`).
pub fn newer(have: &str, out: &str) -> bool {
    let parts = |v: &str| -> Vec<u64> { v.split('.').map(|p| p.parse().unwrap_or(0)).collect() };
    parts(out) > parts(have)
}

/// The release page of `version`.
pub fn page(repo: &str, version: &str) -> String {
    format!("https://github.com/{repo}/releases/tag/v{version}")
}

/// Brings this copy up to `version`, the way `how` says; the new one runs from the next start. `scratch` is a folder
/// of ours to download into.
pub fn apply(repo: &str, version: &str, how: &How, scratch: &Path) -> std::io::Result<()> {
    let base = format!("https://github.com/{repo}/releases/download/v{version}");
    std::fs::create_dir_all(scratch)?;
    match how {
        How::Script => {
            let script = scratch.join("install.sh");
            download(&format!("{base}/install.sh"), &script)?;
            let mut run = Command::new("sh");
            run.arg(&script)
                .env("SCUTE_VERSION", version)
                .env("SCUTE_REPO", repo);
            let (done, _, said) = run_timed(&mut run, INSTALL_WAIT)?;
            let said = String::from_utf8_lossy(&said);
            match done.success() {
                true => Ok(()),
                false => Err(io(said
                    .lines()
                    .rev()
                    .map(|l| l.trim().trim_start_matches("scute: "))
                    .find(|l| !l.is_empty())
                    .unwrap_or("the install script failed"))),
            }
        }
        How::AppImage(file) => {
            let sums = scratch.join("SHA256SUMS");
            download(&format!("{base}/SHA256SUMS"), &sums)?;
            let sums = std::fs::read_to_string(sums)?;
            let (want, name) = sums
                .lines()
                .filter_map(|l| l.split_once(char::is_whitespace))
                .map(|(hash, name)| (hash, name.trim().trim_start_matches('*')))
                .find(|(_, name)| name.ends_with(".AppImage"))
                .ok_or_else(|| io(format!("v{version} has no AppImage")))?;
            // Written beside the old one and moved over it: a half-written AppImage is never the one that starts.
            let fresh = file.with_extension("new");
            let url = format!("{base}/{name}");
            download(&url, &fresh)?;
            check_hash(&fresh, want, &url)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt as _;
                std::fs::set_permissions(&fresh, std::fs::Permissions::from_mode(0o755))?;
            }
            std::fs::rename(&fresh, file)
        }
        How::Page => Err(io("this copy updates from the release page")),
    }
}
