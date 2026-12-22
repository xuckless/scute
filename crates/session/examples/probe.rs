//! Headless check of the whole spine: open a pane (Rex if it runs, else local), type a command, print the screen
//! as libghostty sees it; on Rex also download a file, list a directory, read program status and the sessions, then
//! end the session it made. `cargo run -p scute-session --example probe -- [local] [label]`
//! (the label defaults to `lane-rex-probe`; use only a session of your own).
use scute_session::{Answers, Backend, Input, Output, Tuning, default_socket, open, open_first};
use scute_vt::{Replies, Term};
use serde_json::json;
use std::time::{Duration, Instant};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let (cols, rows) = (100u16, 30u16);
    let args: Vec<String> = std::env::args().skip(1).collect();
    let label = args
        .iter()
        .find(|a| *a != "local")
        .map_or("lane-rex-probe", String::as_str);
    let pane = match args.first().map(String::as_str) {
        Some("local") => open(
            &Backend::Local {
                command: Vec::new(),
                cwd: None,
            },
            cols,
            rows,
        )?,
        _ => {
            let rex = default_socket().map(|socket| Backend::Rex {
                socket,
                label: label.to_owned(),
                on: scute_session::On::Focused,
                tuning: Tuning::default(),
            });
            let local = Backend::Local {
                command: Vec::new(),
                cwd: None,
            };
            let all: Vec<Backend> = rex.into_iter().chain([local]).collect();
            open_first(&all, cols, rows)?
        }
    };
    let replies = if pane.answers == Answers::Us {
        Replies::Send
    } else {
        Replies::Drop
    };
    let mut term = Term::new(cols, rows, 1000, replies)?;
    pane.input.send_blocking(Input::Bytes(
        b"printf '\\033]7337;kind=probe:ok=1\\007'; echo hello-from-scute; uname -sr; printf probe-file > /tmp/lane-rex-probe.txt\r".to_vec(),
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
    for r in 0..rows as u32 {
        let t = term.row_text(r);
        if !t.is_empty() {
            println!("{r:>3}| {t}");
        }
    }
    let Some(remote) = &pane.remote else {
        return Ok(());
    };
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    rt.block_on(async {
        let got = remote.download("/tmp/lane-rex-probe.txt", 1 << 20).await;
        println!(
            "download: {:?}",
            got.map(|b| String::from_utf8_lossy(&b).into_owned())
        );
        let dir = remote.list_dir("/tmp", false).await;
        println!("list_dir: {:?}", dir.map(|l| (l.status, l.entries.len())));
        println!("program_status: {:?}", remote.program_status().await);
        println!("pwd: {:?}", remote.pwd().await);
        let ours = remote.link.sessions().await.map(|s| {
            s.into_iter()
                .filter(|s| s.label.starts_with("lane-rex-"))
                .count()
        });
        println!("lane-rex sessions: {ours:?}");
        // Rex asks the app that owns the block to open things (`rex open`); see what it sends, and decline.
        let notices = remote.link.notices();
        pane.input
            .send(Input::Bytes(b"rex open /tmp/lane-rex-probe.txt\r".to_vec()))
            .await
            .ok();
        while let Ok(Ok(n)) = tokio::time::timeout(Duration::from_secs(3), notices.recv()).await {
            let Some(call) = n.payload["call_id"].as_str() else {
                continue;
            };
            println!("notice: {} {}", n.name, n.payload);
            let no = remote
                .link
                .reply(call, Err(("not_supported", "probe")))
                .await;
            println!("declined: {no:?}");
            break;
        }
        // Ours from an earlier run, if one was left.
        for s in remote.link.sessions().await.unwrap_or_default() {
            if s.label == "lane-rex-layout" {
                remote.link.attach(&s.id).await.ok();
                println!("ended a leftover lane-rex-layout: {:?}", remote.link.end(&s.id).await);
            }
        }
        // A session with two windows, one split, read back as tabs and splits.
        let shell = json!({"block": {"flavor": "com.superlogical.terminal.shell"}});
        let made = remote.link.call("session.create", json!({"label": "lane-rex-layout", "initial_windows": [
            {"window_label": "one", "layout": shell},
            {"window_label": "two", "layout": {"split": {"direction": "horizontal", "before": shell, "after": shell}}},
        ]})).await;
        if let Some(id) = made.ok().and_then(|m| m["session_id"].as_str().map(str::to_owned)) {
            let view = remote.link.attach(&id).await;
            for w in view.map(|v| scute_session::windows(&v)).unwrap_or_default() {
                println!("window {:?}: {:?}", w.name, w.layout);
            }
            // Ours go to Rex: a split, a new window, then the split closed again.
            let view = remote.link.attach(&id).await.unwrap_or_default();
            let wins = scute_session::windows(&view);
            if let Some(b) = wins.first().and_then(|w| w.focused.clone()) {
                let r = scute_session::Remote { link: remote.link.clone(), at: scute_session::Block::of(&view, id.clone(), b) };
                println!("split: {:?}, new window: {:?}", r.split(false, true, &scute_session::New::Shell(None)).await, r.new_window(None).await);
                let after = remote.link.call("session.view", json!({"session_id": id})).await.unwrap_or_default();
                for w in scute_session::windows(&after) {
                    println!("after: {:?}", w.layout);
                }
                r.kill().await;
            }
            println!("ended lane-rex-layout: {:?}", remote.link.end(&id).await);
        }
        if label.starts_with("lane-rex-") {
            println!(
                "ended {label}: {:?}",
                remote.link.end(&remote.at.session).await
            );
        }
    });
    let _ = std::fs::remove_file("/tmp/lane-rex-probe.txt");
    Ok(())
}
