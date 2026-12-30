//! The machines a person already reaches over ssh: the names in `~/.ssh/config`, read as ssh reads them.

use std::path::{Path, PathBuf};

/// How deep `Include` goes, as in ssh itself.
const DEPTH: usize = 16;

/// The names of `~/.ssh/config`, in its order. Reads files: not for a window's thread.
pub fn saved_hosts() -> Vec<String> {
    let Some(dir) = scute_config::store::home_dir().map(|h| h.join(".ssh")) else {
        return Vec::new();
    };
    let mut seen = std::collections::HashSet::new();
    let mut all = file(&dir.join("config"), &dir, DEPTH);
    all.retain(|h| seen.insert(h.clone()));
    all
}

fn file(path: &Path, dir: &Path, depth: usize) -> Vec<String> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    names(&text, |pattern| match depth {
        0 => Vec::new(),
        _ => (included(pattern, dir).iter())
            .flat_map(|p| file(p, dir, depth - 1))
            .collect(),
    })
}

/// The files `pattern` means: under `dir` unless it says where, with one `*` in the file's name.
fn included(pattern: &str, dir: &Path) -> Vec<PathBuf> {
    let path = match pattern.strip_prefix("~/") {
        Some(rest) => dir.with_file_name(rest),
        None => dir.join(pattern),
    };
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let Some((start, end)) = name.split_once('*') else {
        return vec![path];
    };
    let inside = path.parent().and_then(|p| std::fs::read_dir(p).ok());
    let mut found: Vec<PathBuf> = (inside.into_iter().flatten().flatten())
        .filter(|f| {
            let n = f.file_name().to_string_lossy().into_owned();
            n.len() >= start.len() + end.len() && n.starts_with(start) && n.ends_with(end)
        })
        .map(|f| f.path())
        .collect();
    found.sort();
    found
}

/// The names `Host` lines give, without patterns, and without those logged in to as `git`: a forge has no shell.
fn names(text: &str, mut include: impl FnMut(&str) -> Vec<String>) -> Vec<String> {
    let mut all: Vec<String> = Vec::new();
    // Where the names of the block being read start.
    let mut block = 0;
    for line in text.lines().map(str::trim).filter(|l| !l.starts_with('#')) {
        let (key, rest) = line
            .split_once(|c: char| c.is_whitespace() || c == '=')
            .unwrap_or((line, ""));
        let mut words = (rest.trim_start_matches(|c: char| c.is_whitespace() || c == '='))
            .split_whitespace()
            .map(|w| w.trim_matches('"'));
        match key.to_ascii_lowercase().as_str() {
            "host" => {
                block = all.len();
                all.extend(
                    words
                        .filter(|w| !w.contains(['*', '?', '!']) && !w.starts_with('-'))
                        .map(str::to_owned),
                );
            }
            "include" => {
                all.extend(words.flat_map(&mut include));
                block = all.len();
            }
            "match" => block = all.len(),
            "user" if words.next() == Some("git") => all.truncate(block),
            _ => {}
        }
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_config_gives_its_names() {
        // (what, the config, its names)
        let rows: &[(&str, &str, &[&str])] = &[
            ("one", "Host box\n  HostName 10.0.0.2\n", &["box"]),
            (
                "several on a line, any case, tabs",
                "\thost  a\tb",
                &["a", "b"],
            ),
            ("with an equals sign and quotes", "Host=\"box\"", &["box"]),
            (
                "patterns are no machines",
                "Host * !x web?\nHost ok *.lan",
                &["ok"],
            ),
            (
                "a forge is none",
                "Host github.com\n User git\nHost box\n User me",
                &["box"],
            ),
            ("commented out", "# Host old\nHost new", &["new"]),
            (
                "a match names none",
                "Host a\nMatch user git\n User git",
                &["a"],
            ),
            (
                "included in its place",
                "Host a\nInclude more\nHost b",
                &["a", "from more", "b"],
            ),
            (
                "nothing an option could hide in",
                "Host -oProxyCommand=x",
                &[],
            ),
        ];
        for (what, text, want) in rows {
            let got = names(text, |p| vec![format!("from {p}")]);
            assert_eq!(got, *want, "{what}");
        }
    }

    #[test]
    fn includes_are_found_beside_the_config() {
        let dir = std::env::temp_dir().join(format!("scute-ssh-{}/.ssh", std::process::id()));
        std::fs::create_dir_all(dir.join("conf.d")).expect("a folder to test in");
        for (name, text) in [
            (
                "config",
                "Include conf.d/*.conf ~/.ssh/work\nInclude config\nHost last",
            ),
            ("conf.d/a.conf", "Host first"),
            ("conf.d/a.bak", "Host never"),
            ("work", "Host work"),
        ] {
            std::fs::write(dir.join(name), text).expect("a config");
        }
        // One that includes itself ends, as deep as ssh goes.
        let got = file(&dir.join("config"), &dir, 1);
        let _ = std::fs::remove_dir_all(dir.with_file_name(""));
        assert_eq!(got, ["first", "work", "last", "last"]);
    }
}
