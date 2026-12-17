//! The command line: `seesaw [folder]`, `seesaw -e command...`, `--version`, `--help`. `main.rs` parses it once and
//! leaves the result in [`LAUNCH`]; the window reads it with [`launch`] when it opens the first pane.

use std::path::PathBuf;
use std::sync::Mutex;

/// What the first pane should start with.
#[derive(Debug, Default, PartialEq, Eq, Clone)]
pub struct Launch {
    /// The folder the first shell starts in (`seesaw ~/Dev`).
    pub folder: Option<PathBuf>,
    /// A program and its words to run instead of the shell (`seesaw -e htop`); empty for the shell.
    pub command: Vec<String>,
}

/// What `main` does with the command line.
#[derive(Debug, PartialEq, Eq)]
pub enum Parsed {
    Run(Launch),
    Version,
    Help,
}

/// The words after the program name, as the person typed them. `Err` is a one-line complaint.
pub fn parse<I: IntoIterator<Item = String>>(words: I) -> Result<Parsed, String> {
    let mut launch = Launch::default();
    let mut words = words.into_iter();
    while let Some(word) = words.next() {
        match word.as_str() {
            "-V" | "--version" => return Ok(Parsed::Version),
            "-h" | "--help" => return Ok(Parsed::Help),
            "-e" | "--command" => {
                launch.command = words.by_ref().collect();
                if launch.command.is_empty() {
                    return Err(format!("{word} needs a program to run"));
                }
            }
            "--" => {
                launch.folder = launch.folder.or(words.next().map(PathBuf::from));
            }
            w if w.starts_with('-') => return Err(format!("I don't know the option {w}")),
            _ if launch.folder.is_some() => {
                return Err(format!("one folder at a time, not {word}"));
            }
            _ => launch.folder = Some(PathBuf::from(word)),
        }
    }
    Ok(Parsed::Run(launch))
}

/// The usage text for `--help`.
pub const HELP: &str = "\
seesaw [folder]
seesaw -e program [words...]

A terminal for more than text.

  folder         start the first shell in this folder
  -e program     run this program in the first pane instead of the shell
  -V, --version  print the version
  -h, --help     print this text

Settings live in the config folder (see README). Logs are in the state folder, seesaw.log.";

/// Set once by `main`, before the window opens.
pub static LAUNCH: Mutex<Launch> = Mutex::new(Launch {
    folder: None,
    command: Vec::new(),
});

/// Takes the command line's launch: the first window's, plain for every one after it (and for the twin, tests).
pub fn launch() -> Launch {
    LAUNCH
        .lock()
        .map(|mut l| std::mem::take(&mut *l))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(words: &[&str]) -> Result<Parsed, String> {
        parse(words.iter().map(|w| w.to_string()))
    }

    fn launch_of(folder: Option<&str>, command: &[&str]) -> Result<Parsed, String> {
        Ok(Parsed::Run(Launch {
            folder: folder.map(PathBuf::from),
            command: command.iter().map(|w| w.to_string()).collect(),
        }))
    }

    #[test]
    fn command_lines() {
        let table: [(&[&str], Result<Parsed, String>); 11] = [
            (&[], launch_of(None, &[])),
            (&["~/Dev"], launch_of(Some("~/Dev"), &[])),
            (&["-e", "htop"], launch_of(None, &["htop"])),
            (
                &["/tmp", "-e", "ls", "-la"],
                launch_of(Some("/tmp"), &["ls", "-la"]),
            ),
            (&["-e", "-h"], launch_of(None, &["-h"])),
            (&["--", "-odd"], launch_of(Some("-odd"), &[])),
            (&["--version"], Ok(Parsed::Version)),
            (&["x", "-h"], Ok(Parsed::Help)),
            (&["-e"], Err("-e needs a program to run".into())),
            (&["--nope"], Err("I don't know the option --nope".into())),
            (&["a", "b"], Err("one folder at a time, not b".into())),
        ];
        for (words, want) in table {
            assert_eq!(run(words), want, "{words:?}");
        }
    }
}
