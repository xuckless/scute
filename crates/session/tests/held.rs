//! A grandchild that holds the terminal past its shell keeps none of our threads. Alone in this file, as it counts
//! the threads of the whole test process.

#![cfg(target_os = "linux")]

use scute_session::{Backend, Output, open};
use std::time::Duration;

fn readers() -> usize {
    std::fs::read_dir("/proc/self/task")
        .expect("our threads")
        .filter_map(|t| std::fs::read_to_string(t.ok()?.path().join("comm")).ok())
        .filter(|name| name.trim() == "scute-pty-read")
        .count()
}

#[test]
fn a_terminal_held_open_by_a_grandchild_is_let_go() {
    let command = ["sh", "-c", "trap '' HUP; sleep 3 &"].map(str::to_owned);
    let shell = Backend::Local {
        command: command.to_vec(),
        cwd: None,
    };
    let pane = open(&shell, 80, 24).expect("the program starts");
    while !matches!(pane.output.recv_blocking(), Ok(Output::Closed(_)) | Err(_)) {}
    // Well before the grandchild ends.
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(readers(), 0);
}
