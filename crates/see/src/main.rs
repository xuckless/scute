//! `see <file or url> [--cols N]`: ask Seesaw to show it here. Prints OSC 7337 and leaves blank rows for it to sit
//! in, so the text after it never runs underneath. Tiny on purpose: it runs on every host, GUI or not.

use seesaw_config::see::{Kind, Show};
use std::io::Write;

/// Extensions to kinds. A URL that isn't a picture or film is a page. Add a row to teach `see` a type.
const TYPES: &[(&str, Kind)] = &[
    ("png", Kind::Image),
    ("jpg", Kind::Image),
    ("jpeg", Kind::Image),
    ("webp", Kind::Image),
    ("gif", Kind::Image),
    ("bmp", Kind::Image),
    ("svg", Kind::Image),
    ("avif", Kind::Image),
    ("mp4", Kind::Video),
    ("mov", Kind::Video),
    ("mkv", Kind::Video),
    ("webm", Kind::Video),
    ("m4v", Kind::Video),
];
const DEFAULT_COLS: u16 = 56;

/// `see --init <shell>`: the one line to add to a shell's own startup file on a host where Seesaw doesn't start the
/// shell (ssh, Rex). It reads Seesaw's integration from where the app writes it, and only inside Seesaw (SEESAW, or
/// LC_TERMINAL, which ssh passes on by default) or Rex (REX_SERVER). Nushell's `source` needs the file at parse time,
/// so its line is unguarded: the file only switches on nushell's own marks.
const INIT: &[(&str, &str)] = &[
    (
        "zsh",
        r#"[[ ( -n $SEESAW$REX_SERVER || $LC_TERMINAL == Seesaw ) && -r ${XDG_DATA_HOME:-$HOME/.local/share}/seesaw/shell/zsh/seesaw.zsh ]] && source ${XDG_DATA_HOME:-$HOME/.local/share}/seesaw/shell/zsh/seesaw.zsh"#,
    ),
    (
        "bash",
        r#"[[ ( -n $SEESAW$REX_SERVER || $LC_TERMINAL == Seesaw ) && -r ${XDG_DATA_HOME:-$HOME/.local/share}/seesaw/shell/bash/seesaw.bash ]] && _seesaw_rc=1 source ${XDG_DATA_HOME:-$HOME/.local/share}/seesaw/shell/bash/seesaw.bash"#,
    ),
    (
        "fish",
        r#"set -q SEESAW; or set -q REX_SERVER; or test "$LC_TERMINAL" = Seesaw; and set -l f (set -q XDG_DATA_HOME; and echo $XDG_DATA_HOME; or echo ~/.local/share)/seesaw/shell/fish/vendor_conf.d/seesaw.fish; and test -r $f; and source $f"#,
    ),
    (
        "nu",
        r#"source ($nu.data-dir | path dirname | path join seesaw shell nushell vendor autoload seesaw.nu)"#,
    ),
];

fn kind_of(src: &str) -> Option<Kind> {
    let ext = src
        .rsplit('.')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let typed = TYPES.iter().find(|(e, _)| *e == ext).map(|(_, k)| *k);
    let url = src.starts_with("http://") || src.starts_with("https://");
    typed.or(url.then_some(Kind::Web))
}

/// Width ÷ height of one cell, from the terminal if it says, else the usual 1:2.
fn cell_aspect() -> f32 {
    #[cfg(unix)]
    {
        // SAFETY: TIOCGWINSZ writes one winsize into the struct we pass; a failure leaves it zeroed.
        let mut ws: libc::winsize = unsafe { std::mem::zeroed() };
        let ok = unsafe { libc::ioctl(libc::STDOUT_FILENO, libc::TIOCGWINSZ, &mut ws) } == 0;
        if ok && ws.ws_col > 0 && ws.ws_row > 0 && ws.ws_xpixel > 0 && ws.ws_ypixel > 0 {
            return (f32::from(ws.ws_xpixel) / f32::from(ws.ws_col))
                / (f32::from(ws.ws_ypixel) / f32::from(ws.ws_row));
        }
    }
    0.5
}

fn main() {
    let argv: Vec<String> = std::env::args().collect();
    let mut src = None;
    let mut cols = DEFAULT_COLS;
    let mut words = argv.iter().skip(1);
    while let Some(w) = words.next() {
        match w.as_str() {
            "--cols" => cols = words.next().and_then(|n| n.parse().ok()).unwrap_or(cols),
            "--init" => {
                let shell = words.next().map(String::as_str).unwrap_or_default();
                match INIT.iter().find(|(s, _)| *s == shell) {
                    Some((_, line)) => println!("{line}"),
                    None => {
                        let known: Vec<_> = INIT.iter().map(|(s, _)| *s).collect();
                        eprintln!("see: --init takes one of {}", known.join(", "));
                        std::process::exit(2);
                    }
                }
                return;
            }
            "-h" | "--help" => {
                println!(
                    "see <picture, film or URL> [--cols N]\nShows it in a Seesaw terminal.\nsee --init <zsh|bash|fish|nu> prints the line that sets up a shell Seesaw did not start."
                );
                return;
            }
            _ if w.starts_with("--cols=") => cols = w["--cols=".len()..].parse().unwrap_or(cols),
            _ => src = Some(w.clone()),
        }
    }
    let Some(src) = src else {
        eprintln!("see: what should I show? (see --help)");
        std::process::exit(2);
    };
    let Some(kind) = kind_of(&src) else {
        eprintln!("see: I don't know how to show {src}");
        std::process::exit(2);
    };
    let local = !src.contains("://");
    let path = if local {
        std::fs::canonicalize(&src)
            .map(|p| p.display().to_string())
            .unwrap_or(src.clone())
    } else {
        src.clone()
    };
    if local && !std::path::Path::new(&path).exists() {
        eprintln!("see: no such file: {src}");
        std::process::exit(1);
    }
    // Pictures keep their shape; films and pages are 16:9 until they load.
    let (w, h) = match (kind, local) {
        (Kind::Image, true) => imagesize::size(&path)
            .map(|s| (s.width as f32, s.height as f32))
            .unwrap_or((16.0, 9.0)),
        _ => (16.0, 9.0),
    };
    let rows = ((f32::from(cols) * cell_aspect() * h / w).round() as u16).max(1);
    let show = Show {
        kind,
        src: path,
        cols,
        rows,
        argv,
    };
    let mut out = std::io::stdout().lock();
    let reserve = "\n".repeat(usize::from(rows));
    let _ = write!(out, "\x1b]7337;{}\x07{reserve}", show.encode());
    let _ = out.flush();
}
