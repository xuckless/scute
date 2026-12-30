//! Rex, fetched from its own source on the person's press: the download with how far it is, the install script, and
//! whether it is here. Rex is by others and never bundled.

use super::{io, run_timed};
use scute_config::store::program;
use scute_config::{RexKit, RexSource};
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

/// How long Rex's own script may take: it downloads and installs a package.
const INSTALL_WAIT: Duration = Duration::from_secs(900);
const VERSION_WAIT: Duration = Duration::from_secs(10);
const PROGRAM: &str = "rex";
/// Addresses of this computer, which may be asked over plain HTTP.
const HERE: [&str; 2] = ["http://127.0.0.1", "http://localhost"];

/// Rex as it is on this computer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    /// Empty when it is an app that says none.
    pub version: String,
    pub at: PathBuf,
}

/// This system's source.
pub fn source(rex: &RexKit) -> Option<&RexSource> {
    rex.sources.get(std::env::consts::OS)
}

/// The version in what `rex version` prints (`rex 1.0.1`).
fn version(said: &str) -> Option<&str> {
    said.lines().find_map(|l| l.trim().strip_prefix("rex "))
}

/// The `rex` program, else the app. Asks the program its version: never call it on a window's thread.
pub fn find(source: Option<&RexSource>) -> Option<Found> {
    let app = || {
        let at = source?
            .apps
            .iter()
            .map(PathBuf::from)
            .find(|a| a.exists())?;
        let version = String::new();
        Some(Found { version, at })
    };
    let Some(at) = program(PROGRAM) else {
        return app();
    };
    let mut ask = Command::new(&at);
    ask.args(["version", "--autostart=false"]);
    let (done, said, _) = run_timed(&mut ask, VERSION_WAIT).ok()?;
    match done.success() {
        true => version(&String::from_utf8_lossy(&said)).map(|v| Found {
            version: v.to_owned(),
            at,
        }),
        false => app(),
    }
}

/// How far `curl --progress-bar` says it is (`###   45.3%`).
fn percent(piece: &str) -> Option<u8> {
    let number = piece.trim_end().strip_suffix('%')?;
    let number = number.rsplit([' ', '#']).next()?;
    let number: f32 = number.parse().ok()?;
    Some(number.clamp(0.0, 100.0) as u8)
}

/// Downloads `source`'s file into `dir`, saying how far it is, and gives where it is.
pub fn fetch(source: &RexSource, dir: &Path, progress: &dyn Fn(u8)) -> std::io::Result<PathBuf> {
    let url = &source.url;
    let name = url.rsplit('/').next().unwrap_or_default();
    if !scute_config::tool_name_ok(name) {
        return Err(io(format!("{url} ends in no file name")));
    }
    std::fs::create_dir_all(dir)?;
    let to = dir.join(name);
    let proto = match HERE.iter().any(|h| url.starts_with(h)) {
        true => "=http",
        false => "=https",
    };
    let mut curl = Command::new("curl")
        .args([
            "-fL",
            "--progress-bar",
            "--proto",
            proto,
            "--proto-redir",
            proto,
        ])
        .args(["--max-time", "900", "-o"])
        .arg(&to)
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()?;
    let mut why = String::new();
    if let Some(mut said) = curl.stderr.take() {
        let mut piece = Vec::new();
        let mut buf = [0u8; 256];
        while let Ok(n @ 1..) = said.read(&mut buf) {
            for &b in &buf[..n] {
                if b != b'\r' && b != b'\n' {
                    piece.push(b);
                    continue;
                }
                let text = String::from_utf8_lossy(&piece);
                if let Some(p) = percent(&text) {
                    progress(p);
                } else if text.starts_with("curl:") {
                    why = text.into_owned();
                }
                piece.clear();
            }
        }
        // The last words may have no line end.
        let text = String::from_utf8_lossy(&piece);
        if text.starts_with("curl:") {
            why = text.into_owned();
        }
    }
    match curl.wait()?.success() {
        true => Ok(to),
        false if why.is_empty() => Err(io(format!("could not download {url}"))),
        false => Err(io(why)),
    }
}

/// Runs the fetched script; a failure carries its last line.
pub fn run_script(script: &Path, args: &[String]) -> std::io::Result<()> {
    let mut sh = Command::new("sh");
    sh.arg(script).args(args);
    let (done, printed, said) = run_timed(&mut sh, INSTALL_WAIT)?;
    if done.success() {
        return Ok(());
    }
    let said = [printed, said].concat();
    let said = String::from_utf8_lossy(&said);
    let why = said.lines().rev().map(str::trim).find(|l| !l.is_empty());
    let why = why.unwrap_or("the install script failed");
    Err(io(why.chars().take(300).collect::<String>()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_curl_and_rex_say() {
        let bars = [
            ("######        45.3%", Some(45)),
            ("################ 100.0%", Some(100)),
            ("##O#- #", None),
            ("curl: (22) 404", None),
            ("", None),
        ];
        for (piece, want) in bars {
            assert_eq!(percent(piece), want, "{piece:?}");
        }
        let said = [
            ("rex 1.0.1\ncommit: abc\n", Some("1.0.1")),
            ("not it", None),
        ];
        for (text, want) in said {
            assert_eq!(version(text), want, "{text:?}");
        }
    }

    #[test]
    fn plain_http_only_from_this_computer() {
        let design = scute_config::Design::defaults().expect("design");
        let mut source = design.shell.rex.sources["linux"].clone();
        source.url = "http://example.com/install.sh".into();
        let dir = std::env::temp_dir().join(format!("scute-rex-{}", std::process::id()));
        assert!(fetch(&source, &dir, &|_| {}).is_err());
        assert!(!dir.join("install.sh").exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn every_system_has_its_source_from_superlogical() {
        let design = scute_config::Design::defaults().expect("design");
        for os in ["linux", "macos", "windows"] {
            let url = &design.shell.rex.sources[os].url;
            assert!(
                url.starts_with("https://") && url.contains(".superlogical.com/"),
                "{url}"
            );
        }
    }
}
