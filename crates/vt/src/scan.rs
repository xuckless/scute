//! Pulls the sequences Scute acts on out of a terminal byte stream, wherever the chunks break.
//! Everything else passes through untouched, in order, for libghostty.

/// A sequence Scute reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Rex's own message (`ESC _ rex1;<nonce>;<json> ESC \`), JSON body. Only with the stream's nonce.
    Rex,
    /// Ours: `OSC 7337 ; key=value:… ST`, from `scee` and adapters.
    Scee,
    /// Shell integration, `OSC 133 ; A|B|C|D… ST`.
    Prompt,
    /// Program status, `OSC 7501 ; key=value:… ST` (Rex reports it too; the local backend reads it here).
    Status,
    /// An iTerm2 inline file, `OSC 1337 ; File=… ST`: shown as a Kitty picture.
    Iterm,
    /// A Sixel picture, `DCS <params> q <data> ST`: shown as a Kitty picture. Its parameters are dropped.
    Sixel,
    /// The screen erased, `CSI 2 J` (`clear`, Ctrl+L): what was shown on its rows goes with them.
    Erased,
}

/// Whether libghostty also gets the sequence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Route {
    /// Only Scute reads it.
    Own,
    /// Scute reads it and libghostty gets it as well (it keeps its own prompt marks).
    Tee,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Intro {
    Osc,
    Apc,
    Dcs,
    /// Ends at its final byte, which is the last of its name: it has no body.
    Csi,
}

/// Every sequence we read is a row here: introducer, the prefix that names it (a DCS's numeric parameters are
/// skipped), what to do, and the most its body may hold before we give up on it and pass it through instead.
/// Add a row, not a branch.
const ROUTES: &[(Intro, &[u8], Kind, Route, usize)] = &[
    (Intro::Apc, b"rex1;", Kind::Rex, Route::Own, 1 << 20),
    (Intro::Osc, b"7337;", Kind::Scee, Route::Own, 1 << 20),
    (Intro::Osc, b"133;", Kind::Prompt, Route::Tee, 1 << 20),
    (Intro::Osc, b"7501;", Kind::Status, Route::Tee, 1 << 20),
    (Intro::Osc, b"1337;File=", Kind::Iterm, Route::Own, 64 << 20),
    (Intro::Dcs, b"q", Kind::Sixel, Route::Own, 64 << 20),
    (Intro::Csi, b"2J", Kind::Erased, Route::Tee, 0),
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Piece {
    Bytes(Vec<u8>),
    Signal { kind: Kind, body: Vec<u8> },
}

#[derive(Debug)]
enum State {
    Ground,
    /// Saw ESC.
    Esc,
    /// Inside `ESC ]` or `ESC _`, still reading the name.
    Head {
        intro: Intro,
        name: Vec<u8>,
    },
    /// Reading the body of a sequence we read; `esc` is a pending ESC that may start ST.
    Body {
        intro: Intro,
        row: usize,
        body: Vec<u8>,
        esc: bool,
    },
}

#[derive(Debug)]
pub struct Scanner {
    state: State,
    /// The data connection's nonce; `None` drops every Rex message (a program printed it).
    pub nonce: Option<u64>,
}

const ESC: u8 = 0x1b;
const BEL: u8 = 0x07;
const CAN: u8 = 0x18;
const SUB: u8 = 0x1a;

/// The longest head we will hold: the longest route prefix (10) plus generous DCS parameters.
const HEAD_MAX: usize = 64;

fn intro_byte(intro: Intro) -> u8 {
    match intro {
        Intro::Osc => b']',
        Intro::Apc => b'_',
        Intro::Dcs => b'P',
        Intro::Csi => b'[',
    }
}

impl Scanner {
    pub fn new(nonce: Option<u64>) -> Self {
        Self {
            state: State::Ground,
            nonce,
        }
    }

    /// Back to Ground: a new stream (nonce change, reset, snapshot restore) must not splice its bytes
    /// into a sequence the old stream left unterminated.
    pub fn reset(&mut self) {
        self.state = State::Ground;
    }

    /// Split `input` into pass-through bytes and signals, in stream order. State carries over to the next call.
    pub fn push(&mut self, input: &[u8]) -> Vec<Piece> {
        let mut out = Out(Vec::new());
        let mut rest = input;
        while let Some(&b) = rest.first() {
            // Plain text, nearly all of a stream, passes whole up to the next ESC.
            let plain = match self.state {
                State::Ground => memchr::memchr(ESC, rest).unwrap_or(rest.len()),
                State::Esc | State::Head { .. } | State::Body { .. } => 0,
            };
            if plain > 0 {
                out.bytes(&rest[..plain]);
                rest = &rest[plain..];
            } else {
                self.step(b, &mut out);
                rest = &rest[1..];
            }
        }
        out.0
    }

    fn step(&mut self, b: u8, out: &mut Out) {
        let state = std::mem::replace(&mut self.state, State::Ground);
        self.state = match state {
            State::Ground if b == ESC => State::Esc,
            State::Ground => {
                out.bytes(&[b]);
                State::Ground
            }
            State::Esc => match b {
                b']' => State::Head {
                    intro: Intro::Osc,
                    name: Vec::new(),
                },
                b'_' => State::Head {
                    intro: Intro::Apc,
                    name: Vec::new(),
                },
                b'P' => State::Head {
                    intro: Intro::Dcs,
                    name: Vec::new(),
                },
                b'[' => State::Head {
                    intro: Intro::Csi,
                    name: Vec::new(),
                },
                ESC => {
                    out.bytes(&[ESC]);
                    State::Esc
                }
                _ => {
                    out.bytes(&[ESC, b]);
                    State::Ground
                }
            },
            State::Head { intro, mut name } => {
                // A head longer than every route's prefix + DCS params can never match; hand the held
                // bytes back rather than buffer (and re-filter) without bound.
                if name.len() >= HEAD_MAX {
                    out.bytes(&[ESC, intro_byte(intro)]);
                    out.bytes(&name);
                    self.state = State::Ground;
                    return self.step(b, out);
                }
                name.push(b);
                let params = |c: &u8| intro == Intro::Dcs && (c.is_ascii_digit() || *c == b';');
                let named = || name.iter().filter(|c| !params(c));
                let len = named().count();
                let candidate = ROUTES
                    .iter()
                    .position(|r| r.0 == intro && r.1.iter().take(len).eq(named()));
                match candidate.map(|row| (row, ROUTES[row].1.len() == len)) {
                    Some((row, true)) if intro == Intro::Csi => {
                        self.finish(intro, row, Vec::new(), false, out);
                        State::Ground
                    }
                    Some((row, true)) if len > 0 => State::Body {
                        intro,
                        row,
                        body: Vec::new(),
                        esc: false,
                    },
                    Some(_) => State::Head { intro, name },
                    None => {
                        // Not ours: hand back what we held and read the breaking byte afresh.
                        name.pop();
                        out.bytes(&[ESC, intro_byte(intro)]);
                        out.bytes(&name);
                        self.state = State::Ground;
                        return self.step(b, out);
                    }
                }
            }
            State::Body {
                intro,
                row,
                mut body,
                esc,
            } => {
                // BEL ends OSC only; APC and DCS end at ST, so a BEL inside them is body, not terminator.
                let end = (esc && b == b'\\') || (!esc && b == BEL && intro == Intro::Osc);
                // Like a real terminal's parser: CAN, SUB and an ESC that is not ST cancel the string, and the
                // byte is read again from Ground (`ESC [` opens a CSI). A body over its row's cap is given up
                // the same way. Either hands the held bytes back, in order, for libghostty to read.
                let abort = matches!(b, CAN | SUB) || (esc && b != b'\\');
                if end {
                    self.finish(intro, row, body, b == BEL, out);
                    State::Ground
                } else if abort || body.len() >= ROUTES[row].4 {
                    out.bytes(&[ESC, intro_byte(intro)]);
                    out.bytes(ROUTES[row].1);
                    out.bytes(&body);
                    self.state = State::Ground;
                    if esc {
                        self.step(ESC, out);
                    }
                    return self.step(b, out);
                } else if b == ESC {
                    State::Body {
                        intro,
                        row,
                        body,
                        esc: true,
                    }
                } else {
                    body.push(b);
                    State::Body {
                        intro,
                        row,
                        body,
                        esc: false,
                    }
                }
            }
        };
    }

    fn finish(&self, intro: Intro, row: usize, body: Vec<u8>, bel: bool, out: &mut Out) {
        let (_, name, kind, route, _) = ROUTES[row];
        if route == Route::Tee {
            out.bytes(&[ESC, intro_byte(intro)]);
            out.bytes(name);
            out.bytes(&body);
            out.bytes(match (intro, bel) {
                (Intro::Csi, _) => b"",
                (Intro::Osc | Intro::Apc | Intro::Dcs, true) => &[BEL],
                (Intro::Osc | Intro::Apc | Intro::Dcs, false) => b"\x1b\\",
            });
        }
        let body = match kind {
            Kind::Rex => match self.rex_body(&body) {
                Some(json) => json.to_vec(),
                None => return,
            },
            _ => body,
        };
        out.0.push(Piece::Signal { kind, body });
    }

    /// `<nonce>;<json>` → the JSON, if the nonce is this stream's.
    fn rex_body<'a>(&self, body: &'a [u8]) -> Option<&'a [u8]> {
        let split = body.iter().position(|&c| c == b';')?;
        let nonce: u64 = std::str::from_utf8(&body[..split]).ok()?.parse().ok()?;
        (Some(nonce) == self.nonce).then_some(&body[split + 1..])
    }
}

struct Out(Vec<Piece>);
impl Out {
    fn bytes(&mut self, b: &[u8]) {
        if b.is_empty() {
            return;
        }
        match self.0.last_mut() {
            Some(Piece::Bytes(v)) => v.extend_from_slice(b),
            _ => self.0.push(Piece::Bytes(b.to_vec())),
        }
    }
}

/// `key=value:key=value`, the field list OSC 7501 uses and OSC 7337 copies. Values never hold `:`
/// (text is base64), so a plain split is the whole parser.
pub fn fields(body: &[u8]) -> Vec<(String, String)> {
    String::from_utf8_lossy(body)
        .split(':')
        .filter_map(|kv| {
            kv.split_once('=')
                .map(|(k, v)| (k.to_owned(), v.to_owned()))
        })
        .collect()
}
