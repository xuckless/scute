use scute_vt::links::{detect, path_and_place};
use scute_vt::scan::{Kind, Piece, Scanner, fields};
use scute_vt::{NO_BYTE_LIMIT, Pasted, Replies, Scroll, Term};

/// All the pass-through bytes and all the signals, whatever the chunking.
fn scan_all(nonce: Option<u64>, chunks: &[&[u8]]) -> (Vec<u8>, Vec<(Kind, Vec<u8>)>) {
    let mut s = Scanner::new(nonce);
    let (mut bytes, mut sigs) = (Vec::new(), Vec::new());
    for c in chunks {
        for p in s.push(c) {
            match p {
                Piece::Bytes(b) => bytes.extend(b),
                Piece::Signal { kind, body } => sigs.push((kind, body)),
            }
        }
    }
    (bytes, sigs)
}

#[test]
fn scanner_splits_streams() {
    type Row = (
        &'static str,
        &'static [u8],
        &'static [u8],
        &'static [(Kind, &'static [u8])],
    );
    let rows: &[Row] = &[
        ("plain text", b"hello\r\n", b"hello\r\n", &[]),
        (
            "csi passes",
            b"\x1b[1;32mhi\x1b[0m",
            b"\x1b[1;32mhi\x1b[0m",
            &[],
        ),
        (
            "our osc, ST",
            b"a\x1b]7337;kind=image:cols=40\x1b\\b",
            b"ab",
            &[(Kind::Scee, b"kind=image:cols=40")],
        ),
        (
            "our osc, BEL",
            b"\x1b]7337;kind=web\x07",
            b"",
            &[(Kind::Scee, b"kind=web")],
        ),
        (
            "133 is teed",
            b"\x1b]133;A\x07$ ",
            b"\x1b]133;A\x07$ ",
            &[(Kind::Prompt, b"A")],
        ),
        (
            "7501 is teed",
            b"\x1b]7501;state=working\x1b\\",
            b"\x1b]7501;state=working\x1b\\",
            &[(Kind::Status, b"state=working")],
        ),
        (
            "iterm file is ours",
            b"\x1b]1337;File=x\x07",
            b"",
            &[(Kind::Iterm, b"x")],
        ),
        (
            "other iterm 1337 passes",
            b"\x1b]1337;SetMark\x07",
            b"\x1b]1337;SetMark\x07",
            &[],
        ),
        (
            "sixel, parameters dropped",
            b"\x1bP0;1q#0~\x1b\\",
            b"",
            &[(Kind::Sixel, b"#0~")],
        ),
        ("decrqss passes", b"\x1bP$qm\x1b\\", b"\x1bP$qm\x1b\\", &[]),
        (
            "title osc passes",
            b"\x1b]0;title\x07",
            b"\x1b]0;title\x07",
            &[],
        ),
        (
            "kitty apc passes",
            b"\x1b_Ga=T;AAAA\x1b\\",
            b"\x1b_Ga=T;AAAA\x1b\\",
            &[],
        ),
        (
            "rex with nonce",
            b"\x1b_rex1;42;{\"type\":\"resize\"}\x1b\\x",
            b"x",
            &[(Kind::Rex, b"{\"type\":\"resize\"}")],
        ),
        (
            "rex wrong nonce dropped",
            b"\x1b_rex1;7;{}\x1b\\x",
            b"x",
            &[],
        ),
        ("rex bad nonce dropped", b"\x1b_rex1;abc;{}\x1b\\", b"", &[]),
        ("double esc", b"\x1b\x1b[A", b"\x1b\x1b[A", &[]),
        (
            "an erased screen is teed",
            b"\x1b[H\x1b[2J\x1b[3J$ ",
            b"\x1b[H\x1b[2J\x1b[3J$ ",
            &[(Kind::Erased, b"")],
        ),
        (
            "other erases pass",
            b"\x1b[J\x1b[22J\x1b[2K",
            b"\x1b[J\x1b[22J\x1b[2K",
            &[],
        ),
        (
            "esc not followed by ST cancels the string",
            b"\x1b]7337;a=\x1bb\x07",
            b"\x1b]7337;a=\x1bb\x07",
            &[],
        ),
        (
            "CAN cancels the string",
            b"\x1b]7337;a=\x18b",
            b"\x1b]7337;a=\x18b",
            &[],
        ),
        (
            "SUB cancels the string",
            b"\x1b_rex1;42;{\x1ab",
            b"\x1b_rex1;42;{\x1ab",
            &[],
        ),
        (
            "esc [ after a cancelled string opens a CSI",
            b"\x1bPq#0~\x1b[31mX\x1b]7337;k=1\x07",
            b"\x1bPq#0~\x1b[31mX",
            &[(Kind::Scee, b"k=1")],
        ),
        (
            "BEL inside a DCS body is body",
            b"\x1bPq\x07~\x1b\\",
            b"",
            &[(Kind::Sixel, b"\x07~")],
        ),
        (
            "DCS head with parameters and a break",
            b"\x1bP0;1;0q#0~\x1b\\",
            b"",
            &[(Kind::Sixel, b"#0~")],
        ),
        ("lone esc at end held", b"ab\x1b", b"ab", &[]),
        (
            "BEL inside an APC body is body, not terminator",
            b"\x1b_rex1;42;{\"t\":\"a\x07b\"}\x1b\\",
            b"",
            &[(Kind::Rex, b"{\"t\":\"a\x07b\"}")],
        ),
        (
            "BEL inside a sixel body is body, not terminator",
            b"\x1bPq#0~\x07~\x1b\\",
            b"",
            &[(Kind::Sixel, b"#0~\x07~")],
        ),
    ];
    for (name, input, want_bytes, want_sigs) in rows {
        let want: Vec<(Kind, Vec<u8>)> = want_sigs.iter().map(|(k, b)| (*k, b.to_vec())).collect();
        assert_eq!(
            scan_all(Some(42), &[input]),
            (want_bytes.to_vec(), want.clone()),
            "{name}: one chunk"
        );
        // Every split point, and byte by byte, must give the same answer.
        for at in 0..input.len() {
            assert_eq!(
                scan_all(Some(42), &[&input[..at], &input[at..]]),
                (want_bytes.to_vec(), want.clone()),
                "{name}: split at {at}"
            );
        }
        let singles: Vec<&[u8]> = input.chunks(1).collect();
        assert_eq!(
            scan_all(Some(42), &singles),
            (want_bytes.to_vec(), want),
            "{name}: byte by byte"
        );
    }
}

#[test]
fn rex_without_nonce_is_dropped() {
    assert_eq!(
        scan_all(None, &[b"\x1b_rex1;0;{}\x1b\\ok"]),
        (b"ok".to_vec(), vec![])
    );
}

#[test]
fn field_lists() {
    let rows: &[(&str, &[u8], &[(&str, &str)])] = &[
        (
            "two",
            b"state=blocked:kind=permission",
            &[("state", "blocked"), ("kind", "permission")],
        ),
        ("empty", b"", &[]),
        (
            "no value skipped",
            b"a=1:junk:b=2",
            &[("a", "1"), ("b", "2")],
        ),
        ("base64 padding kept", b"msg=aGk=", &[("msg", "aGk=")]),
    ];
    for (name, body, want) in rows {
        let want: Vec<(String, String)> = want
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        assert_eq!(fields(body), want, "{name}");
    }
}

#[test]
fn term_prints_and_places_signals() {
    let mut t = Term::new(20, 5, 100, Replies::Drop).unwrap();
    let sig = t.feed(b"one\r\ntwo\r\n\x1b]7337;kind=image\x07");
    assert_eq!(t.row_text(0), "one");
    assert_eq!(t.row_text(1), "two");
    assert_eq!(sig.len(), 1);
    assert_eq!(
        (sig[0].kind, sig[0].row, sig[0].col),
        (Kind::Scee, 2, 0),
        "signal sits where the cursor was"
    );
    // Rows counted from the top of the scrollback, so they stay put as the screen scrolls.
    let sig = t.feed(b"a\r\nb\r\nc\r\nd\r\ne\r\n\x1b]7337;x=1\x07");
    assert_eq!(sig[0].row, 7);
}

#[test]
fn scrollback_keeps_the_rows_asked_for() {
    const COLS: u16 = 150;
    const SHOWN: u16 = 34;
    const PRINTED: usize = 2_000;
    /// The rows that scrolled off: all but the screen's, whose last is the empty one after the text.
    const ABOVE: usize = PRINTED - (SHOWN as usize - 1);
    let text: String = (1..=PRINTED).map(|i| format!("row {i}\r\n")).collect();
    // A Rex stream opens with the server's whole history, whatever our limits are.
    let mut server = libghostty_vt::Terminal::new(COLS, SHOWN).unwrap();
    server.set_scrollback_max_bytes(Some(usize::MAX)).unwrap();
    server.vt_write(text.as_bytes());
    let mut snapshot = Vec::new();
    server.encode_snapshot(&mut snapshot).unwrap();

    // (name, most rows, most bytes, how many rows above the screen stay). Past a limit libghostty drops a whole
    // page, a few hundred rows, so somewhat fewer than the limit can stay.
    let rows = [
        ("no limit reached", 10_000, NO_BYTE_LIMIT, ABOVE..=ABOVE),
        ("rows", 1_000, NO_BYTE_LIMIT, 600..=1_000),
        ("bytes", 10_000, 1_000_000, 200..=1_500),
        ("none", 0, NO_BYTE_LIMIT, 0..=400),
    ];
    for (name, most, bytes, kept) in rows {
        for (from, stream) in [("printed", text.as_bytes()), ("restored", &snapshot)] {
            let mut t = Term::new(COLS, SHOWN, most, Replies::Drop).unwrap();
            t.set_scrollback(most, bytes).unwrap();
            t.feed(stream);
            let (_, shown, total) = t.span();
            let above = (total - shown) as usize;
            assert!(kept.contains(&above), "{name}, {from}: {above} rows");
            assert_eq!(
                t.row_text(0),
                format!("row {}", ABOVE - above + 1),
                "{name}, {from}"
            );
        }
    }
}

#[test]
fn term_answers_only_when_asked() {
    let rows = [
        ("send", Replies::Send, true),
        ("drop", Replies::Drop, false),
    ];
    for (name, replies, want) in rows {
        let mut t = Term::new(20, 5, 100, replies).unwrap();
        t.feed(b"\x1b[6n"); // cursor position report
        assert_eq!(!t.take_replies().is_empty(), want, "{name}");
        assert!(t.take_replies().is_empty(), "{name}: taken once");
    }
}

#[test]
fn frame_runs() {
    let mut t = Term::new(10, 2, 0, Replies::Drop).unwrap();
    t.feed("ab\x1b[1mcd\x1b[0m界x".as_bytes());
    let f = t.frame().unwrap().expect("first frame is dirty");
    let runs: Vec<(u16, u16, &str, bool)> = f.rows[0]
        .iter()
        .map(|r| (r.col, r.cols, r.text.as_str(), r.look.bold))
        .collect();
    assert_eq!(
        &runs[..4],
        &[
            (0, 2, "ab", false),
            (2, 2, "cd", true),
            (4, 2, "界", false),
            (6, 4, "x   ", false)
        ]
    );
    assert!(t.frame().unwrap().is_none(), "clean after drawing");
    t.feed(b"!");
    assert!(t.frame().unwrap().is_some(), "dirty after output");
}

#[test]
fn snapshot_restores_in_any_chunks() {
    // A Rex stream: a Ghostty snapshot, then live output. However it is split, the screen comes back whole.
    let mut source = libghostty_vt::Terminal::new(30, 6).unwrap();
    source.vt_write(b"before one\r\nbefore two\r\n");
    let mut stream = Vec::new();
    source.encode_snapshot(&mut stream).unwrap();
    let snapshot_len = stream.len();
    stream.extend_from_slice(b"after\r\n\x1b]7337;kind=x\x07");
    for cut in [
        1,
        5,
        8,
        9,
        snapshot_len / 2,
        snapshot_len - 1,
        snapshot_len,
        snapshot_len + 3,
        stream.len(),
    ] {
        let mut t = Term::new(30, 6, 100, Replies::Drop).unwrap();
        let mut sigs = t.feed(&stream[..cut]);
        sigs.extend(t.feed(&stream[cut..]));
        let text: Vec<String> = (0..3).map(|r| t.row_text(r)).collect();
        assert_eq!(text, ["before one", "before two", "after"], "cut at {cut}");
        assert_eq!(sigs.len(), 1, "cut at {cut}: our signal after the snapshot");
    }
}

#[test]
fn plain_stream_is_not_held() {
    let rows: &[(&str, &[u8], &str)] = &[
        ("text", b"hi", "hi"),
        ("starts like magic then not", b"GHOSTX", "GHOSTX"),
        ("single G", b"G", ""), // held until the next bytes say which it is
    ];
    for (name, input, want) in rows {
        let mut t = Term::new(20, 3, 10, Replies::Drop).unwrap();
        t.feed(input);
        assert_eq!(t.row_text(0), *want, "{name}");
    }
}

#[test]
fn keys_encode() {
    // Option is not Alt on a Mac unless `keyboard.optionAsAlt` says so.
    const ALT_B: &[u8] = if cfg!(target_os = "macos") {
        b"b"
    } else {
        b"\x1bb"
    };
    use scute_vt::keys::Mods;
    let none = Mods::default();
    let ctrl = Mods { ctrl: true, ..none };
    let alt = Mods { alt: true, ..none };
    let shift = Mods {
        shift: true,
        ..none
    };
    type Row = (
        &'static str,
        &'static [u8],
        &'static str,
        Mods,
        Option<&'static str>,
        &'static [u8],
    );
    let rows: &[Row] = &[
        ("letter", b"", "a", none, Some("a"), b"a"),
        ("shifted letter", b"", "a", shift, Some("A"), b"A"),
        ("ctrl c", b"", "c", ctrl, None, b"\x03"),
        ("alt b", b"", "b", alt, Some("b"), ALT_B),
        ("enter", b"", "enter", none, None, b"\r"),
        ("backspace", b"", "backspace", none, None, b"\x7f"),
        ("tab", b"", "tab", none, None, b"\t"),
        ("escape", b"", "escape", none, None, b"\x1b"),
        ("arrow up", b"", "up", none, None, b"\x1b[A"),
        (
            "arrow up, app cursor",
            b"\x1b[?1h",
            "up",
            none,
            None,
            b"\x1bOA",
        ),
        ("ctrl left", b"", "left", ctrl, None, b"\x1b[1;5D"),
        ("page down", b"", "pagedown", none, None, b"\x1b[6~"),
        ("f5", b"", "f5", none, None, b"\x1b[15~"),
        ("unicode text", b"", "e", none, Some("é"), "é".as_bytes()),
        (
            "kitty protocol ctrl c",
            b"\x1b[>1u",
            "c",
            ctrl,
            None,
            b"\x1b[99;5u",
        ),
    ];
    for (name, setup, key, mods, text, want) in rows {
        let mut t = Term::new(20, 3, 10, Replies::Drop).unwrap();
        t.feed(setup);
        let got = t.encode_key(key, *mods, *text).unwrap();
        assert_eq!(
            got,
            want.to_vec(),
            "{name}: {:?}",
            String::from_utf8_lossy(&got)
        );
    }
}

#[test]
fn paste_follows_mode() {
    // (what, modes set first, text, allow unsafe, what the program gets)
    type Row = (&'static str, &'static [u8], &'static str, bool, Pasted);
    let bytes = |b: &[u8]| Pasted::Bytes(b.to_vec());
    let rows: Vec<Row> = vec![
        ("plain one line", b"", "ls -la", false, bytes(b"ls -la")),
        (
            "a newline outside brackets asks first",
            b"",
            "ls\nx",
            false,
            Pasted::Unsafe,
        ),
        ("asked, then allowed", b"", "ls\nx", true, bytes(b"ls\rx")),
        (
            "bracketed is safe",
            b"\x1b[?2004h",
            "ls\nx",
            false,
            bytes(b"\x1b[200~ls\nx\x1b[201~"),
        ),
        (
            "bracket end cannot escape",
            b"\x1b[?2004h",
            "a\x1b[201~b",
            true,
            bytes(b"\x1b[200~a [201~b\x1b[201~"),
        ),
    ];
    for (name, setup, text, unsafe_ok, want) in rows {
        // Rex answers queries itself, but a paste is ours to send either way.
        for replies in [Replies::Drop, Replies::Send] {
            let mut t = Term::new(20, 3, 10, replies).unwrap();
            t.feed(setup);
            assert_eq!(t.paste(text, false, unsafe_ok).unwrap(), want, "{name}");
        }
    }
}

#[test]
fn theme_colors_apply() {
    let mut t = Term::new(10, 2, 0, Replies::Drop).unwrap();
    let ansi = std::array::from_fn(|i| scute_vt::Rgb(i as u8, 0, 0));
    t.set_colors(
        scute_vt::Rgb(1, 2, 3),
        scute_vt::Rgb(4, 5, 6),
        scute_vt::Rgb(7, 8, 9),
        ansi,
    )
    .unwrap();
    t.feed(b"\x1b[31mr\x1b[38;5;196mx");
    let f = t.frame().unwrap().unwrap();
    assert_eq!(
        (f.fg, f.bg),
        (scute_vt::Rgb(1, 2, 3), scute_vt::Rgb(4, 5, 6))
    );
    assert_eq!(
        f.rows[0][0].look.fg,
        Some(scute_vt::Rgb(1, 0, 0)),
        "ANSI red is the theme's"
    );
    assert_eq!(
        f.rows[0][1].look.fg,
        Some(scute_vt::Rgb(255, 0, 0)),
        "cube colour 196 is xterm's"
    );
}

/// Rex's resize message sizes the screen where it sits in the stream; one with another nonce is a program's print.
#[test]
fn rex_resize_applies_in_stream() {
    let cases: &[(&str, u64, &[u8], (u16, u16))] = &[
        (
            "ours",
            7,
            b"\x1b_rex1;7;{\"type\":\"resize\",\"cols\":33,\"rows\":9}\x1b\\",
            (33, 9),
        ),
        (
            "wrong nonce",
            7,
            b"\x1b_rex1;8;{\"type\":\"resize\",\"cols\":33,\"rows\":9}\x1b\\",
            (20, 5),
        ),
        (
            "not a resize",
            7,
            b"\x1b_rex1;7;{\"type\":\"theme\"}\x1b\\",
            (20, 5),
        ),
        (
            "zero size",
            7,
            b"\x1b_rex1;7;{\"type\":\"resize\",\"cols\":0,\"rows\":9}\x1b\\",
            (20, 5),
        ),
    ];
    for (name, nonce, bytes, want) in cases {
        let mut t = Term::new(20, 5, 100, Replies::Drop).unwrap();
        t.set_nonce(*nonce);
        t.feed(bytes);
        assert_eq!(t.size(), *want, "{name}");
    }
}

/// zsh's end-of-line mark (PROMPT_SP): output that ends without a newline ("sdaf"), then `%`, a line's width less one
/// of spaces (so the line soft-wraps when the output didn't end at the left edge) and `\r \r`; the prompt follows on
/// the wrapped row. Widening the terminal must leave the prompt at the left of its own row when
/// the shell marks it (OSC 133, data/shell/scute.zsh), where an unmarked prompt rewraps onto the `%` row.
#[test]
fn marked_prompts_survive_a_resize() {
    let rows: &[(&str, &[u8], &str)] =
        &[("marked", b"\x1b]133;A\x07", ">"), ("unmarked", b"", ">")];
    for (name, mark, row1) in rows {
        let mut t = Term::new(20, 5, 100, Replies::Drop).unwrap();
        let mut bytes = b"sdaf%".to_vec();
        bytes.extend(std::iter::repeat_n(b' ', 19));
        bytes.extend(b"\r \r");
        bytes.extend(*mark);
        bytes.extend(b"> ");
        t.feed(&bytes);
        t.resize(40, 5, 8, 16).unwrap();
        let top = t.viewport_top();
        let text: Vec<String> = (0..2)
            .map(|r| t.row_text(top + r).trim_end().to_owned())
            .collect();
        // Marked: the prompt keeps its own row. Unmarked: it rides the wrapped `%` row, after the spaces.
        let own_row = text[1] == *row1;
        assert_eq!(own_row, *name == "marked", "{name}: {text:?}");
    }
}

/// The pointer selects as Ghostty does, and copies what it selected: one click and a drag takes cells, two clicks a
/// word, three a line. A program that reports the mouse gets the press instead, unless Shift is held.
#[test]
fn pointer_selects_and_copies() {
    use scute_vt::keys::Mods;
    use scute_vt::{Pointer, Press, Surface};
    let surface = Surface {
        cell_w: 10.,
        cell_h: 20.,
        width: 200.,
        height: 100.,
    };
    let at = |col: f32, row: f32| (col * 10. + 5., row * 20. + 10.);
    let shift = Mods {
        shift: true,
        ..Mods::default()
    };
    type Step = (Pointer, (f32, f32), Mods);
    let down = |p| (Pointer::Down(Press::Left), p, Mods::default());
    let up = |p| (Pointer::Up(Press::Left), p, Mods::default());
    let rows: Vec<(&str, &[u8], Vec<Step>, Option<&str>, bool)> = vec![
        (
            "drag over cells",
            b"",
            vec![
                down(at(0., 0.)),
                // Past the middle of the "o": Ghostty takes a cell once the pointer is over its far half.
                (Pointer::Move, (49., 10.), Mods::default()),
                up((49., 10.)),
            ],
            Some("hello"),
            false,
        ),
        (
            "double click a word",
            b"",
            vec![
                down(at(7., 0.)),
                up(at(7., 0.)),
                down(at(7., 0.)),
                up(at(7., 0.)),
            ],
            Some("world"),
            false,
        ),
        (
            "triple click a line",
            b"",
            vec![
                down(at(1., 1.)),
                up(at(1., 1.)),
                down(at(1., 1.)),
                up(at(1., 1.)),
                down(at(1., 1.)),
                up(at(1., 1.)),
            ],
            Some("second line"),
            false,
        ),
        (
            "a program has the mouse",
            b"\x1b[?1000h\x1b[?1006h",
            vec![down(at(2., 0.)), up(at(2., 0.))],
            None,
            true,
        ),
        (
            "shift takes it back",
            b"\x1b[?1000h\x1b[?1006h",
            vec![
                (Pointer::Down(Press::Left), at(6., 0.), shift),
                (Pointer::Move, (109., 10.), shift),
                (Pointer::Up(Press::Left), (109., 10.), shift),
            ],
            Some("world"),
            false,
        ),
    ];
    for (name, modes, steps, want, sends) in rows {
        let mut t = Term::new(20, 5, 100, Replies::Drop).unwrap();
        t.feed(b"hello world\r\nsecond line\r\n");
        t.feed(modes);
        let mut sent = Vec::new();
        for (what, p, m) in steps {
            sent.extend(t.pointer(what, p, m, surface).unwrap());
        }
        assert_eq!(t.selected_text().unwrap().as_deref(), want, "{name}");
        assert_eq!(!sent.is_empty(), sends, "{name}: sent {sent:?}");
    }
}

/// A selection dragged past the bottom edge scrolls the view a row per tick and stops wanting to when let go;
/// dragged inside the grid, it never asks.
#[test]
fn selection_drag_autoscrolls() {
    use scute_vt::keys::Mods;
    use scute_vt::{Pointer, Press, Surface};
    let surface = Surface {
        cell_w: 10.,
        cell_h: 20.,
        width: 200.,
        height: 100.,
    };
    let rows: &[(&str, f32, bool)] = &[("past the bottom", 130., true), ("inside", 50., false)];
    for (name, y, scrolls) in rows {
        let mut t = Term::new(20, 5, 100, Replies::Drop).unwrap();
        for i in 0..30 {
            t.feed(format!("line {i}\r\n").as_bytes());
        }
        t.scroll(-20).unwrap();
        let top = t.viewport_top();
        let m = Mods::default();
        t.pointer(Pointer::Down(Press::Left), (5., 10.), m, surface)
            .unwrap();
        t.pointer(Pointer::Move, (5., *y), m, surface).unwrap();
        assert_eq!(t.wants_autoscroll(), *scrolls, "{name}");
        for _ in 0..3 {
            t.autoscroll(surface).unwrap();
        }
        assert_eq!(
            t.viewport_top() > top,
            *scrolls,
            "{name}: top {top} -> {}",
            t.viewport_top()
        );
        t.pointer(Pointer::Up(Press::Left), (5., *y), m, surface)
            .unwrap();
        assert!(!t.wants_autoscroll(), "{name}: released");
    }
}

/// Every libghostty effect we use, one row each: what a program sends, what it hears back, and what the app is told.
#[test]
fn effects_answer_and_report() {
    use scute_vt::{Leave, News, Progress};
    type Row = (&'static str, &'static [u8], Leave, &'static str, Vec<News>);
    let rows: Vec<Row> = vec![
        (
            "size in cells",
            b"\x1b[18t",
            Leave::Deny,
            "\x1b[8;5;20t",
            vec![],
        ),
        ("version", b"\x1b[>q", Leave::Deny, "Scute", vec![]),
        (
            "colour scheme",
            b"\x1b[?996n",
            Leave::Deny,
            "\x1b[?997;1n",
            vec![],
        ),
        (
            "title",
            b"\x1b]2;hi\x07",
            Leave::Deny,
            "",
            vec![News::Named],
        ),
        ("bell", b"\x07", Leave::Deny, "", vec![News::Bell]),
        (
            "notification",
            b"\x1b]777;notify;Build;done\x07",
            Leave::Deny,
            "",
            vec![News::Notify {
                title: "Build".into(),
                body: "done".into(),
            }],
        ),
        (
            "progress",
            b"\x1b]9;4;1;40\x07",
            Leave::Deny,
            "",
            vec![News::Progress(Progress::Busy(Some(40)))],
        ),
        (
            "progress gone",
            b"\x1b]9;4;0\x07",
            Leave::Deny,
            "",
            vec![News::Progress(Progress::Done)],
        ),
        (
            "clipboard denied",
            b"\x1b]52;c;aGk=\x07",
            Leave::Deny,
            "",
            vec![],
        ),
        (
            "clipboard read allowed",
            b"\x1b]52;c;?\x07",
            Leave::Allow,
            "52;c;c3lz",
            vec![],
        ),
        (
            "clipboard allowed",
            b"\x1b]52;c;aGk=\x07",
            Leave::Allow,
            "",
            vec![News::Copy {
                text: "hi".into(),
                primary: false,
            }],
        ),
    ];
    for (name, input, clipboard, reply, news) in rows {
        let mut t = Term::new(20, 5, 100, Replies::Send).unwrap();
        t.resize(20, 5, 8, 16).unwrap();
        t.set_clipboard(clipboard, clipboard);
        t.set_clip("sys".into());
        // A paste is not the clipboard a later read gets.
        t.paste("pasted", false, true).unwrap();
        t.take_replies();
        t.take_news();
        t.feed(input);
        let got = String::from_utf8_lossy(&t.take_replies()).into_owned();
        assert!(
            got.contains(reply) && (reply.is_empty() == got.is_empty()),
            "{name}: replied {got:?}"
        );
        assert_eq!(t.take_news(), news, "{name}");
    }
}

/// A program holding the screen (mode 2026) keeps the last whole frame up until it lets go.
#[test]
fn render_hold_keeps_the_last_frame() {
    let mut t = Term::new(20, 5, 100, Replies::Drop).unwrap();
    t.feed(b"before");
    assert!(t.frame().unwrap().is_some(), "first frame");
    t.feed(b"\x1b[?2026h half");
    assert!(t.frame().unwrap().is_none(), "held");
    t.feed(b" done\x1b[?2026l");
    let f = t.frame().unwrap().expect("released");
    let text: String = f.rows[0].iter().map(|r| r.text.as_str()).collect();
    assert!(text.starts_with("before half done"), "{text:?}");
}

/// A program killed by Ctrl+C leaves what it turned on; the shell's next prompt takes it off, and nothing else does.
#[test]
fn a_prompt_ends_what_a_dead_program_left_on() {
    // (what, bytes, the mouse is still reported, a new frame shows).
    let rows: &[(&str, &[u8], bool, bool)] = &[
        ("mouse on", b"\x1b[?1003h\x1b[?1006h", true, true),
        ("then a prompt", b"\x1b[?1003h\x1b]133;A\x07$ ", false, true),
        (
            "clicks only",
            b"\x1b[?1000h\x1b]133;A;redraw=1\x07$ ",
            false,
            true,
        ),
        ("drags", b"\x1b[?1002h\x1b]133;A\x07$ ", false, true),
        ("old X10 clicks", b"\x1b[?9h\x1b]133;A\x07$ ", false, true),
        ("a held screen", b"\x1b[?2026h\x1b]133;A\x07$ ", false, true),
        ("held, no prompt", b"\x1b[?2026hx", false, false),
        (
            "a command starting",
            b"\x1b]133;C\x07\x1b[?1003h",
            true,
            true,
        ),
        (
            "a command's end",
            b"\x1b[?1003h\x1b]133;D;130\x07",
            true,
            true,
        ),
        (
            "asked again after",
            b"\x1b]133;A\x07$ \x1b[?1003hx",
            true,
            true,
        ),
    ];
    for (what, bytes, mouse, shows) in rows {
        let mut t = Term::new(20, 5, 100, Replies::Drop).unwrap();
        t.feed(bytes);
        let got = (t.mouse_tracking(), t.frame().unwrap().is_some());
        assert_eq!(got, (*mouse, *shows), "{what}");
    }
}

/// A cursor that only moves (a space typed at the end of a line, a trailing space deleted) is a new frame.
#[test]
fn a_cursor_move_alone_is_a_new_frame() {
    let mut t = Term::new(20, 5, 100, Replies::Drop).unwrap();
    t.feed(b"hello");
    assert!(t.frame().unwrap().is_some(), "first frame");
    t.feed(b"\x1b[?25l\x1b[1;7H\x1b[?25h");
    let f = t.frame().unwrap().expect("the cursor moved");
    assert_eq!(f.cursor.map(|c| (c.col, c.row)), Some((6, 0)));
    assert!(t.frame().unwrap().is_none(), "nothing changed since");
}

#[test]
fn anchors_follow_their_text() {
    // (what, bytes before, anchor at screen row, bytes after, resize to cols, where it is then)
    type Row = (
        &'static str,
        &'static [u8],
        u32,
        &'static [u8],
        Option<u16>,
        Option<i64>,
    );
    const LINES: &[u8] = b"1\r\n2\r\n3\r\n4\r\n5\r\n";
    let rows: &[Row] = &[
        ("stays", b"a\r\nb\r\n", 1, b"", None, Some(1)),
        (
            "scrolls into history",
            b"a\r\nb\r\n",
            1,
            LINES,
            None,
            Some(1),
        ),
        ("reflows", b"0123456789\r\nb", 1, b"", Some(5), Some(2)),
        (
            "history cleared",
            b"a\r\nb",
            0,
            b"1\r\n2\r\n3\r\n4\r\n5\r\n\x1b[3J",
            None,
            None,
        ),
        ("reset drops it", b"a\r\nb", 1, b"\x1bc", None, None),
    ];
    for (what, before, row, after, cols, want) in rows {
        let mut t = Term::new(10, 4, 100, Replies::Drop).unwrap();
        t.feed(before);
        let a = t.anchor(*row, 0).unwrap();
        t.feed(after);
        if let Some(c) = cols {
            t.resize(*c, 4, 8, 16).unwrap();
        }
        assert_eq!(t.row_of(&a).map(|(r, _)| r), *want, "{what}");
    }
}

/// `clear` and Ctrl+L tell the app the main screen was erased, with what was on it; a full-screen program erasing
/// its own screen tells nothing.
#[test]
fn an_erased_main_screen_is_told() {
    // (what, bytes, told, the anchor on row 1 still on the screen after).
    let rows: &[(&str, &[u8], bool, bool)] = &[
        ("clear", b"\x1b[H\x1b[2J\x1b[3J", true, true),
        ("ctrl+l", b"\x1b[H\x1b[2J", true, true),
        (
            "full-screen program",
            b"\x1b[?1049h\x1b[2J\x1b[?1049l",
            false,
            true,
        ),
        (
            "scrolled into the history",
            b"\r\n1\r\n2\r\n3\r\n4\r\n5",
            false,
            false,
        ),
    ];
    for (what, bytes, told, on) in rows {
        let mut t = Term::new(10, 4, 100, Replies::Drop).unwrap();
        t.feed(b"a\r\nb");
        let a = t.anchor(1, 0).unwrap();
        let erased = t.feed(bytes).iter().any(|s| s.kind == Kind::Erased);
        assert_eq!((erased, t.on_screen(&a)), (*told, *on), "{what}");
    }
    // Output after the erase, in the same piece, moves the erased row into the history: the signal still says
    // where the screen was.
    let mut t = Term::new(10, 4, 100, Replies::Drop).unwrap();
    t.feed(b"a\r\nb");
    let a = t.anchor(1, 0).unwrap();
    let signals = t.feed(b"\x1b[H\x1b[2J1\r\n2\r\n3\r\n4\r\n5\r\n6");
    let top = signals.iter().find(|s| s.kind == Kind::Erased).unwrap().row;
    assert!(!t.on_screen(&a));
    assert!(t.row_of(&a).unwrap().0 >= i64::from(top));
}

#[test]
fn a_command_starts_above_its_wraps() {
    // (what, bytes on a 6-column screen, the row the command ends on, the breaks inside its quotes, the row it begins
    // on). The command's word is `ls`.
    let rows: &[(&str, &[u8], u32, usize, u32)] = &[
        ("one row", b"$ ls\r\nx", 0, 0, 0),
        ("soft wrapped", b"a\r\n$ ls long.png", 2, 0, 1),
        ("carried on", b"a\r\n$ a \\\r\n> b \\\r\n> c", 3, 0, 1),
        ("after a full line of its own", b"abc\r\nls", 1, 0, 1),
        ("a break in quotes", b"a\r\n$ ls 'a\r\n> b'", 2, 1, 1),
        ("two breaks", b"$ ls '\r\n> \r\n> b'", 2, 2, 0),
        ("a break written, not typed", b"a\r\n$ ls b", 1, 1, 1),
        ("its word gone off the top", b"> b'", 0, 1, 0),
    ];
    for (what, bytes, end, breaks, start) in rows {
        let mut t = Term::new(6, 8, 100, Replies::Drop).unwrap();
        t.feed(bytes);
        assert_eq!(t.command_start(*end, "ls", *breaks), *start, "{what}");
    }
}

#[test]
fn restored_terminal_keeps_its_colours() {
    let mut source = libghostty_vt::Terminal::new(10, 2).unwrap();
    source.vt_write(b"x");
    let mut stream = Vec::new();
    source.encode_snapshot(&mut stream).unwrap();
    let mut t = Term::new(10, 2, 10, Replies::Drop).unwrap();
    let ink = scute_vt::Rgb(1, 2, 3);
    t.set_colors(ink, scute_vt::Rgb(4, 5, 6), ink, [ink; 16])
        .unwrap();
    t.feed(&stream);
    assert_eq!(t.frame().unwrap().unwrap().fg, ink);
}

#[test]
fn find_counts_and_steps() {
    let mut t = Term::new(20, 3, 100, Replies::Drop).unwrap();
    t.feed(b"error one\r\nok\r\nERROR two\r\nok\r\nok\r\nfine");
    // (needle, matches, first step older lands on, highlighted rows on screen)
    let rows: &[(&str, usize, Option<(usize, usize)>)] = &[
        ("error", 2, Some((1, 2))),
        ("ok", 3, Some((1, 3))),
        ("nothing", 0, None),
    ];
    for (needle, total, step) in rows {
        assert_eq!(t.find(needle).unwrap(), *total, "{needle}");
        assert_eq!(t.find_step(true).unwrap(), *step, "{needle}");
    }
    t.find("fine").unwrap();
    t.scroll_to(Scroll::Bottom).unwrap();
    assert_eq!(t.found(), vec![(2, 0, 3)], "highlight where it shows");
    t.find_clear();
    assert!(t.found().is_empty());
}

#[test]
fn prompts_jump_and_output_selects() {
    let mut t = Term::new(20, 4, 100, Replies::Drop).unwrap();
    for n in 0..4 {
        t.feed(
            format!("\x1b]133;A\x07$ \x1b]133;B\x07cmd{n}\r\n\x1b]133;C\x07out{n}\r\n").as_bytes(),
        );
    }
    t.feed(b"\x1b]133;A\x07$ \x1b]133;B\x07");
    assert!(t.select_last_output().unwrap());
    assert_eq!(t.selected_text().unwrap().as_deref(), Some("out3"));
    t.scroll_to(Scroll::Top).unwrap();
    assert_eq!(t.viewport_top(), 0);
    t.scroll_to(Scroll::Prompts(1)).unwrap();
    assert!(t.viewport_top() > 0, "the next prompt is lower down");
    t.scroll_to(Scroll::Bottom).unwrap();
    t.select_all().unwrap();
    assert!(t.selected_text().unwrap().unwrap().starts_with("$ cmd0"));
}

#[test]
fn links_in_text() {
    let schemes = [
        "https://".to_owned(),
        "http://".to_owned(),
        "file://".to_owned(),
    ];
    let rows: &[(&str, usize, Option<&str>)] = &[
        (
            "scee https://ghostty.org/docs. now",
            8,
            Some("https://ghostty.org/docs"),
        ),
        ("(https://a.b/c)", 3, Some("https://a.b/c")),
        ("src/main.rs no", 2, None),
        (
            "at ./src/main.rs:12:5: error",
            6,
            Some("./src/main.rs:12:5"),
        ),
        ("open ~/notes.md", 6, Some("~/notes.md")),
        ("in C:\\src\\a.rs:3", 5, Some("C:\\src\\a.rs:3")),
        ("run .\\build.ps1", 6, Some(".\\build.ps1")),
        ("plain words", 2, None),
        ("https://x.y z", 12, None),
    ];
    for (text, col, want) in rows {
        assert_eq!(detect(text, *col, &schemes).as_deref(), *want, "{text}");
    }
    // (what the terminal got, clicked column and row, the link): columns are cells, not characters.
    let cells: &[(&str, u16, u16, Option<&str>)] = &[
        ("e\u{301} https://x.y", 2, 0, Some("https://x.y")),
        (
            "https://x.y/\u{6587}/rest",
            0,
            0,
            Some("https://x.y/\u{6587}/rest"),
        ),
        (
            "https://x.y/\u{6587}/rest",
            13,
            0,
            Some("https://x.y/\u{6587}/rest"),
        ),
        (
            "https://x.y/\u{6587}/rest",
            17,
            0,
            Some("https://x.y/\u{6587}/rest"),
        ),
        // Twenty columns: these wrap, and either row gives the whole link.
        (
            "see https://example.com/a/b",
            6,
            0,
            Some("https://example.com/a/b"),
        ),
        (
            "see https://example.com/a/b",
            1,
            1,
            Some("https://example.com/a/b"),
        ),
        ("a line that wraps to https://x.y", 3, 0, None),
    ];
    for (text, col, row, want) in cells {
        let mut t = Term::new(20, 4, 10, Replies::Drop).unwrap();
        t.feed(text.as_bytes());
        assert_eq!(
            t.link_at(*col, *row, &schemes).as_deref(),
            *want,
            "{text} {col},{row}"
        );
    }
    let places: &[(&str, (&str, Option<u32>, Option<u32>))] = &[
        ("./a.rs:12:5", ("./a.rs", Some(12), Some(5))),
        ("./a.rs:12", ("./a.rs", Some(12), None)),
        ("/tmp/x", ("/tmp/x", None, None)),
        ("https://h:8080/p", ("https://h:8080/p", None, None)),
        ("https://h:8080", ("https://h:8080", None, None)),
    ];
    for (link, want) in places {
        assert_eq!(path_and_place(link), *want, "{link}");
    }
}

#[test]
fn osc8_link_under_cell() {
    let mut t = Term::new(20, 2, 10, Replies::Drop).unwrap();
    t.feed(b"go \x1b]8;;https://example.com\x1b\\here\x1b]8;;\x1b\\ ok");
    assert_eq!(t.link_at(4, 0, &[]).as_deref(), Some("https://example.com"));
    assert_eq!(t.link_at(0, 0, &[]), None);
}

#[test]
fn kitty_pictures_place_and_read() {
    // (what, bytes, pictures placed as (col, row, size), first pixel)
    type Row = (
        &'static str,
        &'static [u8],
        Vec<(i32, i32, (u32, u32))>,
        Option<[u8; 4]>,
    );
    let rows: Vec<Row> = vec![
        (
            "rgba 1x1 at the cursor",
            b"ab\x1b_Ga=T,f=32,i=7,s=1,v=1,q=2;/wAA/w==\x1b\\",
            vec![(2, 0, (1, 1))],
            Some([255, 0, 0, 255]),
        ),
        (
            "rgb 2x1, scaled to 2 cells",
            b"\r\n\x1b_Ga=T,f=24,i=7,s=2,v=1,c=2,r=1,q=2;AP8A/wAA\x1b\\",
            vec![(0, 1, (16, 16))],
            Some([0, 255, 0, 255]),
        ),
        ("nothing sent", b"", vec![], None),
    ];
    for (what, bytes, want, pixel) in rows {
        let mut t = Term::new(20, 4, 10, Replies::Drop).unwrap();
        t.resize(20, 4, 8, 16).unwrap();
        t.feed(bytes);
        let got: Vec<_> = t
            .pictures()
            .unwrap()
            .iter()
            .map(|p| (p.col, p.row, p.size))
            .collect();
        assert_eq!(got, want, "{what}");
        let first = t
            .picture_rgba(7, (0, 0, 1, 1))
            .map(|(_, _, px)| [px[0], px[1], px[2], px[3]]);
        assert_eq!(first, pixel, "{what}");
    }
}

#[test]
fn a_picture_limit_of_zero_turns_pictures_off() {
    let mut t = Term::new(20, 3, 10, Replies::Drop).unwrap();
    t.resize(20, 3, 8, 16).unwrap();
    t.set_image_limit(0).unwrap();
    t.feed(b"\x1b_Ga=T,f=32,i=7,s=1,v=1,q=2;/wAA/w==\x1b\\");
    assert!(t.pictures().unwrap().is_empty());
}

#[test]
fn key_strokes_encode() {
    use scute_vt::keys::{Mods, Stroke};
    // (what, modes set first, stroke, key, the bytes)
    let rows: &[(&str, &[u8], Stroke, &str, &[u8])] = &[
        (
            "legacy release says nothing",
            b"",
            Stroke::Release,
            "a",
            b"",
        ),
        ("legacy repeat types again", b"", Stroke::Repeat, "a", b"a"),
        (
            "kitty events: release",
            b"\x1b[>3u",
            Stroke::Release,
            "a",
            b"\x1b[97;1:3u",
        ),
        (
            "kitty events: a text key repeats as text",
            b"\x1b[>3u",
            Stroke::Repeat,
            "a",
            b"a",
        ),
        ("f13", b"", Stroke::Press, "f13", b"\x1b[25~"),
        (
            "keypad plus, kitty",
            b"\x1b[>1u",
            Stroke::Press,
            "add",
            b"\x1b[57413u",
        ),
    ];
    for (what, setup, stroke, key, want) in rows {
        let mut t = Term::new(20, 3, 10, Replies::Drop).unwrap();
        t.feed(setup);
        let text = (key.len() == 1).then_some(*key);
        let got = t
            .encode_stroke(*stroke, key, Mods::default(), text)
            .unwrap();
        assert_eq!(
            got,
            want.to_vec(),
            "{what}: {:?}",
            String::from_utf8_lossy(&got)
        );
    }
}

#[test]
fn looking_back_shows_the_row_under_the_screen() {
    // (scroll by, rows drawn, rows after the screen's own, the last row's text)
    let rows: &[(isize, usize, u16, &str)] = &[(0, 3, 0, "9"), (-2, 4, 1, "8")];
    for (by, drawn, below, last) in rows {
        let mut t = Term::new(10, 3, 100, Replies::Drop).unwrap();
        t.feed(b"0\r\n1\r\n2\r\n3\r\n4\r\n5\r\n6\r\n7\r\n8\r\n9");
        t.scroll(*by).unwrap();
        let f = t.frame().unwrap().unwrap();
        assert_eq!((f.rows.len(), f.below), (*drawn, *below), "scrolled {by}");
        assert_eq!(
            f.rows.last().unwrap()[0].text.trim(),
            *last,
            "scrolled {by}"
        );
    }
}

#[test]
fn double_click_words_end_where_told() {
    use scute_vt::keys::Mods;
    use scute_vt::{Pointer, Press, Surface};
    let surface = Surface {
        cell_w: 10.,
        cell_h: 20.,
        width: 200.,
        height: 40.,
    };
    let rows: &[(&str, &str)] = &[
        (" ", "src/main.rs:12"),
        (" /:", "main.rs"),
        (" .", "src/main"),
    ];
    for (breaks, want) in rows {
        let mut t = Term::new(20, 2, 10, Replies::Drop).unwrap();
        t.set_selecting(breaks, std::time::Duration::from_millis(500))
            .unwrap();
        t.feed(b"src/main.rs:12");
        let at = (55., 10.);
        for what in [Pointer::Down(Press::Left), Pointer::Up(Press::Left)].repeat(2) {
            t.pointer(what, at, Mods::default(), surface).unwrap();
        }
        assert_eq!(
            t.selected_text().unwrap().as_deref(),
            Some(*want),
            "{breaks:?}"
        );
    }
}

#[test]
fn sixel_decodes() {
    use scute_vt::pictures::sixel;
    // (what, data after `q`, size, pixels to check as (x, y, rgba))
    type Row = (
        &'static str,
        &'static [u8],
        (u32, u32),
        Vec<(usize, usize, [u8; 4])>,
    );
    let red = [255, 0, 0, 255];
    let rows: Vec<Row> = vec![
        (
            "one column, all six",
            b"#1;2;100;0;0#1~",
            (1, 6),
            vec![(0, 0, red), (0, 5, red)],
        ),
        (
            "top pixel only: as tall as drawn",
            b"#1;2;100;0;0#1@",
            (1, 1),
            vec![(0, 0, red)],
        ),
        ("repeat", b"#1;2;100;0;0#1!3@", (3, 1), vec![(2, 0, red)]),
        (
            "next band, raster size",
            b"\"1;1;2;12#1;2;100;0;0#1@-$?@",
            (2, 12),
            vec![(0, 0, red), (1, 6, red), (0, 6, [0; 4])],
        ),
        (
            "default palette",
            b"#2~",
            (1, 6),
            vec![(0, 0, [204, 33, 33, 255])],
        ),
    ];
    for (what, data, size, checks) in rows {
        let (w, h, rgba) = sixel(data).unwrap();
        assert_eq!((w, h), size, "{what}");
        for (x, y, want) in checks {
            let at = (y * w as usize + x) * 4;
            assert_eq!(rgba[at..at + 4], want, "{what} at {x},{y}");
        }
    }
    assert_eq!(sixel(b""), None, "nothing drawn");
    // Untrusted repeat counts and raster claims are rejected before expanding/allocating.
    assert_eq!(sixel(b"!4294967295~"), None, "repeat bomb");
    assert_eq!(sixel(b"!999999999999999999999~"), None, "saturating repeat");
    assert_eq!(
        sixel(b"\"1;1;4294967295;4294967295#1~"),
        None,
        "raster bomb"
    );
    assert_eq!(sixel(b"\"1;1;8192;8193#1~"), None, "over the pixel cap");
    assert_eq!(sixel(&b"!16384?$".repeat(1 << 17)), None, "blank repeats");
    assert_eq!(sixel(b"\"1;1;16777216;1#1@"), None, "over the side cap");
    // `$` and `-` rewind or advance without growing the picture, so what is painted is capped, not just its size.
    for (what, unit) in [
        ("rewind bomb", &b"!16384~$"[..]),
        ("band bomb", b"!16384~-"),
    ] {
        assert_eq!(sixel(&unit.repeat(200)), None, "{what}");
    }
    assert!(
        sixel(&b"#1;2;100;0;0#1!4~$#2!4~$".repeat(3)).is_some(),
        "overdraw within the cap"
    );
}

#[test]
fn scanner_gives_up_on_a_long_head_and_resets_clean() {
    // A DCS head with endless parameter digits passes through instead of buffering forever.
    let mut input = b"\x1bP".to_vec();
    input.extend(std::iter::repeat_n(b'0', 5000));
    input.extend_from_slice(b"q#0~\x1b\\after");
    let (bytes, sigs) = scan_all(None, &[&input]);
    assert_eq!(
        bytes, input,
        "held bytes handed back, the rest streamed through"
    );
    assert!(sigs.is_empty());
    // Reset drops an unterminated sequence instead of splicing the next stream into it.
    let mut s = Scanner::new(None);
    assert!(
        s.push(b"a\x1b]7337;kind=image")
            .iter()
            .all(|p| matches!(p, Piece::Bytes(_)))
    );
    s.reset();
    let pieces = s.push(b"\x1b]7337;kind=web\x07");
    assert_eq!(
        pieces,
        vec![Piece::Signal {
            kind: Kind::Scee,
            body: b"kind=web".to_vec()
        }]
    );
}

#[test]
fn other_protocols_become_kitty_pictures() {
    const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAIAAAABCAYAAAD0In+KAAAAEUlEQVR4nGNgYPj///9/hv8AEvYE/C576RMAAAAASUVORK5CYII=";
    // (what, bytes, the pictures placed as (col, row, cells wide), first pixel)
    // A real PNG header that claims 40000 x 40000 pixels.
    const BOMB: &str = "iVBORw0KGgoAAAANSUhEUgAAnEAAAJxACAYAAABRDA4FAAAAC0lEQVR4nGNggAEAAAoAAX+AdF4AAAAASUVORK5CYII=";
    let iterm = |args: &str| format!("ab\x1b]1337;File={args}:{PNG}\x07").into_bytes();
    let rows: Vec<(&str, Vec<u8>, Vec<(i32, i32, u32)>, Option<[u8; 4]>)> = vec![
        (
            "iterm inline",
            iterm("inline=1"),
            vec![(2, 0, 2)],
            Some([0, 0, 255, 255]),
        ),
        (
            "iterm 4 cells wide",
            iterm("inline=1;width=4"),
            vec![(2, 0, 32)],
            Some([0, 0, 255, 255]),
        ),
        (
            "iterm png claiming 40000x40000 is refused",
            format!("ab\x1b]1337;File=inline=1:{BOMB}\x07").into_bytes(),
            vec![],
            None,
        ),
        (
            "iterm not inline is a download",
            iterm("name=eA=="),
            vec![],
            None,
        ),
        (
            "sixel with parameters",
            b"ab\x1bP0;1;0q#1;2;100;0;0#1~~\x1b\\".to_vec(),
            vec![(2, 0, 2)],
            Some([255, 0, 0, 255]),
        ),
        ("other DCS passes", b"\x1bP$qm\x1b\\".to_vec(), vec![], None),
    ];
    for (what, bytes, want, first) in rows {
        let mut t = Term::new(20, 4, 10, Replies::Drop).unwrap();
        t.resize(20, 4, 8, 16).unwrap();
        t.feed(&bytes);
        let pics = t.pictures().unwrap();
        let got: Vec<_> = pics.iter().map(|p| (p.col, p.row, p.size.0)).collect();
        assert_eq!(got, want, "{what}");
        let px = pics
            .first()
            .and_then(|p| t.picture_rgba(p.id, (0, 0, 1, 1)))
            .map(|(_, _, px)| [px[0], px[1], px[2], px[3]]);
        assert_eq!(px, first, "{what}");
    }
}

/// A click is told to the program at the cell it is over, also when a cell is a fraction of a pixel wide (9.6 px
/// at 1.25x): far along a row it must not drift.
#[test]
fn a_click_lands_on_its_cell_at_any_scale() {
    use scute_vt::keys::Mods;
    use scute_vt::{Pointer, Press, Surface};
    // (name, cell width, cell height, column, row)
    let rows = [
        ("whole cells", 10., 20., 100u16, 30u16),
        ("1.25x", 9.6, 20.8, 100, 30),
        ("1.5x", 8.666, 18.666, 149, 39),
        ("first cell", 9.6, 20.8, 0, 0),
    ];
    for (name, w, h, col, row) in rows {
        let surface = Surface {
            cell_w: w,
            cell_h: h,
            width: w * 150.,
            height: h * 40.,
        };
        let mut t = Term::new(150, 40, 100, Replies::Drop).unwrap();
        t.feed(b"\x1b[?1000h\x1b[?1006h");
        let at = ((f32::from(col) + 0.5) * w, (f32::from(row) + 0.5) * h);
        let sent = t
            .pointer(Pointer::Down(Press::Left), at, Mods::default(), surface)
            .unwrap();
        let want = format!("\x1b[<0;{};{}M", col + 1, row + 1);
        assert_eq!(String::from_utf8_lossy(&sent), want, "{name}");
    }
}

#[test]
fn a_half_open_sequence_does_not_outlive_its_stream() {
    // (what, how the stream ends)
    type End = fn(&mut Term);
    let rows: [(&str, End); 2] = [("new nonce", |t| t.set_nonce(7)), ("reset", |t| t.reset())];
    for (what, end) in rows {
        let mut t = Term::new(20, 3, 10, Replies::Drop).unwrap();
        t.feed(b"\x1b]7337;kind=im");
        end(&mut t);
        t.feed(b"ab");
        assert_eq!(t.row_text(0), "ab", "{what}");
    }
}

#[test]
fn a_wheel_step_lands_on_its_cell_at_any_scale() {
    use scute_vt::Surface;
    // (name, cell width, cell height, column, row)
    let rows = [
        ("whole cells", 10., 20., 100u16, 30u16),
        ("1.25x", 9.6, 20.8, 100, 30),
        ("1.5x", 8.666, 18.666, 149, 39),
    ];
    for (name, w, h, col, row) in rows {
        let surface = Surface {
            cell_w: w,
            cell_h: h,
            width: w * 150.,
            height: h * 40.,
        };
        let mut t = Term::new(150, 40, 100, Replies::Drop).unwrap();
        t.feed(b"\x1b[?1000h\x1b[?1006h");
        let at = ((f32::from(col) + 0.5) * w, (f32::from(row) + 0.5) * h);
        let sent = t.encode_wheel(true, at, surface).unwrap().unwrap();
        let want = format!(
            "\x1b[<64;{c};{r}M\x1b[<64;{c};{r}m",
            c = col + 1,
            r = row + 1
        );
        assert_eq!(String::from_utf8_lossy(&sent), want, "{name}");
    }
}

/// A snapshot's records as (tag, start, end) offsets, read the way the format frames them.
fn records(stream: &[u8]) -> Vec<(u16, usize, usize)> {
    let mut at = 10;
    let mut out = Vec::new();
    while at < stream.len() {
        let len = u32::from_le_bytes(stream[at + 2..at + 6].try_into().unwrap()) as usize;
        out.push((
            u16::from_le_bytes([stream[at], stream[at + 1]]),
            at,
            at + 10 + len,
        ));
        at += 10 + len;
    }
    out
}

fn snapshot_stream() -> Vec<u8> {
    let mut source = libghostty_vt::Terminal::new(30, 6).unwrap();
    source.vt_write(b"before one\r\nbefore two\r\n");
    let mut stream = Vec::new();
    source.encode_snapshot(&mut stream).unwrap();
    stream
}

#[test]
fn a_snapshot_is_read_once_and_bad_ones_are_dropped_with_a_reason() {
    use scute_vt::SnapshotFault::{Corrupt, RecordTooLarge, TooLarge, Version};
    let good = snapshot_stream();
    let bounds = records(&good);
    let (finish, finish_end) = {
        let f = bounds.last().unwrap();
        (f.1, f.2)
    };
    assert_eq!(
        (bounds.last().unwrap().0, finish_end),
        (6, good.len()),
        "FINISH ends it"
    );
    let text = |t: &Term| (0..3).map(|r| t.row_text(r)).collect::<Vec<_>>();
    let after = b"after\r\n";
    let with_tail = |mut v: Vec<u8>| {
        v.extend_from_slice(after);
        v
    };
    let record = |tag: u16, len: u32| {
        let mut r = tag.to_le_bytes().to_vec();
        r.extend_from_slice(&len.to_le_bytes());
        r.extend_from_slice(&[0; 4]);
        r
    };
    let mut bad_version = good.clone();
    bad_version[8] = 2;
    let mut bad_crc = good.clone();
    bad_crc[finish_end - 1] ^= 1;
    // Too big to hold, but whole: passed over record by record, none of it shown, what follows FINISH is.
    let mut oversized = good[..10].to_vec();
    oversized.extend(record(3, 16 << 20 | 1));
    oversized.extend(vec![b'x'; 16 << 20 | 1]);
    oversized.extend(record(6, 0));
    let mut total = good[..10].to_vec();
    for _ in 0..5 {
        total.extend(record(3, 15 << 20));
        total.extend(vec![b'x'; 15 << 20]);
    }
    total.extend(record(6, 0));
    let restored = ["before one", "before two", "after"];
    // (what, stream, the rows after, or None when only the bytes that follow a fault may show, fault)
    // A wrong version has no framing we can read, so only bytes that come later may show; every other fault ends at
    // FINISH, so what follows it is exact.
    type Row = (
        &'static str,
        Vec<u8>,
        Option<[&'static str; 3]>,
        Option<scute_vt::SnapshotFault>,
    );
    let rows: Vec<Row> = vec![
        ("whole", with_tail(good.clone()), Some(restored), None),
        (
            "not a snapshot",
            b"GHOSTX hi\r\nthere".to_vec(),
            Some(["GHOSTX hi", "there", ""]),
            None,
        ),
        ("bad version", with_tail(bad_version), None, Some(Version)),
        (
            "flipped CRC at FINISH",
            with_tail(bad_crc),
            Some(["after", "", ""]),
            Some(Corrupt),
        ),
        (
            "record over its cap",
            with_tail(oversized),
            Some(["after", "", ""]),
            Some(RecordTooLarge),
        ),
        (
            "total over its cap",
            with_tail(total),
            Some(["after", "", ""]),
            Some(TooLarge),
        ),
    ];
    for (what, stream, want, fault) in rows {
        // Cut in the envelope, in and around the first record header, near the end, and (small ones) at every
        // record boundary and one byte either side.
        let n = stream.len();
        let mut cuts: Vec<usize> = vec![0, 1, 9, 10, 11, 15, 20, 21, n / 2, n - 9, n - 8, n];
        if n < 1 << 20 {
            cuts.extend(
                bounds
                    .iter()
                    .flat_map(|b| [b.1.saturating_sub(1), b.1, b.1 + 1]),
            );
        }
        for cut in cuts.into_iter().filter(|c| *c <= stream.len()) {
            let mut t = Term::new(30, 6, 100, Replies::Drop).unwrap();
            t.feed(&stream[..cut]);
            t.feed(&stream[cut..]);
            match want {
                Some(rows) => assert_eq!(text(&t), rows, "{what}: cut at {cut}"),
                None => assert!(!text(&t)[0].contains("before"), "{what}: cut at {cut}"),
            }
            assert_eq!(t.take_snapshot_fault(), fault, "{what}: cut at {cut}");
            assert_eq!(t.take_snapshot_fault(), None, "{what}: said once");
        }
    }
    // Byte by byte through a good snapshot decodes once, at the end.
    let mut t = Term::new(30, 6, 100, Replies::Drop).unwrap();
    for b in with_tail(good.clone()) {
        t.feed(&[b]);
    }
    assert_eq!(text(&t), restored, "byte by byte");
    // A new stream (nonce) mid-snapshot throws the half away and waits for the next one.
    let mut t = Term::new(30, 6, 100, Replies::Drop).unwrap();
    t.feed(&good[..finish]);
    t.set_nonce(9);
    t.feed(&with_tail(good.clone()));
    assert_eq!(text(&t), restored, "nonce mid-snapshot");
    assert_eq!(t.take_snapshot_fault(), None);
    // A new stream over a screen in use: a snapshot that can't be taken leaves none of the old screen.
    let mut bad = good;
    bad[finish_end - 1] ^= 1;
    t.set_nonce(10);
    t.feed(&with_tail(bad));
    assert_eq!(text(&t), ["after", "", ""], "fault over an old screen");
}
