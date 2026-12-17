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
            "-h" | "--help" => {
                println!("see <picture, film or URL> [--cols N]\nShows it in a Seesaw terminal.");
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
