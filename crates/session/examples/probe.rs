//! Headless check of the whole spine: open a pane (Rex if it runs, else local), type a command, print the screen
//! as libghostty sees it. `cargo run -p seesaw-session --example probe -- [local]`
use seesaw_session::{Answers, Backend, Input, Output, default_socket, open, open_best};
use seesaw_vt::{Replies, Term};
use std::time::{Duration, Instant};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let (cols, rows) = (100u16, 30u16);
    let pane = match std::env::args().nth(1).as_deref() {
        Some("local") => open(
            &Backend::Local {
                program: None,
                cwd: None,
            },
            cols,
            rows,
        )?,
        _ => open_best(default_socket(), None, "seesaw-probe", cols, rows)?,
    };
    let replies = if pane.answers == Answers::Us {
        Replies::Send
    } else {
        Replies::Drop
    };
    let mut term = Term::new(cols, rows, 1000, replies)?;
    pane.input.send_blocking(Input::Bytes(
        b"printf '\\033]7337;kind=probe:ok=1\\007'; echo hello-from-seesaw; uname -sr\r".to_vec(),
    ))?;
    let end = Instant::now() + Duration::from_millis(2500);
    let (mut bytes, mut events) = (0usize, Vec::new());
    while Instant::now() < end {
        match pane.output.try_recv() {
            Ok(Output::Bytes(b)) => {
                bytes += b.len();
                events.extend(term.feed(&b));
                let reply = term.take_replies();
                if !reply.is_empty() {
                    pane.input.send_blocking(Input::Bytes(reply))?;
                }
            }
            Ok(Output::Nonce(n)) => term.set_nonce(n),
            Ok(other) => println!("output: {other:?}"),
            Err(_) => std::thread::sleep(Duration::from_millis(20)),
        }
    }
    println!(
        "place: {}, {bytes} bytes, title {:?}, pwd {:?}",
        pane.place,
        term.title(),
        term.pwd()
    );
    for s in &events {
        println!(
            "signal {:?} at row {}: {}",
            s.kind,
            s.row,
            String::from_utf8_lossy(&s.body)
        );
    }
    let total = (0..2000).take_while(|&r| r < 2000).collect::<Vec<u32>>();
    for r in total {
        let t = term.row_text(r);
        if !t.is_empty() {
            println!("{r:>3}| {t}");
        }
    }
    Ok(())
}
