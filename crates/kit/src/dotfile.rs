//! "Add to my shell": the one place Scute writes in a person's own shell file, only on their press, and only between
//! two marker lines that it can take out again.

use super::Kit;
use scute_config::store::write_atomic;
use std::path::{Path, PathBuf};

const BEGIN: &str = "# >>> scute >>>";
const END: &str = "# <<< scute <<<";
/// What makes a line of the person's own already do this.
const THEIRS: [&str; 2] = ["scee --init", "scute/shell/"];

/// Each shell we can add to: (it, the variable naming its folder, that folder under home without it, the file in it,
/// the line). Nushell is not here: its `source` takes no command's output.
const RC: &[(Kit, &str, &str, &str, &str)] = &[
    (
        Kit::Zsh,
        "ZDOTDIR",
        "",
        ".zshrc",
        r#"eval "$(scee --init zsh)""#,
    ),
    // Bash has no such variable.
    (
        Kit::Bash,
        "",
        "",
        ".bashrc",
        r#"eval "$(scee --init bash)""#,
    ),
    (
        Kit::Fish,
        "XDG_CONFIG_HOME",
        ".config",
        "fish/config.fish",
        "scee --init fish | source",
    ),
];

/// A shell's startup file and the line that would go in it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Startup {
    pub kit: Kit,
    pub file: PathBuf,
    pub line: &'static str,
}

/// Whether a startup file has the line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Line {
    Absent,
    /// Our block, as we wrote it: ours to take out.
    Ours,
    /// The person's own words for it, or our block changed by them: never touched.
    Theirs,
}

/// The startup files worth offering: the login shell's, and any other that is there already.
pub fn startups(env: &dyn Fn(&str) -> Option<String>) -> Vec<Startup> {
    let Some(home) = env("HOME").filter(|h| !h.is_empty()).map(PathBuf::from) else {
        return Vec::new();
    };
    let shell = env("SHELL").unwrap_or_default();
    let shell = Path::new(&shell).file_name().and_then(|n| n.to_str());
    RC.iter()
        .map(|(kit, var, under, file, line)| {
            let dir = env(var)
                .filter(|d| !d.is_empty())
                .map_or_else(|| home.join(under), PathBuf::from);
            Startup {
                kit: *kit,
                file: dir.join(file),
                line,
            }
        })
        .filter(|s| shell == Some(s.kit.id()) || s.file.exists())
        .collect()
}

/// The file's bytes; a file that isn't there yet is empty.
fn read(file: &Path) -> std::io::Result<Vec<u8>> {
    std::fs::read(file).or_else(|e| match e.kind() {
        std::io::ErrorKind::NotFound => Ok(Vec::new()),
        _ => Err(e),
    })
}

/// The file's own line ending, and our block in it.
fn block(text: &[u8], line: &str) -> (&'static str, Vec<u8>) {
    let eol = match text.windows(2).any(|w| w == b"\r\n") {
        true => "\r\n",
        false => "\n",
    };
    (eol, [BEGIN, line, END].join(eol).into_bytes())
}

/// Where our block starts: whole lines, exactly as written.
fn ours(text: &[u8], eol: &str, block: &[u8]) -> Option<usize> {
    (0..text.len()).find(|&at| {
        let rest = &text[at + text[at..].len().min(block.len())..];
        (at == 0 || text[at - 1] == b'\n')
            && text[at..].starts_with(block)
            && (rest.is_empty() || rest.starts_with(eol.as_bytes()))
    })
}

/// What `text` says about `line`.
pub fn line_in(text: &[u8], line: &str) -> Line {
    let (eol, block) = block(text, line);
    let theirs = String::from_utf8_lossy(text).lines().any(|l| {
        let l = l.trim_start();
        !l.starts_with('#') && THEIRS.iter().any(|t| l.contains(t))
    });
    match (ours(text, eol, &block), theirs) {
        (Some(_), _) => Line::Ours,
        (None, true) => Line::Theirs,
        (None, false) => Line::Absent,
    }
}

/// `text` with our block at its end. A file that ends mid-line stays one that does, so that taking the block out
/// gives back the same bytes.
pub fn with_line(text: &[u8], line: &str) -> Vec<u8> {
    let (eol, block) = block(text, line);
    let ended = text.is_empty() || text.ends_with(b"\n");
    let (before, after) = match ended {
        true => ("", eol),
        false => (eol, ""),
    };
    [text, before.as_bytes(), &block, after.as_bytes()].concat()
}

/// `text` without our block; as it is when the block isn't there.
pub fn without_line(text: &[u8], line: &str) -> Vec<u8> {
    let (eol, block) = block(text, line);
    let Some(mut from) = ours(text, eol, &block) else {
        return text.to_vec();
    };
    let mut to = from + block.len();
    if text[to..].starts_with(eol.as_bytes()) {
        to += eol.len();
    } else if text[..from].ends_with(eol.as_bytes()) {
        from -= eol.len();
    }
    [&text[..from], &text[to..]].concat()
}

impl Startup {
    pub fn state(&self) -> std::io::Result<Line> {
        Ok(line_in(&read(&self.file)?, self.line))
    }

    /// Puts the block in, once: a file that has the line already, ours or theirs, stays as it is.
    pub fn add(&self) -> std::io::Result<()> {
        let text = read(&self.file)?;
        match line_in(&text, self.line) {
            Line::Absent => self.write(&with_line(&text, self.line)),
            Line::Ours | Line::Theirs => Ok(()),
        }
    }

    /// Takes our block out and nothing else.
    pub fn remove(&self) -> std::io::Result<()> {
        let text = read(&self.file)?;
        match line_in(&text, self.line) {
            Line::Ours => self.write(&without_line(&text, self.line)),
            Line::Absent | Line::Theirs => Ok(()),
        }
    }

    /// Through a temporary file beside it and a rename; a link stays a link and the mode stays. A file with another
    /// hard link would be cut off from it by the rename, so it is left alone.
    fn write(&self, text: &[u8]) -> std::io::Result<()> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt as _;
            if std::fs::metadata(&self.file).is_ok_and(|m| m.nlink() > 1) {
                return Err(super::io(format!(
                    "{} has a second hard link; add the line by hand",
                    self.file.display()
                )));
            }
        }
        write_atomic(&self.file, text)
    }
}
