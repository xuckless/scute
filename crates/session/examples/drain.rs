//! How long a pane takes to open, and to answer again after Ctrl+C on a program that floods it, fed as the app feeds it.
//! `cargo run --release -p scute-session --example drain -- [local]` (Rex at `REX_SERVER` otherwise: start a private one,
//! `rex server run --listen unix:///tmp/x.sock --state-dir /tmp/x --restore=false`, never the one you work in).
use scute_session::{Backend, Input, On, Output, Pane, Tuning, default_socket, open};
use scute_vt::{Replies, Term};
use std::time::{Duration, Instant};

const FLOODS: [(&str, &str); 3] = [
    (
        "plain",
        "yes 'the quick brown fox jumps over the lazy dog'\r",
    ),
    (
        "coloured",
        "yes $'\\e[1;32mok\\e[0m \\e[38;5;208mthe quick\\e[0m brown \\e[4mfox\\e[0m'\r",
    ),
    ("random", "base64 /dev/urandom\r"),
];
const FLOOD: Duration = Duration::from_secs(3);
const GIVE_UP: Duration = Duration::from_secs(60);

/// Feeds the terminal until `mark` is on the screen or `limit` passes: (how long it took, bytes, longest turn).
fn run(
    pane: &Pane,
    term: &mut Term,
    mark: Option<&str>,
    limit: Duration,
) -> (Duration, usize, Duration) {
    let (start, mut bytes, mut longest) = (Instant::now(), 0, Duration::ZERO);
    while start.elapsed() < limit {
        let Ok(first) = pane.output.try_recv() else {
            std::thread::sleep(Duration::from_millis(1));
            continue;
        };
        let turn = Instant::now();
        let more = std::iter::from_fn(|| pane.output.try_recv().ok());
        for out in std::iter::once(first).chain(more.take(255)) {
            match out {
                Output::Bytes(b) => {
                    bytes += b.len();
                    term.feed(&b);
                }
                Output::Nonce(n) => term.set_nonce(n),
                Output::Event { .. } | Output::Link(_) | Output::Exited(_) => {}
                Output::Closed(_) | Output::InputLost { .. } => {}
            }
        }
        let _ = term.frame();
        longest = longest.max(turn.elapsed());
        let (_, shown, total) = term.span();
        let rows = (total - shown) as u32..total as u32;
        if mark.is_some_and(|m| rows.clone().any(|r| term.row_text(r).starts_with(m))) {
            break;
        }
    }
    (start.elapsed(), bytes, longest)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let local = std::env::args().any(|a| a == "local");
    for (name, flood) in FLOODS {
        let backend = match (local, default_socket()) {
            (false, Some(socket)) => Backend::Rex {
                socket,
                label: "drain".into(),
                on: On::Fresh { cwd: None },
                tuning: Tuning::default(),
            },
            _ => Backend::Local {
                command: vec![],
                cwd: None,
            },
        };
        let t = Instant::now();
        let pane = open(&backend, 120, 40)?;
        let opened = t.elapsed();
        let mut term = Term::new(120, 40, 10_000, Replies::Drop)?;
        pane.input
            .send_blocking(Input::Bytes(b"echo up$((1+1))\r".to_vec()))?;
        let (ready, ..) = run(&pane, &mut term, Some("up2"), GIVE_UP);
        pane.input.send_blocking(Input::Bytes(flood.into()))?;
        let (took, bytes, longest) = run(&pane, &mut term, None, FLOOD);
        let rate = bytes as f64 / 1e6 / took.as_secs_f64();
        pane.input.send_blocking(Input::Bytes(b"\x03".to_vec()))?;
        pane.input
            .send_blocking(Input::Bytes(b"echo back$((1+1))\r".to_vec()))?;
        let (back, late, slow) = run(&pane, &mut term, Some("back2"), GIVE_UP);
        println!(
            "{name:>9}: open {opened:.0?}, prompt {ready:.0?}, flood {rate:.0} MB/s (longest turn {longest:.0?}), \
             answers {back:.0?} after Ctrl+C ({:.0} MB late, longest turn {slow:.0?})",
            late as f64 / 1e6
        );
        let _ = pane.kill().recv_timeout(Duration::from_secs(5));
    }
    Ok(())
}
