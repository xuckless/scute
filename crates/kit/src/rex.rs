//! Rex's server, fetched from its own source on the person's press: the download with how far it is, the three ways
//! it goes on (Rex's script, a release archive, the system's installer), whether it is here, and taking out again
//! what Scute put in `~/.local/bin`. Rex is by others and never bundled, and no quarantine mark is ever taken off.

use super::{check_hash, io, run_timed};
use scute_config::store::{home_dir, rex_program};
use scute_config::{RexHow, RexKit, RexSource};
use serde_json::Value;
use std::io::Read as _;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

/// How long Rex's own script may take: it downloads and installs a package.
const INSTALL_WAIT: Duration = Duration::from_secs(900);
/// How long a short question to `rex` or `unzip` may take.
const ASK_WAIT: Duration = Duration::from_secs(60);
/// Addresses of this computer, which may be asked over plain HTTP.
const HERE: [&str; 2] = ["127.0.0.1", "localhost"];
/// The only site a release list and its files come from.
const MAKER: &str = "superlogical.com";
/// Redirects followed, each one checked like the first address.
const HOPS: usize = 8;
/// Where Rex's own script puts it for one person, under home.
const BIN: &str = ".local/bin";
const PROGRAM: &str = "rex";
/// What Rex's script adds beside `rex`: its network helpers, and the name its terminals open links with.
const HELPER: &str = "rex-net-";
const OPENER: &str = "rex-open";
/// What Scute put in `BIN`, in its data folder: a line each of name and stamp.
const RECORD: &str = "rex-files";

/// Rex as it is on this computer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    /// Empty when it is an app's that says none.
    pub version: String,
    pub at: PathBuf,
    /// Scute put it there, and it is still the same file: ours to take out.
    pub ours: bool,
}

/// This system's source.
pub fn source(rex: &RexKit) -> Option<&RexSource> {
    rex.sources.get(std::env::consts::OS)
}

/// The version in what `rex version` prints (`rex 1.0.1`).
fn version(said: &str) -> Option<&str> {
    said.lines().find_map(|l| l.trim().strip_prefix("rex "))
}

fn ask_version(at: &Path) -> std::io::Result<String> {
    let mut ask = scute_config::helper(at);
    ask.args(["version", "--autostart=false"]);
    let (done, said, _) = run_timed(&mut ask, ASK_WAIT)?;
    let said = String::from_utf8_lossy(&said);
    match (done.success(), version(&said)) {
        (true, Some(v)) => Ok(v.to_owned()),
        _ => Err(io(done)),
    }
}

/// The `rex` program, else the one inside Rex's app. Asks it its version: never call this on a window's thread.
pub fn find(source: &RexSource, data: &Path) -> Option<Found> {
    let at = rex_program(&source.places)?;
    let version = ask_version(&at).unwrap_or_default();
    // A program that won't say is only taken for Rex where Rex's app keeps it.
    if version.is_empty() && !source.places.iter().any(|p| at == Path::new(p)) {
        return None;
    }
    let ours = home_dir().is_some_and(|h| {
        let bin = h.join(BIN);
        at == bin.join(PROGRAM) && recorded(data, &bin).any(|name| name == PROGRAM)
    });
    Some(Found { version, at, ours })
}

/// What tells one file from another put in its place: its length and when it was written.
fn stamp(path: &Path) -> Option<String> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    let at = meta.modified().ok()?;
    let at = at.duration_since(std::time::UNIX_EPOCH).ok()?;
    Some(format!("{}.{}", meta.len(), at.as_nanos()))
}

fn rex_name(name: &str) -> bool {
    name == PROGRAM || name == OPENER || name.starts_with(HELPER)
}

/// Rex's files in `bin` as they are now: (name, stamp).
fn rex_files(bin: &Path) -> Vec<(String, String)> {
    std::fs::read_dir(bin)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let stamp = stamp(&e.path())?;
            rex_name(&name).then_some((name, stamp))
        })
        .collect()
}

/// The names Scute put in `bin` that are still what it put there.
fn recorded(data: &Path, bin: &Path) -> impl Iterator<Item = String> {
    let record = std::fs::read_to_string(data.join(RECORD)).unwrap_or_default();
    let now = rex_files(bin);
    now.into_iter()
        .filter(move |(name, stamp)| record.lines().any(|l| l == format!("{name} {stamp}")))
        .map(|(name, _)| name)
}

/// Scheme and host, only for an address written plainly enough that nothing else can be meant.
fn origin(url: &str) -> Option<(&str, &str)> {
    let (scheme, rest) = url.split_once("://")?;
    let at = rest.split(['/', '?', '#']).next()?;
    let host = match at.rsplit_once(':') {
        Some((host, port)) if port.bytes().all(|b| b.is_ascii_digit()) => host,
        _ => at,
    };
    let plain = |b: u8| b.is_ascii_alphanumeric() || b == b'.' || b == b'-';
    host.bytes().all(plain).then_some((scheme, host))
}

/// Whether `url` may be fetched: HTTPS, from Rex's maker where `its_own`; this computer in any case.
fn allowed(url: &str, its_own: bool) -> bool {
    origin(url).is_some_and(|(scheme, host)| {
        let makers = host == MAKER || host.ends_with(&format!(".{MAKER}"));
        (HERE.contains(&host) && ["http", "https"].contains(&scheme))
            || (scheme == "https" && (makers || !its_own))
    })
}

/// How far `curl --progress-bar` says it is (`###   45.3%`).
fn percent(piece: &str) -> Option<u8> {
    let number = piece.trim_end().strip_suffix('%')?;
    let number = number.rsplit([' ', '#']).next()?;
    let number: f32 = number.parse().ok()?;
    Some(number.clamp(0.0, 100.0) as u8)
}

/// Downloads `url` to `to`, saying how far it is. Redirects are followed one at a time, so each is checked.
fn get(url: &str, to: &Path, its_own: bool, progress: &dyn Fn(u8)) -> std::io::Result<()> {
    let mut url = url.to_owned();
    for _ in 0..HOPS {
        if !allowed(&url, its_own) {
            return Err(io(format!("{url} is not an address to fetch Rex from")));
        }
        let mut curl = scute_config::helper("curl")
            .args(["-f", "--progress-bar", "--proto", "=http,https"])
            .args(["--max-time", "900", "--max-filesize", "536870912"])
            .args(["-w", "%{redirect_url}", "-o"])
            .arg(to)
            .arg(&url)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let mut why = String::new();
        if let Some(mut said) = curl.stderr.take() {
            let mut piece = Vec::new();
            let mut heard = |piece: &mut Vec<u8>| {
                let text = String::from_utf8_lossy(piece);
                if let Some(p) = percent(&text) {
                    progress(p);
                } else if text.starts_with("curl:") {
                    why = text.into_owned();
                }
                piece.clear();
            };
            let mut buf = [0u8; 256];
            while let Ok(n @ 1..) = said.read(&mut buf) {
                for &b in &buf[..n] {
                    match b {
                        b'\r' | b'\n' => heard(&mut piece),
                        b => piece.push(b),
                    }
                }
            }
            // The last words may have no line end.
            heard(&mut piece);
        }
        let done = curl.wait_with_output()?;
        if !done.status.success() {
            return Err(match why.is_empty() {
                true => io(format!("could not download {url}")),
                false => io(why),
            });
        }
        match String::from_utf8_lossy(&done.stdout).trim() {
            "" => return Ok(()),
            next => url = next.to_owned(),
        }
    }
    Err(io(format!("{url} redirects too often")))
}

/// The address and sha256 a release list gives for `file`.
fn listed(list: &str, file: &str) -> Option<(String, String)> {
    let list: Value = serde_json::from_str(list).ok()?;
    let entry = list["artifacts"]
        .as_array()?
        .iter()
        .find(|a| a["filename"] == file)?;
    let said = |key: &str| entry[key].as_str().map(str::to_owned);
    Some((said("downloadUrl")?, said("sha256")?))
}

/// Downloads `source`'s file into `dir`, saying how far it is, and gives where it is. An archive is the one the
/// release list at the source's address names, and must be what the list says it is.
pub fn fetch(source: &RexSource, dir: &Path, progress: &dyn Fn(u8)) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let its_own = source.how == RexHow::Archive;
    let (url, name, sha256) = match its_own {
        false => {
            let name = source.url.rsplit('/').next().unwrap_or_default();
            (source.url.clone(), name, None)
        }
        true => {
            let list = dir.join("releases.json");
            get(&source.url, &list, true, &|_| {})?;
            let (url, sha256) = listed(&std::fs::read_to_string(list)?, &source.file)
                .ok_or_else(|| io(format!("the release list has no {}", source.file)))?;
            (url, source.file.as_str(), Some(sha256))
        }
    };
    if !scute_config::tool_name_ok(name) {
        return Err(io(format!("{url} ends in no file name")));
    }
    let to = dir.join(name);
    get(&url, &to, its_own, progress)?;
    if let Some(sha256) = sha256 {
        check_hash(&to, &sha256, &url)
            .map_err(|_| io(format!("{name} is not the file the release list names")))?;
    }
    Ok(to)
}

/// Runs `program` to its end; a failure carries its last line.
fn must(program: &mut Command, wait: Duration) -> std::io::Result<Vec<u8>> {
    let (done, printed, said) = run_timed(program, wait)?;
    if done.success() {
        return Ok(printed);
    }
    let said = [printed, said].concat();
    let said = String::from_utf8_lossy(&said);
    let why = said.lines().rev().map(str::trim).find(|l| !l.is_empty());
    let why = why.map_or_else(|| done.to_string(), |l| l.chars().take(300).collect());
    Err(io(why))
}

/// The files to take from an archive with these entries: `rex` and its helpers at the top. An entry that would land
/// outside the folder it is unpacked in, or a name listed twice, refuses the whole archive.
fn members(listing: &str) -> std::io::Result<Vec<&str>> {
    let mut take = Vec::new();
    for entry in listing.lines() {
        let inside = Path::new(entry)
            .components()
            .all(|c| matches!(c, Component::Normal(_) | Component::CurDir));
        if !inside || entry.contains('\\') {
            return Err(io(format!(
                "the archive has a path that leads outside: {entry}"
            )));
        }
        if entry == PROGRAM || (entry.starts_with(HELPER) && scute_config::tool_name_ok(entry)) {
            if take.contains(&entry) {
                return Err(io(format!("the archive has {entry} twice")));
            }
            take.push(entry);
        }
    }
    // `rex` goes on last, so that it never starts beside missing helpers.
    take.sort_by_key(|name| *name == PROGRAM);
    match take.last() {
        Some(&PROGRAM) => Ok(take),
        _ => Err(io("the archive has no rex")),
    }
}

/// Unpacks `archive` into a new empty folder beside it and puts its programs in `bin`, each by a rename.
fn unpack(archive: &Path, bin: &Path) -> std::io::Result<()> {
    let listing = must(
        scute_config::helper("unzip").arg("-Z1").arg(archive),
        ASK_WAIT,
    )?;
    let listing = String::from_utf8_lossy(&listing);
    let take = members(&listing)?;
    let staged = archive.with_extension("unpacked");
    super::gone(std::fs::remove_dir_all(&staged))?;
    std::fs::create_dir(&staged)?;
    let mut unzip = scute_config::helper("unzip");
    unzip
        .arg("-q")
        .arg(archive)
        .args(&take)
        .arg("-d")
        .arg(&staged);
    must(&mut unzip, ASK_WAIT)?;
    for name in &take {
        if !std::fs::symlink_metadata(staged.join(name))?.is_file() {
            return Err(io(format!("{name} in the archive is not a plain file")));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::Permissions::from_mode(0o755);
            std::fs::set_permissions(staged.join(name), mode)?;
        }
    }
    // Asked before anything is installed: a system that won't run it says so here.
    ask_version(&staged.join(PROGRAM)).map_err(|e| {
        let who = if cfg!(target_os = "macos") {
            "macOS"
        } else {
            "this computer"
        };
        io(format!("{who} would not run the downloaded rex ({e})"))
    })?;
    std::fs::create_dir_all(bin)?;
    for name in &take {
        let fresh = bin.join(format!(".{name}.new"));
        std::fs::copy(staged.join(name), &fresh)?;
        std::fs::rename(&fresh, bin.join(name))?;
    }
    #[cfg(unix)]
    {
        super::gone(std::fs::remove_file(bin.join(OPENER)))?;
        std::os::unix::fs::symlink(PROGRAM, bin.join(OPENER))?;
    }
    std::fs::remove_dir_all(&staged)
}

/// Puts the fetched file on, the source's way, and records what that added to `~/.local/bin` or wrote over there.
pub fn install(source: &RexSource, file: &Path, data: &Path) -> std::io::Result<()> {
    let bin = home_dir().ok_or_else(|| io("no home folder"))?.join(BIN);
    let before = rex_files(&bin);
    let mine: Vec<String> = recorded(data, &bin).collect();
    let done = match source.how {
        RexHow::Script => {
            let mut sh = Command::new("sh");
            sh.arg(file).args(&source.args);
            must(&mut sh, INSTALL_WAIT).map(drop)
        }
        RexHow::Archive => unpack(file, &bin),
        // The system's installer has it from here.
        RexHow::Open => Ok(()),
    };
    // Recorded whatever the end was: a run that failed halfway can still be taken out.
    let record: String = rex_files(&bin)
        .into_iter()
        .filter(|f| !before.contains(f) || mine.contains(&f.0))
        .map(|(name, stamp)| format!("{name} {stamp}\n"))
        .collect();
    scute_config::store::write_atomic(&data.join(RECORD), record.as_bytes())?;
    done
}

/// Whether `rex` has the command `args` name, asked as Rex's script asks.
fn has(rex: &Path, args: &[String]) -> bool {
    !args.is_empty() && must(scute_config::helper(rex).args(args).arg("--help"), ASK_WAIT).is_ok()
}

/// Runs one of the server's own commands where this `rex` has it. It can be refused (no systemd, a system it
/// doesn't do this on), which is logged: the server is started by hand all the same.
pub fn server(rex: &Path, args: &[String]) {
    if has(rex, args)
        && let Err(e) = must(scute_config::helper(rex).args(args), ASK_WAIT)
    {
        log::warn!("rex {}: {e}", args.join(" "));
    }
}

/// Takes out what Scute put in `~/.local/bin`, the server's start at boot first. Anything else stays.
pub fn remove(source: &RexSource, data: &Path) -> std::io::Result<()> {
    let bin = home_dir().ok_or_else(|| io("no home folder"))?.join(BIN);
    let mine: Vec<String> = recorded(data, &bin).collect();
    if mine.iter().any(|name| name == PROGRAM) {
        server(&bin.join(PROGRAM), &source.unboot);
    }
    for name in mine {
        std::fs::remove_file(bin.join(name))?;
    }
    super::gone(std::fs::remove_file(data.join(RECORD)))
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
    fn only_these_addresses_are_fetched() {
        // address, from any https site, from the maker alone
        let rows = [
            ("https://blob.superlogical.com/a", true, true),
            ("https://superlogical.com:443/a", true, true),
            ("http://127.0.0.1:8/a", true, true),
            ("http://localhost/a", true, true),
            ("https://example.com/a", true, false),
            ("https://superlogical.com.example.com/a", true, false),
            ("https://evilsuperlogical.com/a", true, false),
            ("https://superlogical.com@example.com/a", false, false),
            ("https://example.com\\@superlogical.com/a", false, false),
            ("http://blob.superlogical.com/a", false, false),
            ("http://127.0.0.1.example.com/a", false, false),
            ("file:///etc/passwd", false, false),
        ];
        for (url, any, makers) in rows {
            assert_eq!(allowed(url, false), any, "{url}");
            assert_eq!(allowed(url, true), makers, "{url}");
        }
    }

    #[test]
    fn what_an_archive_gives() {
        // name, the entries, what is taken (none: refused)
        let rows: &[(&str, &str, Option<&[&str]>)] = &[
            (
                "rex goes last",
                "rex\nrex-net-ts\nLICENSE\nshare/x\n",
                Some(&["rex-net-ts", "rex"]),
            ),
            ("no rex", "rex-net-ts\n", None),
            ("rex only deeper", "bin/rex\n", None),
            ("climbs out", "rex\n../x\n", None),
            ("climbs out later", "rex\na/../../x\n", None),
            ("absolute", "rex\n/etc/x\n", None),
            ("backslashes", "rex\n..\\x\n", None),
            ("twice", "rex\nrex\n", None),
        ];
        for (name, listing, want) in rows {
            let got = members(listing).ok();
            assert_eq!(got.as_deref(), *want, "{name}");
        }
    }

    #[test]
    fn every_system_has_its_source_from_superlogical() {
        let design = scute_config::Design::defaults().expect("design");
        for os in ["linux", "macos", "windows"] {
            let url = &design.shell.rex.sources[os].url;
            let ours = url.starts_with("https://") && allowed(url, true);
            assert!(ours, "{url}");
        }
    }
}
