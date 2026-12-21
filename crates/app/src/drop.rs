//! Files dropped on a pane, copied or moved into its folder. Nothing there is ever written over: a taken name gets a
//! number, as a file manager gives it.

use std::io::{Error, ErrorKind, Result};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Put {
    Copy,
    Move,
}

/// The menu at the pointer after a drop: (label, icon, what it does).
pub const ROWS: &[(&str, &str, Put)] = &[
    ("Copy here", "copy", Put::Copy),
    ("Move here", "", Put::Move),
];

/// The folder `path` on `host` when it is one on this computer. Reads the disk: never on the window's thread.
pub fn here(host: &str, path: PathBuf) -> Option<PathBuf> {
    let short = |h: &str| h.split('.').next().unwrap_or_default().to_lowercase();
    let ours = short(&gethostname::gethostname().to_string_lossy());
    let local = ["", "localhost", &ours].contains(&short(host).as_str());
    (local && path.is_dir()).then_some(path)
}

/// Puts `from` into the folder `into`; stops at the first that can't be.
pub fn put(how: Put, from: &[PathBuf], into: &Path) -> Result<()> {
    let into = into.canonicalize()?;
    for path in from {
        let name = Path::new(path.file_name().ok_or(ErrorKind::InvalidInput)?);
        // The folder it is in by its real path; the thing itself may be a link, which goes as the link it is.
        let real = path.parent().unwrap_or(path).canonicalize()?.join(name);
        if into.starts_with(&real) {
            return Err(Error::other(format!(
                "{} can't go into itself",
                real.display()
            )));
        }
        match how {
            Put::Move if real.parent() == Some(&into) => {}
            Put::Move => {
                let to = free(&into, name);
                match std::fs::rename(&real, &to) {
                    // Another disk: a whole copy first, and only then is the one there let go.
                    Err(e) if e.kind() == ErrorKind::CrossesDevices => {
                        copy_whole(&real, &to)?;
                        remove(&real)?
                    }
                    done => done?,
                }
            }
            Put::Copy => copy_whole(&real, &free(&into, name))?,
        }
    }
    Ok(())
}

/// `name` in `into`, or with the first number nothing there has: `a.txt`, `a 2.txt`...
fn free(into: &Path, name: &Path) -> PathBuf {
    let word = |s: Option<&std::ffi::OsStr>| s.unwrap_or_default().to_string_lossy().into_owned();
    let (stem, end) = (word(name.file_stem()), word(name.extension()));
    let dot = if end.is_empty() { "" } else { "." };
    std::iter::once(into.join(name))
        .chain((2..).map(|n: u32| into.join(format!("{stem} {n}{dot}{end}"))))
        // A link to nothing takes its name too.
        .find(|p| p.symlink_metadata().is_err())
        .unwrap_or_else(|| into.join(name))
}

/// Copies `from` to `to`, which isn't there yet; a copy that fails half way is taken away again.
fn copy_whole(from: &Path, to: &Path) -> Result<()> {
    copy(from, to).inspect_err(|_| {
        let _ = remove(to);
    })
}

fn copy(from: &Path, to: &Path) -> Result<()> {
    let kind = from.symlink_metadata()?.file_type();
    #[cfg(unix)]
    if kind.is_symlink() {
        return std::os::unix::fs::symlink(std::fs::read_link(from)?, to);
    }
    if kind.is_dir() {
        std::fs::create_dir(to)?;
        for entry in std::fs::read_dir(from)? {
            let entry = entry?;
            copy(&entry.path(), &to.join(entry.file_name()))?;
        }
        return Ok(());
    }
    // A pipe or a device would hold the copy for ever.
    if !from.metadata()?.is_file() {
        return Err(Error::other(format!("{} is not a file", from.display())));
    }
    std::fs::copy(from, to).map(drop)
}

fn remove(path: &Path) -> Result<()> {
    match path.symlink_metadata()?.is_dir() {
        true => std::fs::remove_dir_all(path),
        false => std::fs::remove_file(path),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every file under `dir`, with what it holds.
    fn listed(dir: &Path, under: &str) -> Vec<String> {
        let mut all: Vec<String> = (std::fs::read_dir(dir).unwrap())
            .map(|e| e.unwrap())
            .flat_map(|e| {
                let name = format!("{under}{}", e.file_name().to_string_lossy());
                match e.path().is_dir() {
                    true => listed(&e.path(), &format!("{name}/")),
                    false => vec![format!(
                        "{name}={}",
                        std::fs::read_to_string(e.path()).unwrap()
                    )],
                }
            })
            .collect();
        all.sort();
        all
    }

    #[test]
    fn dropped_files_land_and_nothing_is_written_over() {
        let root = std::env::temp_dir().join(format!("scute-drop-{}", std::process::id()));
        // name, how, what is dropped, into, whether it works, what is there after
        #[rustfmt::skip]
        let rows: &[(&str, Put, &[&str], &str, bool, &[&str])] = &[
            ("copy", Put::Copy, &["b.txt"], "to", true, &["a.txt=1", "b.txt=2", "in/c=3", "to/a.txt=0", "to/b.txt=2"]),
            ("copy, name taken", Put::Copy, &["a.txt"], "to", true, &["a.txt=1", "b.txt=2", "in/c=3", "to/a 2.txt=1", "to/a.txt=0"]),
            ("move", Put::Move, &["b.txt"], "to", true, &["a.txt=1", "in/c=3", "to/a.txt=0", "to/b.txt=2"]),
            ("move, name taken", Put::Move, &["a.txt"], "to", true, &["b.txt=2", "in/c=3", "to/a 2.txt=1", "to/a.txt=0"]),
            ("move where it is", Put::Move, &["a.txt"], ".", true, &["a.txt=1", "b.txt=2", "in/c=3", "to/a.txt=0"]),
            ("copy where it is", Put::Copy, &["b.txt"], ".", true, &["a.txt=1", "b 2.txt=2", "b.txt=2", "in/c=3", "to/a.txt=0"]),
            ("a folder and a file", Put::Move, &["in", "b.txt"], "to", true, &["a.txt=1", "to/a.txt=0", "to/b.txt=2", "to/in/c=3"]),
            ("a folder into itself", Put::Copy, &["in"], "in", false, &["a.txt=1", "b.txt=2", "in/c=3", "to/a.txt=0"]),
            ("nothing there", Put::Move, &["gone"], "to", false, &["a.txt=1", "b.txt=2", "in/c=3", "to/a.txt=0"]),
        ];
        for (name, how, from, into, works, after) in rows {
            let _ = std::fs::remove_dir_all(&root);
            for (file, text) in [
                ("a.txt", "1"),
                ("b.txt", "2"),
                ("in/c", "3"),
                ("to/a.txt", "0"),
            ] {
                let path = root.join(file);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(path, text).unwrap();
            }
            let from: Vec<PathBuf> = from.iter().map(|f| root.join(f)).collect();
            assert_eq!(put(*how, &from, &root.join(into)).is_ok(), *works, "{name}");
            assert_eq!(listed(&root, ""), *after, "{name}");
        }
        std::fs::remove_dir_all(&root).unwrap();
    }
}
