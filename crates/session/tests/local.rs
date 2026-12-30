//! The local backend at the edges: output a program leaves just before it exits is not lost to the exit, and a flood
//! waits for the pane instead of piling up.

#![cfg(unix)]

use scute_session::{Backend, Output, open};
use std::time::Duration;

/// What a pane's output channel holds (the crate's `OUT_CAP`).
const HELD_MOST: usize = 64;

fn local(words: &[&str]) -> scute_session::Pane {
    open(
        &Backend::Local {
            command: words.iter().map(|w| (*w).to_owned()).collect(),
            cwd: None,
        },
        80,
        24,
    )
    .expect("the program starts")
}

#[test]
fn the_last_output_comes_before_the_exit() {
    for round in 0..20 {
        let pane = local(&["sh", "-c", "printf last; exit 3"]);
        let mut seen = Vec::new();
        let mut order = Vec::new();
        while let Ok(o) = pane.output.recv_blocking() {
            match o {
                Output::Bytes(b) => seen.extend(b),
                Output::Exited(code) => order.push(("exited", code)),
                Output::Closed(_) => break,
                other => panic!("round {round}: {other:?}"),
            }
        }
        assert!(
            String::from_utf8_lossy(&seen).contains("last"),
            "round {round}: {seen:?}"
        );
        assert_eq!(order, [("exited", Some(3))], "round {round}");
    }
}

#[test]
fn a_flood_waits_for_the_pane() {
    let pane = local(&["yes"]);
    std::thread::sleep(Duration::from_millis(500));
    let held = pane.output.len();
    assert!((1..=HELD_MOST).contains(&held), "{held} messages held");
    let _ = pane.kill().recv_timeout(Duration::from_secs(5));
}

/// A window put back opens all its tabs at once, each on a thread of its own.
#[test]
fn many_open_at_once() {
    let opening: Vec<_> = (0..40)
        .map(|_| std::thread::spawn(|| local(&["true"])))
        .collect();
    for (i, pane) in opening.into_iter().enumerate() {
        assert!(pane.join().is_ok(), "the {i}th");
    }
}
