//! What a shown thing needs brought here first, off the window's thread: a file on the Rex host it ran on, or a
//! picture at an address (GPUI loads none itself), with the system's curl, as the kit and the updates download.

use super::svg::MOST_BYTES;
use super::{Source, source};
use parallax::gpui::BackgroundExecutor;
use scute_config::{Allow, Trust, host_of};
use scute_session::Remote;
use std::io::Read as _;
use std::process::{Command, Stdio};

/// What a picture that can't be had says, by how curl ended; any other end says `UNLOADED`.
const SAID: &[(i32, &str)] = &[(28, "This picture took too long to come"), (63, TOO_BIG)];
const TOO_BIG: &str = "This picture is too big to show";
const UNLOADED: &str = "Can't load this picture";
/// The most a picture may be moved on before it is given up.
const HOPS: usize = 5;
/// The most seconds one address may take.
const SECONDS: &str = "60";

/// Where it is brought from.
pub enum From {
    Host(Remote),
    /// An address, with the trust rules that each address it moves to is held by.
    Web(Trust),
}

impl From {
    /// Its bytes, at most `limit` of them, or why not.
    pub async fn bytes(
        self,
        src: &str,
        limit: u64,
        aside: &BackgroundExecutor,
    ) -> Result<Vec<u8>, String> {
        match self {
            From::Host(remote) => (remote.download(src, limit).await).map_err(|e| format!("{e:?}")),
            // A picture is also held to what one read from a file may be.
            From::Web(trust) => {
                let (src, limit) = (src.to_owned(), limit.min(MOST_BYTES));
                aside
                    .spawn(async move { picture(&src, &trust, limit) })
                    .await
            }
        }
    }
}

/// The picture at `url`. One that moved to another host is followed only where that host's rule shows it unasked.
fn picture(url: &str, trust: &Trust, limit: u64) -> Result<Vec<u8>, String> {
    let mut at = url.to_owned();
    for _ in 0..HOPS {
        let (bytes, moved) = get(&at, limit)?;
        if moved.is_empty() {
            return Ok(bytes);
        }
        let host = (source(&moved) == Source::Url)
            .then(|| host_of(&moved))
            .flatten()
            .ok_or(UNLOADED)?;
        if host_of(url).as_ref() != Some(&host)
            && trust.rules_for(&host).remote_images != Allow::Show
        {
            return Err(format!("Moved to {host}, which trust rules hold back"));
        }
        at = moved;
    }
    Err(UNLOADED.into())
}

/// One address: what it sent, and where it says the picture is now (empty: here).
fn get(url: &str, limit: u64) -> Result<(Vec<u8>, String), String> {
    let failed = |e: std::io::Error| {
        log::warn!("picture: {e}");
        UNLOADED.to_owned()
    };
    // `-q` first: no `.curlrc`. `-g`: the address as it is, brackets and braces too.
    let mut curl = Command::new("curl")
        .args(["-q", "-sg", "--fail", "--proto", "=http,https"])
        .args(["--max-time", SECONDS, "--max-filesize", &limit.to_string()])
        .args(["-w", "%{stderr}%{redirect_url}", "--", url])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(failed)?;
    let mut bytes = Vec::new();
    if let Some(out) = curl.stdout.take() {
        // An older curl holds only a size it was told to the limit: what comes is counted here too.
        out.take(limit.saturating_add(1))
            .read_to_end(&mut bytes)
            .map_err(failed)?;
    }
    if bytes.len() as u64 > limit {
        let _ = curl.kill();
        let _ = curl.wait();
        return Err(TOO_BIG.into());
    }
    let done = curl.wait_with_output().map_err(failed)?;
    match done.status.code() {
        Some(0) => Ok((bytes, String::from_utf8_lossy(&done.stderr).into_owned())),
        code => {
            log::warn!("picture: curl ended with {code:?} for {url}");
            let said = SAID.iter().find(|(n, _)| Some(*n) == code);
            Err(said.map_or(UNLOADED, |(_, words)| words).into())
        }
    }
}
