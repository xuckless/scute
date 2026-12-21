//! What each thing the app asks of the terminal costs, on a full history: `cargo run --release -p scute-vt --example costs`.
use scute_vt::{Replies, Scroll, Term};
use std::time::{Duration, Instant};

fn main() {
    let (cols, rows) = (200u16, 60u16);
    let mut term = Term::new(cols, rows, 10_000, Replies::Drop).expect("a terminal");
    let line = b"\x1b[32m-rw-r--r--\x1b[0m see https://example.org/a/long/path/to/some/file.html and /home/me/src/main.rs:10:4 \x1b[1mbold\x1b[0m text that goes on for a while to fill the row\r\n";
    let schemes = ["https://".to_owned()];
    let ops: &[(&str, fn(&mut Term, &[u8], &[String]))] = &[
        ("feed 64 KiB of lines", |t, line, _| {
            t.feed(&line.repeat(65536 / line.len()));
        }),
        ("feed one line, frame", |t, line, _| {
            t.feed(line);
            let _ = t.frame();
        }),
        ("one key's echo, frame", |t, _, _| {
            t.feed(b"a");
            let _ = t.frame();
        }),
        ("frame, nothing new", |t, _, _| {
            let _ = t.frame();
        }),
        ("pictures", |t, _, _| {
            let _ = t.pictures();
        }),
        ("a row's text", |t, _, _| {
            t.row_text(t.viewport_top() + 5);
        }),
        ("a link looked for", |t, _, s| {
            t.link_at(25, 5, s);
        }),
        ("a hovered link's extent", |t, _, s| {
            let Some(to) = t.link_at(25, 5, s) else {
                return;
            };
            let same = |c: &u16| t.link_at(*c, 5, s).as_ref() == Some(&to);
            let _ = (
                (0..25).rev().take_while(same).count(),
                (26..200).take_while(same).count(),
            );
        }),
        ("search for a common word", |t, _, _| {
            let _ = t.find("the");
        }),
        ("matches on screen", |t, _, _| {
            t.found();
        }),
        ("squeeze step", |t, _, _| {
            t.compress();
        }),
        ("to the top, frame, to the bottom", |t, _, _| {
            let _ = t.scroll_to(Scroll::Top);
            let _ = t.frame();
            let _ = t.scroll_to(Scroll::Bottom);
        }),
    ];
    for _ in 0..200 {
        term.feed(&line.repeat(100));
    }
    let _ = term.frame();
    for (name, op) in ops {
        let (start, mut n, mut most) = (Instant::now(), 0u32, Duration::ZERO);
        while n < 5 || (start.elapsed() < Duration::from_millis(200) && n < 100_000) {
            let t = Instant::now();
            op(&mut term, line, &schemes);
            most = most.max(t.elapsed());
            n += 1;
        }
        println!(
            "{name:>34}: {:>10.1?} each, {most:>8.1?} at most ({n})",
            start.elapsed() / n
        );
    }
}
