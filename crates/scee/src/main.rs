//! `scee <file, folder or url> [--as kind] [--flag value ...]`: ask Scute to show it here. Prints OSC 7337 and
//! leaves blank rows for it to sit in, so the text after it never runs underneath. What each kind takes, its
//! defaults and ranges are `commands.json` (with this computer's changes), the one table the app reads too. Tiny on purpose: it runs on
//! every host, GUI or not. Outside Scute (or in tmux, which keeps the sequence out) it prints the thing plainly.

mod above;
mod talk;

use scute_config::Command;
use scute_config::scee::{Kind, OPENS, Opens, Show, choose, flag_in};
use scute_config::store::{Store, config_dir, real_path};
use std::io::{IsTerminal, Write};
use std::path::Path;

/// Width over height of a film or page whose command names no `aspect`.
const FALLBACK_ASPECT: f32 = 16.0 / 9.0;
/// The most bytes read from a file to list or print: a huge file, or one long line, never swells `scee`.
const READ_LIMIT: u64 = 8 << 20;
/// What each kind is called when `scee` can't show it.
const WORDS: &[(Kind, &str)] = &[
    (Kind::Image, "a picture"),
    (Kind::Film, "a film"),
    (Kind::Audio, "a song"),
    (Kind::Web, "a web page"),
    (Kind::Pdf, "a document"),
    (Kind::Table, "a table"),
    (Kind::Plot, "a plot"),
    (Kind::Files, "a folder"),
    (Kind::Page, "a text"),
    (Kind::Diff, "a diff"),
];

/// A number flag's value from the command line, kept in its range, or its default. Non-finite
/// spellings (`NaN`, `inf` — `f64::parse` takes both) fall back like any unparseable value.
fn number(cmd: &Command, argv: &[String], flag: &str) -> Option<f64> {
    let f = cmd.flags.get(flag)?;
    let given = flag_in(argv, flag)
        .and_then(|v| v.parse::<f64>().ok())
        .filter(|v| v.is_finite());
    let v = given.or_else(|| f.default.as_ref().and_then(serde_json::Value::as_f64))?;
    Some(v.clamp(f.min.unwrap_or(f64::MIN), f.max.unwrap_or(f64::MAX)))
}

/// Writes all of `what` and flushes, or the run failed: a broken pipe must not pose as success.
fn emit(out: &mut impl Write, what: &[u8]) {
    if out.write_all(what).and_then(|_| out.flush()).is_err() {
        fail(1, "could not write my output");
    }
}

/// Rows to leave for it: pictures, films and pages keep `shape` (width ÷ height; `cell` is a cell's), lists their
/// `lines` up to the `rows` flag, a song the `rows` flag. An explicit `--rows` wins.
fn rows_for(
    kind: Kind,
    cols: u16,
    shape: f32,
    cell: f32,
    lines: usize,
    rows: Option<f64>,
    explicit: bool,
) -> u16 {
    let limit = rows.unwrap_or(16.0).max(1.0) as usize;
    let n = match (kind, explicit) {
        (_, true) | (Kind::Audio, _) => limit,
        (Kind::Table | Kind::Files, _) => (lines + 1).min(limit),
        (Kind::Page | Kind::Diff, _) => lines.min(limit),
        _ => (f32::from(cols) * cell / shape.max(0.01)).round() as usize,
    };
    n.clamp(1, usize::from(u16::MAX)) as u16
}

/// The terminal's columns and one cell's width ÷ height; what it doesn't say is no limit and the usual 1:2.
fn terminal() -> (u16, f32) {
    #[cfg(unix)]
    {
        // SAFETY: TIOCGWINSZ writes one winsize into the struct we pass; a failure leaves it zeroed.
        let mut ws: libc::winsize = unsafe { std::mem::zeroed() };
        let ok = unsafe { libc::ioctl(libc::STDOUT_FILENO, libc::TIOCGWINSZ, &mut ws) } == 0;
        if ok && ws.ws_col > 0 {
            let sized = ws.ws_row > 0 && ws.ws_xpixel > 0 && ws.ws_ypixel > 0;
            let cell = (f32::from(ws.ws_xpixel) / f32::from(ws.ws_col))
                / (f32::from(ws.ws_ypixel) / f32::from(ws.ws_row));
            return (ws.ws_col, if sized { cell } else { 0.5 });
        }
    }
    (u16::MAX, 0.5)
}

/// Signs of a terminal that shows what we send: (variable, the value it must have, or any). Scute sets the first and
/// the third in its own shells; a Rex session has the others, whether Scute or another Rex client is looking.
const IN_SCUTE: &[(&str, Option<&str>)] = &[
    ("SCUTE", None),
    ("REX_BLOCK", None),
    ("TERM_PROGRAM", Some("scute")),
    ("TERM_PROGRAM", Some("rex")),
];

/// `scee --init <shell>`: the one line to add to a shell's own startup file on a host where Scute doesn't start the
/// shell (ssh, Rex). It reads Scute's integration from where the app writes it, and only inside Scute (SCUTE, or
/// LC_TERMINAL, which ssh passes on by default) or Rex (REX_SERVER). Nushell's `source` needs the file at parse time,
/// so its line is unguarded: the file only switches on nushell's own marks. The `if` leaves a status of 0 outside
/// Scute, so a startup file that ends with the line doesn't greet the first prompt with a failure.
const INIT: &[(&str, &str)] = &[
    (
        "zsh",
        r#"if [[ ( -n $SCUTE$REX_SERVER || $LC_TERMINAL == Scute ) && -r ${XDG_DATA_HOME:-$HOME/.local/share}/scute/shell/zsh/scute.zsh ]]; then source ${XDG_DATA_HOME:-$HOME/.local/share}/scute/shell/zsh/scute.zsh; fi"#,
    ),
    (
        "bash",
        r#"if [[ ( -n $SCUTE$REX_SERVER || $LC_TERMINAL == Scute ) && -r ${XDG_DATA_HOME:-$HOME/.local/share}/scute/shell/bash/scute.bash ]]; then _scute_rc=1 source ${XDG_DATA_HOME:-$HOME/.local/share}/scute/shell/bash/scute.bash; fi"#,
    ),
    (
        "fish",
        r#"set -q SCUTE; or set -q REX_SERVER; or test "$LC_TERMINAL" = Scute; and set -l f (set -q XDG_DATA_HOME; and echo $XDG_DATA_HOME; or echo ~/.local/share)/scute/shell/fish/vendor_conf.d/scute.fish; and test -r $f; and source $f"#,
    ),
    (
        "nu",
        r#"source ($nu.data-dir | path dirname | path join scute shell nushell vendor autoload scute.nu)"#,
    ),
];

/// A name fit to print: a file's name may hold escape codes, which the terminal would obey.
fn inert(text: &str) -> String {
    text.replace(char::is_control, "?")
}

fn fail(code: i32, why: &str) -> ! {
    eprintln!("scee: {}", inert(why));
    std::process::exit(code)
}

/// What the plain words ask for: the first, or all of them where only together they name something here (a name with
/// spaces typed without quotes).
fn wanted(words: &[String]) -> Option<String> {
    let first = words.first()?;
    let whole = words.join(" ");
    let together = !Path::new(first).exists() && Path::new(&whole).exists();
    Some(if together { whole } else { first.clone() })
}

fn main() {
    // The bundled tables with this computer's changes over them, as the app reads them.
    let (store, _) = Store::load(config_dir())
        .unwrap_or_else(|e| fail(2, &format!("the bundled data is broken: {e}")));
    let commands = &store.design.commands;
    // Non-UTF-8 words (a file name with stray bytes) are a clean refusal, not std's panic.
    let argv: Vec<String> = std::env::args_os()
        .enumerate()
        .map(|(i, a)| match a.into_string() {
            Ok(s) => s,
            Err(a) if i == 0 => a.to_string_lossy().into_owned(),
            Err(_) => fail(2, "an argument is not UTF-8 text, so I can't show it"),
        })
        .collect();
    let mut out = std::io::stdout().lock();
    if argv.get(1).is_some_and(|w| w == "--init") {
        let shell = argv.get(2).map(String::as_str).unwrap_or_default();
        match INIT.iter().find(|(s, _)| *s == shell) {
            Some((_, line)) => emit(&mut out, format!("{line}\n").as_bytes()),
            None => {
                let known: Vec<_> = INIT.iter().map(|(s, _)| *s).collect();
                fail(2, &format!("--init takes one of {}", known.join(", ")))
            }
        }
        return;
    }
    let hosts = &store.design.ui.rex.hosts;
    if argv.get(1).is_some_and(|w| w == "--agents") {
        let only = argv.get(2).map(String::as_str);
        emit(&mut out, talk::list(only, hosts).as_bytes());
        return;
    }
    if argv.get(1).is_some_and(|w| w == "--tell") {
        match talk::tell(&argv, hosts) {
            Ok(answer) => emit(&mut out, answer.as_bytes()),
            Err(why) => fail(1, &why),
        }
        return;
    }
    if argv.get(1).is_some_and(|w| w == "-h" || w == "--help") {
        let mut text = String::from(
            "scee <file, folder or url> [--as kind] [--in split|line] [--flag value]\nShows it in a Scute terminal: in a split beside it, or in its text.\nscee --init <zsh|bash|fish|nu> prints the line that sets up a shell Scute did not start.\nscee --agents [machine] lists the agents running in Rex, here and on the machines Scute lists.\nscee --tell name[@machine] \"text\" [--with file] [--wait seconds] sends one a message and prints its answer.\n",
        );
        for c in commands
            .values()
            .filter(|c| !c.ends.is_empty() || c.aspect > 0.0)
        {
            let flags: Vec<String> = c.flags.keys().map(|f| format!("--{f}")).collect();
            text.push_str(&format!(
                "  --as {:<6} {}: {}\n",
                c.inlay,
                c.does,
                flags.join(" ")
            ));
        }
        emit(&mut out, text.as_bytes());
        return;
    }
    // The thing is the first word that isn't a flag or a flag's value; `--` ends flag parsing, so a
    // source whose name starts with dashes still shows.
    let mut plain = Vec::new();
    let mut words = argv.iter().skip(1);
    while let Some(w) = words.next() {
        match w.strip_prefix("--") {
            Some("") => {
                plain = words.next().cloned().into_iter().collect();
                break;
            }
            Some(f) if !f.contains('=') => {
                words.next();
            }
            Some(_) => {}
            None => {
                plain.push(w.clone());
            }
        }
    }
    let src = wanted(&plain).unwrap_or_else(|| fail(2, "what should I show? (scee --help)"));
    let local = !src.contains("://");
    let path = match local {
        true => real_path(Path::new(&src))
            .unwrap_or_else(|_| fail(1, &format!("no such file: {src}")))
            .into_os_string()
            .into_string()
            .unwrap_or_else(|_| fail(2, &format!("{src} leads to a name that is not UTF-8 text"))),
        false => src.clone(),
    };
    let is_dir = local && Path::new(&path).is_dir();
    // Asked before anything opens it: a FIFO or a device would block (or swell) the read forever.
    if local && !is_dir && !Path::new(&path).is_file() {
        fail(1, &format!("not a regular file: {src}"));
    }
    let (cmd, kind) = choose(commands, &path, is_dir, flag_in(&argv, "as"))
        .and_then(|c| Some((c, Kind::named(&c.inlay)?)))
        .unwrap_or_else(|| fail(2, &format!("I don't know how to show {src}")));
    for (name, f) in &cmd.flags {
        if let (Some(of), Some(v)) = (&f.of, flag_in(&argv, name))
            && !of.iter().any(|o| o == v)
        {
            fail(2, &format!("--{name} takes one of {}", of.join(", ")));
        }
    }
    // The `--rows` typed, apart from the command's default: the default sizes what Scute draws, never what is printed.
    let asked = flag_in(&argv, "rows")
        .and_then(|v| v.parse::<f64>().ok())
        .filter(|v| v.is_finite());
    // A picture, film or page names no `rows` flag, and still takes the one typed.
    let rows_given = number(cmd, &argv, "rows").or(asked);
    let in_scute = IN_SCUTE.iter().any(|(var, want)| {
        std::env::var(var).is_ok_and(|v| want.is_none_or(|w| v.eq_ignore_ascii_case(w)))
    });
    let in_tmux = std::env::var_os("TMUX").is_some();
    // Folders by name; texts as they are. `cap` bounds it: inside Scute only the count up to the rows
    // limit is ever used, outside the rows asked for (or all of it) are printed.
    let listing = |cap: Option<usize>| -> std::io::Result<Vec<String>> {
        match kind {
            Kind::Files => {
                let names = std::fs::read_dir(&path)?
                    .filter_map(Result::ok)
                    .map(|e| inert(&e.file_name().to_string_lossy()));
                let mut all: Vec<String> = names.collect();
                all.sort();
                all.truncate(cap.unwrap_or(usize::MAX));
                Ok(all)
            }
            _ => {
                use std::io::{BufRead as _, Read as _};
                let file = std::fs::File::open(&path)?;
                std::io::BufReader::new(file.take(READ_LIMIT))
                    .lines()
                    .take(cap.unwrap_or(usize::MAX))
                    .collect()
            }
        }
    };
    let textual = local
        && matches!(
            kind,
            Kind::Files | Kind::Table | Kind::Plot | Kind::Page | Kind::Diff
        );
    let cap = match in_scute && !in_tmux {
        true => Some(rows_given.map_or(16.0, |r| r.max(1.0)) as usize),
        false => asked.and(rows_given).map(|r| r.max(1.0) as usize),
    };
    let lines = match textual {
        true => listing(cap).unwrap_or_else(|e| fail(1, &format!("could not read {path}: {e}"))),
        false => Vec::new(),
    };
    if !in_scute || in_tmux {
        if in_tmux {
            eprintln!("scee: tmux keeps pictures out; run scee outside tmux");
        }
        let words = WORDS
            .iter()
            .find(|(k, _)| *k == kind)
            .map_or("", |(_, w)| w);
        let plain = match (textual, kind) {
            (true, Kind::Plot) | (false, _) => {
                format!(
                    "{}: {words}, open it in Scute to see it here\n",
                    inert(&path)
                )
            }
            _ => format!("{}\n", lines.join("\n")),
        };
        emit(&mut out, plain.as_bytes());
        return;
    }
    // Without `--cols` the app draws it `ui.json` `inlay.cols` wide, or as wide as the pane if that is less, so the
    // rows are counted for that width.
    let (wide, cell) = terminal();
    let cols = flag_in(&argv, "cols")
        .and_then(|_| number(cmd, &argv, "cols"))
        .map_or(store.design.ui.inlay.cols.min(wide), |c| c as u16);
    let aspect = match cmd.aspect > 0.0 {
        true => cmd.aspect,
        false => FALLBACK_ASPECT,
    };
    let shape = (kind == Kind::Image && local)
        .then(|| imagesize::size(&path).ok())
        .flatten()
        .map_or(aspect, |s| s.width as f32 / s.height.max(1) as f32);
    let rows = rows_for(
        kind,
        cols,
        shape,
        cell,
        lines.len(),
        rows_given,
        asked.is_some(),
    ) + if asked.is_some() { 0 } else { cmd.bar };
    // The command line's word, else the setting on this computer, else (a host without Scute) what Scute ships.
    let above = match std::io::stdout().is_terminal() {
        true => None,
        false => above::terminal(),
    };
    let opens = match flag_in(&argv, "in") {
        // An agent draws its terminal itself: blank rows printed there would tear it.
        _ if above.is_some() => Opens::Split,
        Some(said) => Opens::named(said).unwrap_or_else(|| {
            let known: Vec<_> = OPENS.iter().map(|(_, n)| *n).collect();
            fail(2, &format!("--in takes one of {}", known.join(", ")))
        }),
        None => store.design.ui.inlay.opens,
    };
    let show = Show {
        kind,
        src: path,
        opens,
        cols,
        rows,
        argv,
    };
    let reserve = match opens {
        Opens::Line => "\n".repeat(usize::from(rows)),
        Opens::Split => String::new(),
    };
    let ask = format!("\x1b]7337;{}\x07{reserve}", show.encode());
    match above {
        Some(mut tty) => {
            emit(&mut tty, ask.as_bytes());
            emit(&mut out, b"shown to the person, beside this terminal\n");
        }
        None => emit(&mut out, ask.as_bytes()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn a_name_with_spaces_needs_no_quotes() {
        let dir = std::env::temp_dir().join(format!("scee-wanted-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a folder");
        for name in ["my film.mp4", "a.png"] {
            std::fs::write(dir.join(name), "").expect("a file");
        }
        let at = |name: &str| dir.join(name).display().to_string();
        let film = at("my");
        // (the plain words, what is meant)
        let table = [
            (vec![], None),
            (
                vec![film.clone(), "film.mp4".into()],
                Some(at("my film.mp4")),
            ),
            // The first names something by itself.
            (vec![at("a.png"), "film.mp4".into()], Some(at("a.png"))),
            // Nothing by either name: the first is what the failure tells of.
            (vec![film.clone(), "song.mp3".into()], Some(film.clone())),
        ];
        for (words, want) in table {
            assert_eq!(wanted(&words), want, "{words:?}");
        }
        std::fs::remove_dir_all(&dir).expect("removed");
    }

    #[test]
    fn chooses_the_kind() {
        let commands: BTreeMap<String, Command> =
            serde_json::from_str(scute_config::DEFAULT_COMMANDS).expect("bundled");
        let cases: &[(&str, bool, Option<&str>, Option<Kind>)] = &[
            ("/a/photo.JPG", false, None, Some(Kind::Image)),
            ("/a/pic.svg", false, None, Some(Kind::Image)),
            ("/a/film.mp4", false, None, Some(Kind::Film)),
            ("/a/clip.webm", false, None, Some(Kind::Film)),
            ("/a/song.mp3", false, None, Some(Kind::Audio)),
            ("/a/doc.pdf", false, None, Some(Kind::Pdf)),
            ("/a/data.csv", false, None, Some(Kind::Table)),
            ("/a/data.tsv", false, None, Some(Kind::Table)),
            ("/a/data.json", false, None, Some(Kind::Table)),
            ("/a/data.csv", false, Some("plot"), Some(Kind::Plot)),
            ("/a/notes.md", false, None, Some(Kind::Page)),
            ("/a/data.csv", false, Some("page"), Some(Kind::Page)),
            ("/a/x.patch", false, None, Some(Kind::Diff)),
            ("/a/index.html", false, None, Some(Kind::Web)),
            ("/a", true, None, Some(Kind::Files)),
            ("/a/photo#1.png", false, None, Some(Kind::Image)),
            (r"\\?\C:\a\photo.png", false, None, Some(Kind::Image)),
            ("https://example.com/", false, None, Some(Kind::Web)),
            (
                "https://example.com/cat.png?x=1",
                false,
                None,
                Some(Kind::Image),
            ),
            (
                "https://example.com/readme.md",
                false,
                None,
                Some(Kind::Web),
            ),
            ("/a/unknown.xyz", false, None, None),
            ("/a/data.csv", false, Some("nope"), None),
        ];
        for (src, dir, as_kind, want) in cases {
            let got = choose(&commands, src, *dir, *as_kind).and_then(|c| Kind::named(&c.inlay));
            assert_eq!(got, *want, "{src} {as_kind:?}");
        }
    }

    #[test]
    fn rows_reserved() {
        // kind, cols, shape, cell, lines, rows flag, explicit, rows
        let cases: &[(Kind, u16, f32, f32, usize, Option<f64>, bool, u16)] = &[
            (Kind::Image, 40, 2.0, 0.5, 0, None, false, 10),
            (Kind::Image, 40, 1.0, 0.5, 0, None, false, 20),
            (Kind::Film, 56, 16.0 / 9.0, 0.5, 0, None, false, 16),
            (Kind::Web, 72, 1.6, 0.5, 0, Some(18.0), false, 23),
            (Kind::Web, 72, 1.6, 0.5, 0, Some(18.0), true, 18),
            (Kind::Table, 72, 1.0, 0.5, 5, Some(14.0), false, 6),
            (Kind::Table, 72, 1.0, 0.5, 50, Some(14.0), false, 14),
            (Kind::Files, 64, 1.0, 0.5, 3, Some(14.0), false, 4),
            (Kind::Page, 80, 1.0, 0.5, 3, Some(16.0), false, 3),
            (Kind::Diff, 80, 1.0, 0.5, 0, Some(16.0), false, 1),
            (Kind::Audio, 56, 1.0, 0.5, 0, Some(4.0), false, 4),
        ];
        for (kind, cols, shape, cell, lines, rows, explicit, want) in cases {
            assert_eq!(
                rows_for(*kind, *cols, *shape, *cell, *lines, *rows, *explicit),
                *want,
                "{kind:?}"
            );
        }
    }
}
