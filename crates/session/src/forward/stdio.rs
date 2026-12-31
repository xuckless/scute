//! Windows' ssh forwards no socket of ours, and a port of ours would be open to every user and web page of the PC. So each
//! connection is an `ssh -W` of its own, whose input and output are that connection: nothing listens here.

use super::{NOTICE, ssh};
use crate::Error;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// What an address of ours starts with; the host and the socket there follow, as in `ssh://me@box/run/rex.sock`.
const SCHEME: &str = "ssh://";

/// The address `through` reads.
pub fn carry(host: &str, remote: &str, _wait_ms: u64) -> Result<PathBuf, Error> {
    Ok(PathBuf::from(format!("{SCHEME}{host}{remote}")))
}

/// The ssh that is a connection to `address`, when it is one of `carry`'s.
pub(crate) fn through(address: &Path) -> Option<Command> {
    let way = address.to_str()?.strip_prefix(SCHEME)?;
    let (host, remote) = way.split_at(way.find('/')?);
    let mut args = NOTICE.to_vec();
    args.extend(["-W", remote, "--", host]);
    let mut cmd = ssh(&args);
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    Some(cmd)
}

/// Every connection starts its own ssh, so there is none to start again,
pub(crate) fn revive(_: &Path) {}

/// nor to end.
pub fn end_forwards() {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_is_read_back() {
        let at = carry("me@box", "/run/a b/server.sock", 0).expect("an address");
        let ssh = through(&at).expect("a way");
        let args: Vec<_> = ssh.get_args().filter_map(|a| a.to_str()).collect();
        assert!(args.ends_with(&["-W", "/run/a b/server.sock", "--", "me@box"]));
        assert!(through(Path::new(r"\\.\pipe\rex-S-1")).is_none());
    }
}
