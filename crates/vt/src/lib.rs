//! One terminal: libghostty-vt parses the bytes, Scute's own sequences come out as signals, the renderer gets
//! rows of styled runs. libghostty types are `!Send`, so a `Term` lives on the thread that draws it.

pub mod keys;
pub mod links;
pub mod pictures;
pub mod scan;

use libghostty_vt::color::{Palette, Rgb as GhosttyRgb};
use libghostty_vt::effect::{
    ClipboardLocation, ClipboardMime, ClipboardRead, ClipboardReadError, ClipboardReplyContent,
    ClipboardWrite, ClipboardWriteError, DesktopNotification, OnBell, OnClipboardRead,
    OnClipboardWrite, OnColorScheme, OnDesktopNotification, OnProgressReport, OnPtyWrite,
    OnPwdChanged, OnRenderHold, OnSize, OnTitleChanged, OnXtversion, ProgressReport, ProgressState,
    Replied,
};
use libghostty_vt::fmt::{Format, Formatter};
use libghostty_vt::focus::Event as FocusEvent;
use libghostty_vt::grid_ref::TrackedGridRef;
use libghostty_vt::key::{Action, Encoder, Event, Mods as GhosttyMods};
use libghostty_vt::kitty::graphics::ImageFormat;
use libghostty_vt::mode::Mode;
use libghostty_vt::mouse::{
    Action as MouseAction, Button, Encoder as MouseEncoder, EncoderSize, Event as MouseEvent,
    Position,
};
use libghostty_vt::paste::{Options as PasteOptions, Source as PasteSource};
use libghostty_vt::point::{Coordinate, Point, Space};
use libghostty_vt::render::{
    CellIterator, Dirty, ImageIterator, ImageLayer, ImageProtocol, RowIterator,
};
use libghostty_vt::report::{ColorScheme, SizeReportSize};
use libghostty_vt::screen::{CellWide, Screen};
use libghostty_vt::search::{MatchBuffer, Search};
use libghostty_vt::selection::gesture::{
    Autoscroll, AutoscrollTickEvent, DragEvent, Geometry, Gesture, PressEvent, ReleaseEvent,
};
use libghostty_vt::snapshot::Decoder;
use libghostty_vt::style::{StyleColor, Underline};
use libghostty_vt::terminal::{CompressionMode, CursorStyle, ScrollViewport};

/// libghostty's underline styles as ours.
const LINES: &[(Underline, Line)] = &[
    (Underline::None, Line::None),
    (Underline::Single, Line::Single),
    (Underline::Double, Line::Double),
    (Underline::Curly, Line::Curly),
    (Underline::Dotted, Line::Dotted),
    (Underline::Dashed, Line::Dashed),
];
use libghostty_vt::{RenderState, Terminal};
use scan::{Kind, Piece, Scanner};

pub use libghostty_vt::Error;
pub use libghostty_vt::key::OptionAsAlt;
pub use libghostty_vt::mouse::Shape;
pub type Result<T> = std::result::Result<T, Error>;

/// Where `word` stands in `line`, in chars, set off by blanks: not the same letters inside the prompt
/// (`~/scee $ scee x`).
pub fn word_col(line: &str, word: &str) -> Option<usize> {
    let blank = |c: Option<char>| c.is_none_or(char::is_whitespace);
    let found = line.match_indices(word).find(|(at, word)| {
        blank(line[..*at].chars().next_back()) && blank(line[at + word.len()..].chars().next())
    });
    found.map(|(at, _)| line[..at].chars().count())
}

/// Who answers the program's queries (device attributes, cursor reports). A Rex server answers for its own
/// terminals, so a client that answered too would send every reply twice.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Replies {
    Send,
    Drop,
}

/// A sequence Scute reads, and the screen row it arrived on (counted from the top of the scrollback). For
/// `Kind::Erased` the row is the erased screen's top one instead: what stood there or below is gone, however far
/// later output has moved it since.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Signal {
    pub kind: Kind,
    pub body: Vec<u8>,
    pub row: u32,
    pub col: u16,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rgb(pub u8, pub u8, pub u8);
impl From<GhosttyRgb> for Rgb {
    fn from(c: GhosttyRgb) -> Self {
        Rgb(c.r, c.g, c.b)
    }
}

/// How a run of cells looks. Colours are resolved; `None` means the terminal's default.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Look {
    pub fg: Option<Rgb>,
    pub bg: Option<Rgb>,
    pub bold: bool,
    pub italic: bool,
    pub faint: bool,
    pub underline: Line,
    /// The underline's own colour (SGR 58); `None` draws it in the text's.
    pub underline_color: Option<Rgb>,
    pub strike: bool,
    pub overline: bool,
    pub blink: bool,
    pub inverse: bool,
    pub invisible: bool,
}

/// An underline's style (SGR 4:n).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Line {
    #[default]
    None,
    Single,
    Double,
    Curly,
    Dotted,
    Dashed,
}

/// Cells in one row that share a look, starting at `col`. A wide character is its own run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Run {
    pub col: u16,
    pub cols: u16,
    pub text: String,
    pub look: Look,
    /// One cell: a wide character or a grapheme cluster, drawn whole; otherwise a cell per character.
    pub whole: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CursorShape {
    Block,
    Bar,
    Underline,
    Hollow,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cursor {
    pub col: u16,
    pub row: u16,
    pub shape: CursorShape,
    pub blinking: bool,
    /// The program is asking for a password here (the terminal saw echo turned off at a prompt).
    pub password: bool,
}

/// A pointer button, as the terminal knows them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    Left,
    Middle,
    Right,
}

/// What the pointer did over the grid, at a point in surface pixels from the grid's top-left corner.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pointer {
    Down(Press),
    Up(Press),
    Move,
}

/// A cell's side in the space libghostty is given the pointer in.
const CELL: f32 = 64.;

/// The point and the grid scaled so a cell is exactly `CELL` units. libghostty counts cells in whole pixels, and ours
/// are fractions of one at any scale but 1 (9.6 px wide at 1.25x): cut down to 9, a click a hundred columns along
/// was told to the program six columns off, and a button took several tries to hit.
fn whole(at: (f32, f32), s: Surface) -> ((f32, f32), Surface) {
    let (kx, ky) = (
        CELL / s.cell_w.max(f32::MIN_POSITIVE),
        CELL / s.cell_h.max(f32::MIN_POSITIVE),
    );
    let surface = Surface {
        cell_w: CELL,
        cell_h: CELL,
        width: s.width * kx,
        height: s.height * ky,
    };
    ((at.0 * kx, at.1 * ky), surface)
}

/// The grid's size in surface pixels: a cell, and the whole grid.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Surface {
    pub cell_w: f32,
    pub cell_h: f32,
    pub width: f32,
    pub height: f32,
}

/// What to draw: the visible rows, the default colours and the cursor.
#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    pub cols: u16,
    pub rows: Vec<Vec<Run>>,
    /// A full-screen program has the screen (the alternate one), not the shell.
    pub alternate: bool,
    pub fg: Rgb,
    pub bg: Rgb,
    pub cursor: Option<Cursor>,
    pub cursor_color: Option<Rgb>,
    /// Each row's selected columns, both ends included.
    pub selected: Vec<Option<(u16, u16)>>,
    /// Rows after the screen's own in `rows` (one while looking back), for scrolling by pixels: the view can
    /// stand part of a row lower, the next one showing under it.
    pub below: u16,
}

/// Something the program asked for that the app acts on: drained with `Term::take_news` after each feed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum News {
    /// The title or the working directory changed (OSC 0/2, OSC 7).
    Named,
    /// BEL.
    Bell,
    /// A desktop notification (OSC 9, OSC 777).
    Notify { title: String, body: String },
    /// Progress (OSC 9;4): a percentage, `None` for busy without one; `Done` when it's gone; `Failed`, `Paused`.
    Progress(Progress),
    /// Text a program put on the clipboard (OSC 52 and kin), with trust's leave: `primary` for the selection one.
    Copy { text: String, primary: bool },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Progress {
    Busy(Option<u8>),
    Failed(Option<u8>),
    Paused(Option<u8>),
    Done,
}

/// Whether a program may do something the person is asked about (trust.json `clipboard_write`, `clipboard_read`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Leave {
    Allow,
    #[default]
    Deny,
}

/// A scrollback held back by its rows alone. libghostty's own default for bytes is 10,000, a few hundred rows.
pub const NO_BYTE_LIMIT: usize = usize::MAX;

/// How a terminal is set up, kept so a terminal restored from a snapshot is set up the same as a new one.
#[derive(Clone, Debug, PartialEq)]
pub struct Setup {
    /// Most rows kept above the screen, and most bytes they may take: the limit reached first counts.
    pub scrollback: usize,
    pub scrollback_bytes: usize,
    /// The program's default colours: ink, ground, cursor, the 16 ANSI colours.
    pub colors: Option<(Rgb, Rgb, Rgb, [Rgb; 16])>,
    pub dark: bool,
    pub writes: Leave,
    pub reads: Leave,
    /// The name programs see in TERM-style queries (XTGETTCAP).
    pub terminfo: String,
    /// Most bytes Kitty graphics images may take; 0 turns the protocol off.
    pub images: u64,
    /// Which Option keys type as Alt on a Mac.
    pub option_as_alt: OptionAsAlt,
}

impl Default for Setup {
    fn default() -> Self {
        Self {
            scrollback: 10_000,
            scrollback_bytes: NO_BYTE_LIMIT,
            colors: None,
            dark: true,
            writes: Leave::Deny,
            reads: Leave::Deny,
            terminfo: "xterm-256color".into(),
            images: 320 << 20,
            option_as_alt: OptionAsAlt::False,
        }
    }
}

/// A Kitty graphics picture placed on screen (libghostty works out where): its image, where its top-left cell
/// is in the viewport (rows above the view are negative), the pixel offset inside that cell, its drawn size and
/// the part of the image shown, in terminal pixels (the cell size the terminal was given), and its stacking.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture {
    pub id: u32,
    /// Changes whenever the image's pixels do (animation frames too).
    pub generation: u64,
    pub col: i32,
    pub row: i32,
    pub offset: (u32, u32),
    pub size: (u32, u32),
    pub crop: (u32, u32, u32, u32),
    pub z: i32,
    /// Over the text, else under it.
    pub over_text: bool,
}

/// Where to move the view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scroll {
    Prompts(isize),
    Rows(isize),
    Row(usize),
    Top,
    Bottom,
}

/// What a paste did: bytes for the program, or nothing yet because the text could run commands and wants a yes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pasted {
    Bytes(Vec<u8>),
    Unsafe,
}

/// What libghostty hands back while it parses: our one effect handler, every effect we use registered on it.
struct Effects {
    /// Bytes for the program (query answers, paste). Kept only with `Replies::Send`: a Rex server answers its own.
    replies: Vec<u8>,
    keep_replies: bool,
    /// Since when the program has held the screen (mode 2026); drawing waits for it, a second at most.
    held: Option<std::time::Instant>,
    /// A paste is being written: its bytes are kept whoever answers queries.
    pasting: bool,
    size: SizeReportSize,
    dark: bool,
    writes: Leave,
    reads: Leave,
    /// The text last pasted: what a read carrying that paste event's grant gets.
    pasted: String,
    /// The system clipboard as the app last gave it (`Term::set_clip`): what a read allowed by trust gets.
    clip: String,
    news: Vec<News>,
}

impl Effects {
    fn new(keep_replies: bool, setup: &Setup) -> Self {
        Self {
            replies: Vec::new(),
            keep_replies,
            pasting: false,
            held: None,
            size: SizeReportSize {
                rows: 0,
                columns: 0,
                cell_width: 0,
                cell_height: 0,
            },
            dark: setup.dark,
            writes: setup.writes,
            reads: setup.reads,
            pasted: String::new(),
            clip: String::new(),
            news: Vec::new(),
        }
    }
}

impl OnPtyWrite for Effects {
    fn on_pty_write<'t>(&mut self, _: &'t Terminal<'_>, data: &'t [u8]) {
        if self.keep_replies || self.pasting {
            self.replies.extend_from_slice(data);
        }
    }
}
impl OnRenderHold for Effects {
    fn on_render_hold(&mut self, _: &Terminal<'_>, held: bool) {
        self.held = held.then(std::time::Instant::now);
    }
}
impl OnSize for Effects {
    fn on_size(&mut self, _: &Terminal<'_>) -> Option<SizeReportSize> {
        (self.size.columns > 0).then_some(self.size)
    }
}
impl OnColorScheme for Effects {
    fn on_color_scheme(&mut self, _: &Terminal<'_>) -> Option<ColorScheme> {
        Some(if self.dark {
            ColorScheme::Dark
        } else {
            ColorScheme::Light
        })
    }
}
impl OnXtversion for Effects {
    fn on_xtversion<'t>(&mut self, _: &'t Terminal<'_>) -> Option<&'t [u8]> {
        Some(concat!("Scute ", env!("CARGO_PKG_VERSION")).as_bytes())
    }
}
impl OnTitleChanged for Effects {
    fn on_title_changed(&mut self, _: &Terminal<'_>) {
        self.news.push(News::Named);
    }
}
impl OnPwdChanged for Effects {
    fn on_pwd_changed(&mut self, _: &Terminal<'_>) {
        self.news.push(News::Named);
    }
}
impl OnBell for Effects {
    fn on_bell(&mut self, _: &Terminal<'_>) {
        self.news.push(News::Bell);
    }
}
impl OnDesktopNotification for Effects {
    fn on_desktop_notification<'t>(&mut self, _: &'t Terminal<'_>, n: DesktopNotification<'t>) {
        let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
        self.news.push(News::Notify {
            title: text(n.title()),
            body: text(n.body()),
        });
    }
}
impl OnProgressReport for Effects {
    fn on_progress_report<'t>(&mut self, _: &'t Terminal<'_>, r: ProgressReport<'t>) {
        let pct = r.progress();
        let progress = match r.state() {
            Ok(ProgressState::Remove) => Progress::Done,
            Ok(ProgressState::Set) => Progress::Busy(pct),
            Ok(ProgressState::Indeterminate) => Progress::Busy(None),
            Ok(ProgressState::Error) => Progress::Failed(pct),
            Ok(ProgressState::Pause) => Progress::Paused(pct),
            _ => return,
        };
        self.news.push(News::Progress(progress));
    }
}
impl OnClipboardWrite for Effects {
    fn on_clipboard_write<'t>(
        &mut self,
        _: &'t Terminal<'_>,
        write: ClipboardWrite<'t>,
    ) -> Replied {
        if self.writes == Leave::Deny {
            return write.reply(Err(ClipboardWriteError::Denied)).finish();
        }
        let text = write
            .contents()
            .find(|c| c.mime.starts_with(b"text/plain"))
            .map(|c| String::from_utf8_lossy(c.data).into_owned());
        let Some(text) = text else {
            return write.reply(Err(ClipboardWriteError::Unsupported)).finish();
        };
        let primary = write.location() != ClipboardLocation::Standard;
        self.news.push(News::Copy { text, primary });
        write.reply(Ok(())).finish()
    }
}

/// A place in the grid that moves with its text through reflow, scrolling and scrollback trim (libghostty's
/// tracked grid reference). It is gone once its row is: trimmed off the top, cleared, or the terminal replaced.
pub struct Anchor(TrackedGridRef<'static>);

impl OnClipboardRead for Effects {
    /// A read after a paste event carries its grant (the person pasted); any other only when trust allows it.
    fn on_clipboard_read<'t>(&mut self, _: &'t Terminal<'_>, read: ClipboardRead<'t>) -> Replied {
        if !read.granted() && self.reads == Leave::Deny {
            return read.reply(Err(ClipboardReadError::Denied)).finish();
        }
        let text = if read.granted() {
            &self.pasted
        } else {
            &self.clip
        };
        read.reply(Ok(&[ClipboardReplyContent::new(
            b"text/plain",
            text.as_bytes(),
        )]))
        .finish()
    }
}

/// Where the stream is: a Rex stream opens with a Ghostty snapshot, held until it is whole.
/// Every (stage, bytes) pair is a branch of `Term::feed`; a new stage is a new arm there.
enum Stage {
    /// The first bytes, held until they show whether a snapshot comes (its envelope is whole).
    Awaiting(Vec<u8>),
    /// A snapshot arriving: the bytes so far, and `at`, the end of the last whole record. Nothing is decoded
    /// until the FINISH record is whole, so each byte is read once, however the stream is cut.
    Receiving {
        buf: Vec<u8>,
        at: usize,
    },
    /// A snapshot too big to hold, walked record by record without keeping any of it, so that none of its bytes
    /// reach the screen: `head` is a record header still arriving, `left` the payload bytes still to pass over.
    Skipping {
        head: Vec<u8>,
        left: usize,
    },
    Live,
}

/// Why a snapshot was thrown away. The screen then starts empty and Rex's live output fills it in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SnapshotFault {
    /// A record claims more than `MAX_RECORD` bytes.
    RecordTooLarge,
    /// The records add up to more than `MAX_SNAPSHOT` bytes.
    TooLarge,
    /// Not the format version we read.
    Version,
    /// The records are whole but libghostty refuses them (a bad checksum, order or payload).
    Corrupt,
}

/// What we hold of a snapshot: one record, and all of them together. Ghostty's own APC limit is 65 MiB.
const MAX_RECORD: usize = 16 << 20;
const MAX_SNAPSHOT: usize = 64 << 20;
const SNAPSHOT_MAGIC: &[u8] = b"GHOSTSNP";
/// The magic and the u16 version.
const ENVELOPE: usize = SNAPSHOT_MAGIC.len() + 2;
const SNAPSHOT_VERSION: u16 = 1;
/// A record starts with its u16 tag, u32 payload length and u32 CRC32C, little-endian. The tag that ends the
/// snapshot (ghostty `snapshot/record.zig`).
const RECORD_HEADER: usize = 10;
const TAG_FINISH: u16 = 6;

/// Pass over `bytes` of a snapshot we don't hold, record by record; at FINISH the stream is live again and the bytes
/// after it are output.
fn skip(mut head: Vec<u8>, mut left: usize, bytes: &[u8]) -> (Stage, Vec<u8>) {
    let mut i = 0;
    loop {
        let passed = left.min(bytes.len() - i);
        (i, left) = (i + passed, left - passed);
        let take = (RECORD_HEADER - head.len()).min(bytes.len() - i);
        head.extend_from_slice(&bytes[i..i + take]);
        i += take;
        if left > 0 || head.len() < RECORD_HEADER {
            return (Stage::Skipping { head, left }, Vec::new());
        }
        let tag = u16::from_le_bytes([head[0], head[1]]);
        left = u32::from_le_bytes([head[2], head[3], head[4], head[5]]) as usize;
        head.clear();
        if tag == TAG_FINISH {
            return (
                Stage::Live,
                bytes.get(i + left..).unwrap_or_default().to_vec(),
            );
        }
    }
}

pub struct Term {
    term: Terminal<'static>,
    render: RenderState<'static>,
    rows: RowIterator<'static>,
    cells: CellIterator<'static>,
    /// The rows last drawn: a row libghostty didn't mark dirty is reused, not read again.
    drawn: Vec<Vec<Run>>,
    /// The cursor last drawn: a cursor that only moved changes no row, yet is a new frame.
    drawn_cursor: Option<Cursor>,
    scanner: Scanner,
    replies: Replies,
    setup: Setup,
    stage: Stage,
    /// The last snapshot thrown away, until `take_snapshot_fault` hands it over.
    fault: Option<SnapshotFault>,
    /// The find bar's search over the scrollback, while it's open, and the matches read for drawing.
    search: Option<Search<'static>>,
    found: MatchBuffer,
    images: ImageIterator<'static>,
    keys: Encoder<'static>,
    mouse: MouseEncoder<'static>,
    pointer: MouseEvent<'static>,
    key: Event<'static>,
    /// Selection by pointer (Ghostty's gesture rules: one click a cell, two a word, three a line).
    gesture: Gesture<'static>,
    press: PressEvent<'static>,
    drag: DragEvent<'static>,
    release: ReleaseEvent<'static>,
    tick: AutoscrollTickEvent<'static>,
    /// Where the pointer was last, and with which keys held, for the autoscroll ticks.
    last: ((f32, f32), keys::Mods),
    /// The button held down, and whether its press began a selection (else the program got it).
    held: Option<(Press, bool)>,
    born: std::time::Instant,
}

/// The most rows a written link or a command line is followed over, each way: the pointer asks on every move.
const WRAP_REACH: u32 = 8;

/// What a shell's prompt (OSC 133 A) turns off: mouse reports (modes 9, 1000, 1002, 1003) and a held screen (2026). A
/// program killed before it could (Ctrl+C) leaves them on, and then every move of the mouse is typed at the shell,
/// which runs the pieces as commands. No shell asks for them at its prompt.
const PROMPT_ENDS: &[u8] = b"\x1b[?9;1000;1002;1003;2026l";

impl Term {
    pub fn new(cols: u16, rows: u16, scrollback: usize, replies: Replies) -> Result<Self> {
        // Kitty graphics PNGs decode with the bindings' own decoder, installed once per process.
        static PNG: libghostty_vt::sys::RustPngDecoder = libghostty_vt::sys::RustPngDecoder::new();
        static INSTALL: std::sync::Once = std::sync::Once::new();
        INSTALL.call_once(|| {
            let _ = libghostty_vt::sys::PNG_DECODER.install(&PNG);
        });
        let setup = Setup {
            scrollback,
            ..Setup::default()
        };
        Ok(Self {
            term: configure(Terminal::new(cols, rows)?, &setup, replies)?,
            render: {
                let mut r = RenderState::new()?;
                r.set_overscan(libghostty_vt::render::Overscan { above: 0, below: 1 })?;
                r
            },
            rows: RowIterator::new()?,
            cells: CellIterator::new()?,
            drawn: Vec::new(),
            drawn_cursor: None,
            scanner: Scanner::new(None),
            replies,
            setup,
            stage: Stage::Awaiting(Vec::new()),
            fault: None,
            search: None,
            found: MatchBuffer::new(),
            images: ImageIterator::new()?,
            keys: Encoder::new()?,
            mouse: MouseEncoder::new()?,
            pointer: MouseEvent::new()?,
            key: Event::new()?,
            gesture: Gesture::new()?,
            press: {
                let mut p = PressEvent::new()?;
                p.set_repeat_interval(std::time::Duration::from_millis(500))?;
                p
            },
            drag: DragEvent::new()?,
            release: ReleaseEvent::new()?,
            tick: AutoscrollTickEvent::new()?,
            last: ((0., 0.), keys::Mods::default()),
            held: None,
            born: std::time::Instant::now(),
        })
    }

    /// The Rex data connection's nonce, from its WELCOME. Rex messages with any other nonce are dropped. It marks a
    /// new stream, which opens with a snapshot again (as after a reconnect Rex couldn't resume).
    pub fn set_nonce(&mut self, nonce: u64) {
        self.scanner.nonce = Some(nonce);
        self.scanner.reset();
        self.stage = Stage::Awaiting(Vec::new());
    }

    /// Parse program output. Returns the signals in it, each placed where the cursor was when it came.
    /// A stream that opens with a Ghostty snapshot (Rex sends one) is restored from it first.
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<Signal> {
        let (stage, live) = match std::mem::replace(&mut self.stage, Stage::Live) {
            Stage::Live => (Stage::Live, bytes.to_vec()),
            Stage::Awaiting(mut held) => {
                held.extend_from_slice(bytes);
                let shown = &held[..held.len().min(SNAPSHOT_MAGIC.len())];
                if held.starts_with(SNAPSHOT_MAGIC) && held.len() >= ENVELOPE {
                    let version = u16::from_le_bytes([held[ENVELOPE - 2], held[ENVELOPE - 1]]);
                    if version == SNAPSHOT_VERSION {
                        self.receive(held, ENVELOPE)
                    } else {
                        self.drop_snapshot(SnapshotFault::Version, Vec::new())
                    }
                } else if SNAPSHOT_MAGIC.starts_with(shown) && held.len() < ENVELOPE {
                    (Stage::Awaiting(held), Vec::new()) // too short to tell yet
                } else {
                    (Stage::Live, held)
                }
            }
            Stage::Receiving { mut buf, at } => {
                buf.extend_from_slice(bytes);
                self.receive(buf, at)
            }
            Stage::Skipping { head, left } => skip(head, left, bytes),
        };
        self.stage = stage;
        self.write_live(&live)
    }

    /// The reason the last snapshot was thrown away, once. The app can tell the person their history did not load.
    pub fn take_snapshot_fault(&mut self) -> Option<SnapshotFault> {
        self.fault.take()
    }

    fn drop_snapshot(&mut self, why: SnapshotFault, live: Vec<u8>) -> (Stage, Vec<u8>) {
        self.fault = Some(why);
        self.reset();
        (Stage::Live, live)
    }

    /// Walk the whole records after `at`. Their sizes are checked before anything is held or decoded; at FINISH
    /// the snapshot is decoded once and the bytes after it are live.
    fn receive(&mut self, buf: Vec<u8>, mut at: usize) -> (Stage, Vec<u8>) {
        while let Some(head) = buf.get(at..at + RECORD_HEADER) {
            let tag = u16::from_le_bytes([head[0], head[1]]);
            let len = u32::from_le_bytes([head[2], head[3], head[4], head[5]]) as usize;
            let end = at + RECORD_HEADER + len;
            let too_big = match (len > MAX_RECORD, end > MAX_SNAPSHOT) {
                (true, _) => Some(SnapshotFault::RecordTooLarge),
                (false, true) => Some(SnapshotFault::TooLarge),
                (false, false) => None,
            };
            if let Some(why) = too_big {
                self.drop_snapshot(why, Vec::new());
                return skip(Vec::new(), 0, &buf[at..]);
            }
            if end > buf.len() {
                break;
            }
            at = end;
            if tag == TAG_FINISH {
                let tail = buf[at..].to_vec();
                // The snapshot carries the server's size; Rex follows with a resize message and we send ours.
                let restored = Decoder::new_buf(&buf[..at])
                    .and_then(Decoder::decode)
                    .and_then(|term| configure(term, &self.setup, self.replies));
                return match restored {
                    Ok(term) => {
                        // The clipboard the app gave is not part of the snapshot.
                        let clip = self.effects().map(|e| std::mem::take(&mut e.clip));
                        self.term = term;
                        self.set_clip(clip.unwrap_or_default());
                        self.search = None;
                        self.scanner.reset();
                        (Stage::Live, tail)
                    }
                    Err(_) => self.drop_snapshot(SnapshotFault::Corrupt, tail),
                };
            }
        }
        (Stage::Receiving { buf, at }, Vec::new())
    }

    fn write_live(&mut self, bytes: &[u8]) -> Vec<Signal> {
        let mut signals = Vec::new();
        for piece in self.scanner.push(bytes) {
            match piece {
                Piece::Bytes(b) => self.term.vt_write(&b),
                // Pictures in iTerm2's and Sixel's protocols become Kitty's, written where they stood.
                Piece::Signal {
                    kind: Kind::Iterm,
                    body,
                } => {
                    if let Some(cmd) = pictures::iterm(&body) {
                        self.term.vt_write(&cmd);
                    }
                }
                Piece::Signal {
                    kind: Kind::Sixel,
                    body,
                } => {
                    if let Some((w, h, rgba)) = pictures::sixel(&body) {
                        self.term
                            .vt_write(&pictures::kitty(w, h, &rgba, (None, None)));
                    }
                }
                // A full-screen program erasing its own screen erases nothing of the main one under it.
                Piece::Signal {
                    kind: Kind::Erased, ..
                } if self.alternate_screen() => {}
                Piece::Signal { kind, body } => {
                    // Rex's resize sits in the stream exactly where the size changed: applied here, in order, our
                    // screen stays in step with Rex's byte for byte. Sizing ahead of it (when we asked) reflowed
                    // output that was still written for the old width, and left pieces of prompts behind.
                    if kind == Kind::Rex
                        && let Ok(m) = serde_json::from_slice::<serde_json::Value>(&body)
                        && m["type"] == "resize"
                    {
                        let n = |k: &str| m[k].as_u64().unwrap_or(0);
                        let (cols, rows) = (
                            u16::try_from(n("cols")).unwrap_or(0),
                            u16::try_from(n("rows")).unwrap_or(0),
                        );
                        if cols > 0 && rows > 0 {
                            let cell = |k: &str| u32::try_from(n(k)).unwrap_or(0);
                            let _ = self.resize(
                                cols,
                                rows,
                                cell("cell_width_px"),
                                cell("cell_height_px"),
                            );
                        }
                    }
                    if kind == Kind::Prompt && body.first() == Some(&b'A') {
                        self.term.vt_write(PROMPT_ENDS);
                    }
                    let (col, mut row) = self.cursor_on_screen();
                    if kind == Kind::Erased {
                        row -= u32::from(self.term.cursor_y().unwrap_or(0));
                    }
                    signals.push(Signal {
                        kind,
                        body,
                        row,
                        col,
                    });
                }
            }
        }
        signals
    }

    fn cursor_on_screen(&self) -> (u16, u32) {
        let col = self.term.cursor_x().unwrap_or(0);
        let y = u32::from(self.term.cursor_y().unwrap_or(0));
        let above = self.term.scrollback_rows().unwrap_or(0);
        (col, y + u32::try_from(above).unwrap_or(u32::MAX - y))
    }

    /// An anchor at a screen cell (row counted from the top of the scrollback, as `Signal::row`).
    pub fn anchor(&self, row: u32, col: u16) -> Option<Anchor> {
        self.term
            .track_grid_ref(Point::Screen(Coordinate { x: col, y: row }))
            .ok()
            .map(Anchor)
    }

    /// Where an anchor is now, as (screen row, column); `None` once its row is gone.
    pub fn row_of(&self, anchor: &Anchor) -> Option<(i64, u16)> {
        let at = anchor.0.point(Space::Screen).ok()??;
        Some((i64::from(at.y), at.x))
    }

    /// Whether an anchor is on the active screen (not in the history above it): an erased screen takes it along.
    pub fn on_screen(&self, anchor: &Anchor) -> bool {
        anchor.0.point(Space::Active).is_ok_and(|p| p.is_some())
    }

    /// Bytes the terminal wants to send back to the program (answers to queries). Empty with `Replies::Drop`.
    pub fn take_replies(&mut self) -> Vec<u8> {
        self.effects()
            .map(|e| std::mem::take(&mut e.replies))
            .unwrap_or_default()
    }

    pub fn resize(&mut self, cols: u16, rows: u16, cell_w: u32, cell_h: u32) -> Result<()> {
        // Report only a size the terminal actually took, or queries would echo a fiction.
        let out = self.term.resize(cols, rows, cell_w, cell_h);
        if out.is_ok()
            && let Some(e) = self.effects()
        {
            e.size = SizeReportSize {
                rows,
                columns: cols,
                cell_width: cell_w,
                cell_height: cell_h,
            };
        }
        out
    }

    fn effects(&mut self) -> Option<&mut Effects> {
        self.term.effect_handler_mut::<Effects>().ok()
    }

    /// Who answers the program's queries, once it is known where the program runs.
    pub fn set_replies(&mut self, replies: Replies) {
        self.replies = replies;
        if let Some(e) = self.effects() {
            e.keep_replies = replies == Replies::Send;
        }
    }

    /// What happened that the app acts on, since the last call.
    pub fn take_news(&mut self) -> Vec<News> {
        self.effects()
            .map(|e| std::mem::take(&mut e.news))
            .unwrap_or_default()
    }

    /// Light or dark, for programs that ask (CSI ? 996 n). One that subscribed (mode 2031) is told of a change at
    /// once: the bytes to send it.
    pub fn set_dark(&mut self, dark: bool) -> Result<Vec<u8>> {
        self.setup.dark = dark;
        let changed = self
            .effects()
            .is_some_and(|e| std::mem::replace(&mut e.dark, dark) != dark);
        if !changed || !self.term.mode(Mode::COLOR_SCHEME_REPORT)? {
            return Ok(Vec::new());
        }
        let mut buf = [0u8; 16];
        let scheme = if dark {
            ColorScheme::Dark
        } else {
            ColorScheme::Light
        };
        let n = scheme.encode(&mut buf)?;
        Ok(buf[..n].to_vec())
    }

    /// Whether programs may write and read the clipboard (trust.json `clipboard_write`, `clipboard_read`).
    pub fn set_clipboard(&mut self, writes: Leave, reads: Leave) {
        self.setup.writes = writes;
        self.setup.reads = reads;
        if let Some(e) = self.effects() {
            e.writes = writes;
            e.reads = reads;
        }
    }

    pub fn size(&self) -> (u16, u16) {
        (self.term.cols().unwrap_or(0), self.term.rows().unwrap_or(0))
    }

    /// The screen row (counted from the top of the scrollback) shown at the top of the view.
    pub fn viewport_top(&self) -> u32 {
        self.term
            .scrollbar()
            .map(|s| u32::try_from(s.offset).unwrap_or(u32::MAX))
            .unwrap_or(0)
    }

    /// Where the screen is in the whole history, as (first row shown, rows shown, all rows).
    pub fn span(&self) -> (u64, u64, u64) {
        self.term
            .scrollbar()
            .map(|s| (s.offset, s.len, s.total))
            .unwrap_or((0, 0, 0))
    }
    pub fn scroll(&mut self, rows: isize) -> Result<()> {
        self.term.scroll_viewport(ScrollViewport::Delta(rows))
    }
    pub fn scroll_to_bottom(&mut self) -> Result<()> {
        self.term.scroll_viewport(ScrollViewport::Bottom)
    }

    pub fn title(&self) -> String {
        self.term
            .title()
            .map(|t| String::from_utf8_lossy(t).into_owned())
            .unwrap_or_default()
    }
    pub fn pwd(&self) -> String {
        self.term
            .pwd()
            .map(|t| String::from_utf8_lossy(t).into_owned())
            .unwrap_or_default()
    }
    /// True while a full-screen program (vim, htop) has the alternate screen.
    pub fn alternate_screen(&self) -> bool {
        matches!(self.term.active_screen(), Ok(Screen::Alternate))
    }
    /// Points the mouse encoder at the terminal's modes and the grid's real size, as ghostling_rs does.
    fn sync_mouse(&mut self, at: (f32, f32), mods: keys::Mods, surface: Surface) -> Result<()> {
        self.mouse
            .set_options_from_terminal(&self.term)
            .set_size(EncoderSize {
                screen_width: surface.width.max(1.) as u32,
                screen_height: surface.height.max(1.) as u32,
                cell_width: surface.cell_w.max(1.) as u32,
                cell_height: surface.cell_h.max(1.) as u32,
                ..EncoderSize::default()
            })?
            .set_any_button_pressed(self.held.is_some())
            .set_track_last_cell(true);
        self.pointer
            .set_mods(ghostty_mods(mods))
            .set_position(Position { x: at.0, y: at.1 });
        Ok(())
    }

    /// The cell under a surface point, kept inside the grid so a drag past its edge reaches the nearest cell.
    fn cell_at(&self, (x, y): (f32, f32), surface: Surface) -> Coordinate {
        let (cols, rows) = self.size();
        let clamp = |v: f32, cell: f32, n: u16| {
            (v / cell.max(1.)).max(0.).min(f32::from(n.max(1) - 1)) as u16
        };
        Coordinate {
            x: clamp(x, surface.cell_w, cols),
            y: u32::from(clamp(y, surface.cell_h, rows)),
        }
    }

    /// The pointer over the grid. A left press selects (Ghostty's gestures) unless the program reports the mouse
    /// and Shift isn't held; everything else the program asked for is encoded for it. Returns the bytes to send.
    pub fn pointer(
        &mut self,
        what: Pointer,
        at: (f32, f32),
        mods: keys::Mods,
        surface: Surface,
    ) -> Result<Vec<u8>> {
        let (at, surface) = whole(at, surface);
        self.sync_mouse(at, mods, surface)?;
        let selecting = !self.mouse_tracking() || mods.shift;
        let cell = Point::Viewport(self.cell_at(at, surface));
        self.last = (at, mods);
        let (x, y) = (f64::from(at.0), f64::from(at.1));
        let mut out = Vec::new();
        let button = |p: Press| match p {
            Press::Left => Button::Left,
            Press::Middle => Button::Middle,
            Press::Right => Button::Right,
        };
        match (what, self.held) {
            (Pointer::Down(Press::Left), _) if selecting => {
                self.held = Some((Press::Left, true));
                let r = self.term.grid_ref(cell)?;
                let sel = self
                    .press
                    .set_repeat_distance(f64::from(surface.cell_w))?
                    .set_time(self.born.elapsed())?
                    .set_position(x, y)?
                    .apply(&mut self.gesture, &self.term, r)?;
                self.term.set_selection(sel)?;
            }
            (Pointer::Down(p), _) => {
                self.held = Some((p, false));
                self.pointer
                    .set_action(MouseAction::Press)
                    .set_button(Some(button(p)));
                self.mouse.set_any_button_pressed(true);
                self.mouse.encode_to_vec(&self.pointer, &mut out)?;
            }
            (Pointer::Up(Press::Left), Some((Press::Left, true))) => {
                self.held = None;
                let r = self.term.grid_ref(cell).ok();
                self.release.apply(&mut self.gesture, &self.term, r)?;
            }
            (Pointer::Up(p), _) => {
                // Only the held button's own release lets go.
                if self.held.is_some_and(|(q, _)| q == p) {
                    self.held = None;
                }
                self.pointer
                    .set_action(MouseAction::Release)
                    .set_button(Some(button(p)));
                self.mouse.encode_to_vec(&self.pointer, &mut out)?;
            }
            (Pointer::Move, Some((Press::Left, true))) => {
                let r = self.term.grid_ref(cell)?;
                let geometry = Geometry {
                    columns: u32::from(self.size().0),
                    cell_width: surface.cell_w.max(1.) as u32,
                    padding_left: 0,
                    screen_height: surface.height.max(1.) as u32,
                };
                // Alt with Ctrl (or Super) drags a block, as Ghostty does off a Mac.
                let block = mods.alt && (mods.ctrl || mods.super_);
                let sel = self.drag.set_rectangle(block)?.set_position(x, y)?.apply(
                    &mut self.gesture,
                    &self.term,
                    r,
                    geometry,
                )?;
                self.term.set_selection(sel)?;
            }
            (Pointer::Move, held) => {
                self.pointer
                    .set_action(MouseAction::Motion)
                    .set_button(held.map(|(p, _)| button(p)));
                self.mouse.encode_to_vec(&self.pointer, &mut out)?;
            }
        }
        Ok(out)
    }

    fn geometry(&self, surface: Surface) -> Geometry {
        Geometry {
            columns: u32::from(self.size().0),
            cell_width: surface.cell_w.max(1.) as u32,
            padding_left: 0,
            screen_height: surface.height.max(1.) as u32,
        }
    }

    /// True while a selection drag is past the top or bottom edge and wants the view to scroll: tick
    /// `autoscroll` (about every 15 ms) until it's false.
    pub fn wants_autoscroll(&self) -> bool {
        matches!(self.held, Some((Press::Left, true)))
            && matches!(
                self.gesture.autoscroll(&self.term),
                Ok(Autoscroll::Up | Autoscroll::Down)
            )
    }

    /// One autoscroll step: the view scrolls a row and the drag goes on from where the pointer last was. False
    /// when the drag no longer wants it.
    pub fn autoscroll(&mut self, surface: Surface) -> Result<bool> {
        if !self.wants_autoscroll() {
            return Ok(false);
        }
        // Where the pointer last was is kept in whole cells' space, as `pointer` left it.
        let (_, surface) = whole((0., 0.), surface);
        let ((x, y), mods) = self.last;
        let cell = self.cell_at((x, y), surface);
        let geometry = self.geometry(surface);
        let sel = self
            .tick
            .set_position(f64::from(x), f64::from(y))?
            .set_rectangle(block(mods))?
            .apply(&mut self.gesture, &self.term, cell, geometry)?;
        self.term.set_selection(sel)?;
        Ok(self.wants_autoscroll())
    }

    /// True when the wheel moves our own history (the program neither reports the mouse nor asked for arrows
    /// on its alternate screen).
    pub fn wheel_is_ours(&self) -> bool {
        let arrows = self.alternate_screen() && self.term.mode(Mode::ALT_SCROLL).unwrap_or(false);
        !self.mouse_tracking() && !arrows
    }

    /// What one wheel step at a surface point sends the program, if it wants it: a wheel press and release when it
    /// reports the mouse, an arrow key when it asked for alternate scroll (mode 1007) on the alternate screen.
    /// `None`: the program doesn't want it, so the wheel scrolls our own history.
    pub fn encode_wheel(
        &mut self,
        up: bool,
        at: (f32, f32),
        surface: Surface,
    ) -> Result<Option<Vec<u8>>> {
        if self.mouse_tracking() {
            let (at, surface) = whole(at, surface);
            self.sync_mouse(at, keys::Mods::default(), surface)?;
            let mut out = Vec::new();
            for action in [MouseAction::Press, MouseAction::Release] {
                self.pointer.set_action(action).set_button(Some(if up {
                    Button::Four
                } else {
                    Button::Five
                }));
                self.mouse.encode_to_vec(&self.pointer, &mut out)?;
            }
            return Ok(Some(out));
        }
        if self.alternate_screen() && self.term.mode(Mode::ALT_SCROLL)? {
            let key = if up { "up" } else { "down" };
            return self.encode_key(key, keys::Mods::default(), None).map(Some);
        }
        Ok(None)
    }

    /// The selected text, as plain text with soft wraps joined and trailing blanks trimmed (Ghostty's copy).
    pub fn selected_text(&self) -> Result<Option<String>> {
        let Some(sel) = self.term.selection()? else {
            return Ok(None);
        };
        let mut f = Formatter::new(&self.term)?;
        f.set_format(Format::Plain)?
            .set_unwrap(true)?
            .set_trim(true)?
            .set_selection(Some(sel))?;
        let bytes = f.format_alloc(None)?;
        Ok(Some(String::from_utf8_lossy(&bytes).into_owned()))
    }

    /// Drops the selection (typing does, as in Ghostty).
    pub fn clear_selection(&mut self) -> Result<()> {
        self.term.set_selection(None)?;
        Ok(())
    }

    /// What the program hears when this pane gains or loses the keys: a focus report when it asked (mode 1004).
    pub fn encode_focus(&self, gained: bool) -> Result<Vec<u8>> {
        if !self.term.mode(Mode::FOCUS_EVENT)? {
            return Ok(Vec::new());
        }
        let mut buf = [0u8; 8];
        let ev = if gained {
            FocusEvent::Gained
        } else {
            FocusEvent::Lost
        };
        let n = ev.encode(&mut buf)?;
        Ok(buf[..n].to_vec())
    }

    /// True while plain typing is just its text (no Kitty keyboard flags): the input method may deliver it, so
    /// dead keys, compose and IME work.
    pub fn plain_typing(&self) -> bool {
        self.term.kitty_keyboard_flags().is_ok_and(|f| f.is_empty())
    }

    pub fn mouse_tracking(&self) -> bool {
        self.term.is_mouse_tracking().unwrap_or(false)
    }
    /// The bytes a key press sends, in whatever key protocol the program asked for. `name` is the key as GPUI
    /// names it; `text` is what it types, if anything.
    pub fn encode_key(
        &mut self,
        name: &str,
        mods: keys::Mods,
        text: Option<&str>,
    ) -> Result<Vec<u8>> {
        self.encode_stroke(keys::Stroke::Press, name, mods, text)
    }

    /// `encode_key` for a press, a repeat or a release.
    pub fn encode_stroke(
        &mut self,
        stroke: keys::Stroke,
        name: &str,
        mods: keys::Mods,
        text: Option<&str>,
    ) -> Result<Vec<u8>> {
        let m = ghostty_mods(mods);
        let text = text.filter(|t| !t.is_empty() && !t.chars().any(char::is_control));
        // Shift that already shaped the text (A, !) is spent; the encoder must not add it again.
        let consumed = if text.is_some() && mods.shift {
            GhosttyMods::SHIFT
        } else {
            GhosttyMods::empty()
        };
        let key = keys::key(name);
        let action = match stroke {
            keys::Stroke::Press => Action::Press,
            keys::Stroke::Repeat => Action::Repeat,
            keys::Stroke::Release => Action::Release,
        };
        self.key
            .set_action(action)
            .set_key(key)
            .set_mods(m)
            .set_consumed_mods(consumed)
            .set_utf8(text);
        // The event is reused: every key sets its own unshifted codepoint, none ('\0') for keys like arrows, or
        // Enter after "a" would carry an 'a'.
        let single = name.chars().next().filter(|_| name.chars().count() == 1);
        self.key.set_unshifted_codepoint(single.unwrap_or('\0'));
        self.keys
            .set_options_from_terminal(&self.term)
            .set_macos_option_as_alt(self.setup.option_as_alt);
        let mut out = Vec::new();
        self.keys.encode_to_vec(&self.key, &mut out)?;
        Ok(out)
    }

    /// The colours a program gets when it doesn't choose (kept for a snapshot restore).
    pub fn set_colors(&mut self, fg: Rgb, bg: Rgb, cursor: Rgb, ansi: [Rgb; 16]) -> Result<()> {
        self.setup.colors = Some((fg, bg, cursor, ansi));
        set_colors(&mut self.term, fg, bg, cursor, ansi)
    }

    /// Scrollback limits: most rows and most bytes (or `NO_BYTE_LIMIT`). Applies now and to a restore.
    pub fn set_scrollback(&mut self, rows: usize, bytes: usize) -> Result<()> {
        self.setup.scrollback = rows;
        self.setup.scrollback_bytes = bytes;
        self.term
            .set_scrollback_max_lines(Some(rows))?
            .set_scrollback_max_bytes(Some(bytes))?;
        Ok(())
    }

    /// Pastes `text` as the program asked: a Kitty paste event (mode 5522), bracketed (mode 2004) or plain.
    /// Text that could run commands comes back `Unsafe` unless `allow_unsafe`: ask, then paste again.
    pub fn paste(&mut self, text: &str, primary: bool, allow_unsafe: bool) -> Result<Pasted> {
        let location = if primary {
            ClipboardLocation::Primary
        } else {
            ClipboardLocation::Standard
        };
        let options = PasteOptions::new()
            .with_location(location)
            .with_source(PasteSource::Clipboard)
            .with_allow_unsafe(allow_unsafe);
        if let Some(e) = self.effects() {
            e.pasting = true;
            e.pasted = text.to_owned();
        }
        let mimes = [ClipboardMime::new(b"text/plain")];
        let done = self
            .term
            .paste(options, &mimes, |_, w| w.write_all(text.as_bytes()));
        let out = self
            .effects()
            .map(|e| {
                e.pasting = false;
                std::mem::take(&mut e.replies)
            })
            .unwrap_or_default();
        match done {
            Ok(_) => Ok(Pasted::Bytes(out)),
            Err(Error::Rejected) => Ok(Pasted::Unsafe),
            Err(e) => Err(e),
        }
    }

    /// What a clipboard read gets when trust allows reads; the app keeps it current. A paste leaves it alone.
    pub fn set_clip(&mut self, text: String) {
        if let Some(e) = self.effects() {
            e.clip = text;
        }
    }

    /// Starts or changes the find bar's search (an empty needle clears it). Returns how many matches there are.
    pub fn find(&mut self, needle: &str) -> Result<usize> {
        let search = match &mut self.search {
            Some(s) => s,
            None => self.search.insert(Search::new(&self.term)?),
        };
        search.set_needle(&mut self.term, needle)?;
        search.run(&self.term)?;
        search.total_matches()
    }

    /// Selects the next older (`older`) or newer match and scrolls to it: (its place counted from the newest, 1
    /// first; all matches). `None` when nothing matches.
    pub fn find_step(&mut self, older: bool) -> Result<Option<(usize, usize)>> {
        let Some(search) = &mut self.search else {
            return Ok(None);
        };
        let total = search.total_matches()?;
        let picked = if older {
            search.select_next(&self.term)?
        } else {
            search.select_prev(&self.term)?
        };
        let Some(m) = picked else {
            return Ok(None);
        };
        let index = m.index()?;
        let sel = m.selection()?;
        self.term.set_selection(Some(sel))?;
        Ok(Some((index + 1, total)))
    }

    /// How many matches the search holds now, as of the last feed (`found`).
    pub fn find_total(&self) -> usize {
        (self.search.as_ref()).map_or(0, |s| s.total_matches().unwrap_or(0))
    }

    /// Closes the search; its highlights go.
    pub fn find_clear(&mut self) {
        self.search = None;
    }

    /// The matches on screen now, for highlighting: (viewport row, first column, last column), a row each.
    pub fn found(&mut self) -> Vec<(u16, u16, u16)> {
        let Some(search) = &mut self.search else {
            return Vec::new();
        };
        if search.feed(&self.term).is_err() {
            return Vec::new();
        }
        let (cols, rows) = (self.term.cols().unwrap_or(0), self.term.rows().unwrap_or(0));
        let Ok(matches) = search.viewport_matches(&self.term, &mut self.found) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for m in matches {
            let at = |r| {
                self.term
                    .point_from_grid_ref(r, Space::Viewport)
                    .ok()
                    .flatten()
            };
            let (Some(a), Some(b)) = (at(m.start()), at(m.end())) else {
                continue;
            };
            for y in a.y..=b.y.min(u32::from(rows).saturating_sub(1)) {
                let first = if y == a.y { a.x } else { 0 };
                let last = if y == b.y {
                    b.x
                } else {
                    cols.saturating_sub(1)
                };
                out.push((y as u16, first, last));
            }
        }
        out
    }

    /// Moves the view: by prompts (OSC 133 marks), rows, or to either end.
    pub fn scroll_to(&mut self, to: Scroll) -> Result<()> {
        self.term.scroll_viewport(match to {
            Scroll::Prompts(n) => ScrollViewport::DeltaPrompt(n),
            Scroll::Rows(n) => ScrollViewport::Delta(n),
            Scroll::Top => ScrollViewport::Top,
            Scroll::Bottom => ScrollViewport::Bottom,
            Scroll::Row(r) => ScrollViewport::Row(r),
        })
    }

    /// Selects everything, the scrollback too.
    pub fn select_all(&mut self) -> Result<()> {
        let all = self.term.select_all()?;
        self.term.set_selection(all)?;
        Ok(())
    }

    /// Selects the last command's output (the rows just above the cursor's prompt, by OSC 133 marks).
    pub fn select_last_output(&mut self) -> Result<bool> {
        let y = self.term.cursor_y()?;
        let Some(above) = y.checked_sub(1) else {
            return Ok(false);
        };
        let r = self.term.grid_ref(Point::Active(Coordinate {
            x: 0,
            y: u32::from(above),
        }))?;
        let out = self.term.select_output(r)?;
        let found = out.is_some();
        self.term.set_selection(out)?;
        Ok(found)
    }

    /// Forgets the scrollback (the screen stays: the program redraws it when asked).
    pub fn clear_history(&mut self) {
        self.term.vt_write(b"\x1b[3J");
    }

    /// Back to a fresh terminal (RIS), keeping its setup.
    pub fn reset(&mut self) {
        self.term.reset();
        // RIS turns grapheme clusters off; ours are on from the start (`configure`).
        let _ = self.term.set_mode(Mode::GRAPHEME_CLUSTER, true);
        self.scanner.reset();
        self.search = None;
    }

    /// One bounded step of squeezing the scrollback while idle; true while there is more to do.
    pub fn compress(&mut self) -> bool {
        use libghostty_vt::terminal::CompressionResult;
        matches!(
            self.term.compress(CompressionMode::Incremental),
            Ok(CompressionResult::Pending)
        )
    }

    /// The link under a viewport cell: the program's own (OSC 8), else a URL (one of `schemes`) or path written
    /// there.
    pub fn link_at(&self, col: u16, row: u16, schemes: &[String]) -> Option<String> {
        let at = Point::Viewport(Coordinate {
            x: col,
            y: u32::from(row),
        });
        let r = self.term.grid_ref(at).ok()?;
        let mut buf = vec![0u8; 2048];
        // A URI longer than the buffer comes back with the size it needs: retry at that size.
        let n = match r.hyperlink_uri(&mut buf) {
            Ok(n) => n,
            Err(Error::OutOfSpace { required })
                if required > buf.len() && required <= (1 << 20) =>
            {
                buf.resize(required, 0);
                r.hyperlink_uri(&mut buf).unwrap_or(0)
            }
            _ => 0,
        };
        if n > 0 {
            return Some(String::from_utf8_lossy(&buf[..n]).into_owned());
        }
        let y = self.viewport_top() + u32::from(row);
        let mut text = String::new();
        let mut at = self.read_row(y, col, &mut text);
        // A link cut by a soft wrap goes on in the rows beside it, read only while it reaches the row's edge.
        let (mut first, mut last) = (y, y);
        while first > 0
            && y - first < WRAP_REACH
            && self.wraps(first - 1)
            && !text[..at].contains(links::edge)
        {
            first -= 1;
            let mut above = String::new();
            self.read_row(first, 0, &mut above);
            at += above.len();
            text.insert_str(0, &above);
        }
        while last - y < WRAP_REACH && self.wraps(last) && !text[at..].contains(links::edge) {
            last += 1;
            self.read_row(last, 0, &mut text);
        }
        links::detect(&text, text[..at].chars().count(), schemes)
    }

    /// The screen row where the command line ending on screen row `row` begins. `word` is its first word and
    /// `breaks` the line breaks its quotes hold: each is one more line up, until the line with the word.
    pub fn command_start(&self, row: u32, word: &str, breaks: usize) -> u32 {
        let mut first = self.line_start(row);
        for _ in 0..breaks {
            let mut text = String::new();
            self.read_row(first, 0, &mut text);
            if first == 0 || word_col(&text, word).is_some() {
                break;
            }
            first = self.line_start(first - 1);
        }
        first
    }

    /// Where the line ending on screen row `row` begins: up over soft wraps, and over lines a trailing `\` carried on.
    fn line_start(&self, row: u32) -> u32 {
        let goes_on = |above: u32| {
            let mut text = String::new();
            self.read_row(above, 0, &mut text);
            self.wraps(above) || text.trim_end().ends_with('\\')
        };
        let mut first = row;
        while first > 0 && row - first < WRAP_REACH && goes_on(first - 1) {
            first -= 1;
        }
        first
    }

    /// The pointer shape the program asked for (OSC 22), by its CSS name; `None` for the default.
    pub fn pointer_shape(&self) -> Option<libghostty_vt::mouse::Shape> {
        self.term
            .mouse_shape()
            .ok()
            .filter(|s| *s != libghostty_vt::mouse::Shape::Default)
    }

    /// How selecting by pointer goes: what ends a word for a double-click (and its drags), and how close two
    /// clicks come to count as one double- or triple-click.
    pub fn set_selecting(&mut self, word_breaks: &str, click: std::time::Duration) -> Result<()> {
        let breaks: Vec<char> = word_breaks.chars().collect();
        self.press
            .set_word_boundary_codepoints(&breaks)?
            .set_repeat_interval(click)?;
        self.drag.set_word_boundary_codepoints(&breaks)?;
        self.tick.set_word_boundary_codepoints(&breaks)?;
        Ok(())
    }

    /// Which Option keys type as Alt on a Mac.
    pub fn set_option_as_alt(&mut self, o: OptionAsAlt) {
        self.setup.option_as_alt = o;
    }

    /// Most bytes Kitty graphics images may take; 0 turns the protocol off.
    pub fn set_image_limit(&mut self, bytes: u64) -> Result<()> {
        self.setup.images = bytes;
        self.term.set_kitty_image_storage_limit(Some(bytes))?;
        Ok(())
    }

    /// The Kitty graphics pictures on screen now, bottom first.
    pub fn pictures(&mut self) -> Result<Vec<Picture>> {
        let snap = self.render.update(&self.term)?;
        let mut it = self.images.update(&snap)?;
        let mut out = Vec::new();
        while let Some(i) = it.next() {
            if !matches!(i.protocol(), Ok(ImageProtocol::Kitty)) {
                continue;
            }
            out.push(Picture {
                id: i.image_id()?,
                generation: i.image_generation()?,
                col: i.viewport_col()?,
                row: i.viewport_row()?,
                offset: (i.cell_offset_x()?, i.cell_offset_y()?),
                size: (i.pixel_width()?, i.pixel_height()?),
                crop: (
                    i.source_x()?,
                    i.source_y()?,
                    i.source_width()?,
                    i.source_height()?,
                ),
                z: i.z()?,
                over_text: matches!(i.layer(), Ok(ImageLayer::AboveText)),
            });
        }
        out.sort_by_key(|p| (p.over_text, p.z));
        Ok(out)
    }

    /// A picture's pixels, cut to `crop`, as (width, height, RGBA rows).
    pub fn picture_rgba(&self, id: u32, crop: (u32, u32, u32, u32)) -> Option<(u32, u32, Vec<u8>)> {
        let graphics = self.term.kitty_graphics().ok()?;
        let image = graphics.image(id)?;
        let (w, h) = (image.width().ok()?, image.height().ok()?);
        let data = image.data().ok()??;
        let per = match image.format().ok()? {
            ImageFormat::Rgba | ImageFormat::Png => 4,
            ImageFormat::Rgb => 3,
            ImageFormat::GrayAlpha => 2,
            ImageFormat::Gray => 1,
            _ => return None,
        };
        let (cx, cy) = (crop.0.min(w), crop.1.min(h));
        let (cw, ch) = (crop.2.min(w - cx), crop.3.min(h - cy));
        let mut out = Vec::with_capacity((cw * ch * 4) as usize);
        for y in cy..cy + ch {
            for x in cx..cx + cw {
                let at = ((y * w + x) * per) as usize;
                let p = data.get(at..at + per as usize)?;
                out.extend_from_slice(&match per {
                    4 => [p[0], p[1], p[2], p[3]],
                    3 => [p[0], p[1], p[2], 255],
                    2 => [p[0], p[0], p[0], p[1]],
                    _ => [p[0], p[0], p[0], 255],
                });
            }
        }
        Some((cw, ch, out))
    }

    /// Plays Kitty animations to `now_ms` (one clock, any start): how long until the next frame, if one plays.
    pub fn tick_pictures(&mut self, now_ms: u64) -> Option<u64> {
        let mut graphics = self.term.kitty_graphics().ok()?;
        let next = graphics.tick_animation(now_ms).ok()??;
        Some(next.saturating_sub(now_ms))
    }

    /// The libghostty terminal, for its key and mouse encoders.
    pub fn ghostty(&self) -> &Terminal<'static> {
        &self.term
    }

    /// Whether a screen row goes on in the next one (a soft wrap).
    fn wraps(&self, row: u32) -> bool {
        self.term
            .grid_ref(Point::Screen(Coordinate { x: 0, y: row }))
            .and_then(|r| r.row())
            .and_then(|r| r.is_wrapped())
            .unwrap_or(false)
    }

    /// A screen row as plain text (for tests, copying and adapters).
    pub fn row_text(&self, row: u32) -> String {
        let mut text = String::new();
        self.read_row(row, 0, &mut text);
        text.trim_end().to_owned()
    }

    /// Appends a screen row to `text`: a cluster per cell, nothing for the second column of a wide one. Returns the
    /// byte where the cluster covering column `at` starts.
    fn read_row(&self, row: u32, at: u16, text: &mut String) -> usize {
        let cols = self.term.cols().unwrap_or(0);
        let mut start = text.len();
        let mut buf = ['\0'; 16];
        for x in 0..cols {
            let Ok(cell) = self.term.grid_ref(Point::Screen(Coordinate { x, y: row })) else {
                break;
            };
            if matches!(
                cell.cell().and_then(|c| c.wide()),
                Ok(CellWide::SpacerTail | CellWide::SpacerHead)
            ) {
                continue;
            }
            if x <= at {
                start = text.len();
            }
            // A cluster longer than the buffer comes back with the size it needs: retry at that size
            // instead of blanking the cell.
            match cell.graphemes(&mut buf) {
                Ok(0) => text.push(' '),
                Ok(n) => text.extend(&buf[..n]),
                Err(Error::OutOfSpace { required }) if required <= 4096 => {
                    let mut big = vec!['\0'; required];
                    match cell.graphemes(&mut big) {
                        Ok(0) => text.push(' '),
                        Ok(n) => text.extend(&big[..n.min(big.len())]),
                        Err(_) => text.push(' '),
                    }
                }
                Err(_) => text.push(' '),
            }
        }
        start
    }

    /// What to draw now, or `None` when nothing changed since the last frame.
    pub fn frame(&mut self) -> Result<Option<Frame>> {
        let alternate = self.alternate_screen();
        // While the program holds the screen (mode 2026) the last whole frame stays up; a hold past a second is
        // let go, as Ghostty does, so a program that never ends one can't freeze the pane.
        let held = self.effects().and_then(|e| e.held);
        match held {
            Some(since) if since.elapsed() < std::time::Duration::from_secs(1) => return Ok(None),
            Some(_) => {
                self.term.set_mode(Mode::SYNC_OUTPUT, false)?;
                if let Some(e) = self.effects() {
                    e.held = None;
                }
            }
            None => {}
        }
        let snap = self.render.update(&self.term)?;
        let cursor = match (snap.cursor_visible()?, snap.cursor_viewport()?) {
            (true, Some(at)) => Some(Cursor {
                col: at.x,
                row: at.y,
                shape: match snap.cursor_visual_style()? {
                    CursorStyle::Bar => CursorShape::Bar,
                    CursorStyle::Underline => CursorShape::Underline,
                    CursorStyle::BlockHollow => CursorShape::Hollow,
                    _ => CursorShape::Block,
                },
                blinking: snap.cursor_blinking()?,
                password: snap.cursor_password_input()?,
            }),
            _ => None,
        };
        if snap.dirty()? == Dirty::Clean && cursor == self.drawn_cursor {
            return Ok(None);
        }
        self.drawn_cursor = cursor;
        let colors = snap.colors()?;
        let cols = snap.cols()?;
        let full = snap.dirty()? == Dirty::Full;
        let resolve = |c: StyleColor| match c {
            StyleColor::None => None,
            StyleColor::Palette(i) => Some(Rgb::from(colors.palette[usize::from(i.0)])),
            StyleColor::Rgb(c) => Some(Rgb::from(c)),
        };
        let mut rows = Vec::new();
        let mut selected = Vec::new();
        let mut row_iter = self.rows.update(&snap)?;
        while let Some(row) = row_iter.next() {
            selected.push(row.selection()?.map(|s| (s.start_x, s.end_x)));
            let y = rows.len();
            if !full
                && !row.dirty()?
                && let Some(kept) = self.drawn.get(y)
            {
                rows.push(kept.clone());
                continue;
            }
            let mut runs: Vec<Run> = Vec::new();
            let mut cell_iter = self.cells.update(row)?;
            let mut col = 0u16;
            let mut text = String::new();
            while let Some(cell) = cell_iter.next() {
                let wide = cell.raw_cell()?.wide()?;
                if matches!(wide, CellWide::SpacerTail | CellWide::SpacerHead) {
                    col += 1;
                    continue;
                }
                let style = cell.style()?;
                let look = Look {
                    fg: cell.fg_color()?.map(Rgb::from),
                    bg: cell.bg_color()?.map(Rgb::from),
                    bold: style.bold,
                    italic: style.italic,
                    faint: style.faint,
                    underline: LINES
                        .iter()
                        .find(|(u, _)| *u == style.underline)
                        .map_or(Line::Single, |(_, l)| *l),
                    underline_color: resolve(style.underline_color),
                    strike: style.strikethrough,
                    overline: style.overline,
                    blink: style.blink,
                    inverse: style.inverse,
                    invisible: style.invisible,
                };
                text.clear();
                cell.graphemes_utf8(&mut text)?;
                if text.is_empty() {
                    text.push(' ');
                }
                let width = if wide == CellWide::Wide { 2 } else { 1 };
                let whole = width == 2 || text.chars().count() > 1;
                match runs.last_mut() {
                    Some(last) if last.look == look && !whole && !last.whole => {
                        last.text.push_str(&text);
                        last.cols += 1;
                    }
                    _ => runs.push(Run {
                        col,
                        cols: width,
                        text: text.clone(),
                        look,
                        whole,
                    }),
                }
                col += 1; // a wide cell's second column is its spacer, counted when we skip it
            }
            row.set_dirty(false)?;
            rows.push(runs);
        }
        self.drawn.clone_from(&rows);
        snap.set_dirty(Dirty::Clean)?;
        Ok(Some(Frame {
            cols,
            rows,
            alternate,
            fg: colors.foreground.into(),
            bg: colors.background.into(),
            cursor,
            cursor_color: colors.cursor.map(Rgb::from),
            selected,
            below: snap.overscan()?.below,
        }))
    }
}

/// One setup for a new terminal and one restored from a snapshot: limits, name, colours, every effect we use.
fn configure(
    mut term: Terminal<'static>,
    setup: &Setup,
    replies: Replies,
) -> Result<Terminal<'static>> {
    term.set_scrollback_max_lines(Some(setup.scrollback))?
        .set_scrollback_max_bytes(Some(setup.scrollback_bytes))?
        .set_terminfo_name(&setup.terminfo)?;
    term.set_kitty_image_storage_limit(Some(setup.images))?
        .set_default_cursor_blink(Some(true))?;
    // Grapheme clusters as one cell (mode 2027 on from the start, Ghostty's `grapheme-width-method = unicode`): a
    // skin tone, a flag or a ZWJ family is one emoji two cells wide, not a row of pieces.
    term.set_mode(Mode::GRAPHEME_CLUSTER, true)?;
    if let Some((fg, bg, cursor, ansi)) = setup.colors {
        set_colors(&mut term, fg, bg, cursor, ansi)?;
    }
    term.register_effects(Effects::new(replies == Replies::Send, setup))?
        .with_on_pty_write()?
        .with_on_render_hold()?
        .with_on_size()?
        .with_on_color_scheme()?
        .with_on_xtversion()?
        .with_on_title_changed()?
        .with_on_pwd_changed()?
        .with_on_bell()?
        .with_on_desktop_notification()?
        .with_on_progress_report()?
        .with_on_clipboard_write()?
        .with_on_clipboard_read()?;
    Ok(term)
}

/// The colours a program gets when it doesn't choose: the theme's ink, ground, cursor and 16 ANSI colours.
/// The other 240 are xterm's cube and grey ramp, as every terminal has them.
fn set_colors(
    term: &mut Terminal<'static>,
    fg: Rgb,
    bg: Rgb,
    cursor: Rgb,
    ansi: [Rgb; 16],
) -> Result<()> {
    let g = |c: Rgb| GhosttyRgb {
        r: c.0,
        g: c.1,
        b: c.2,
    };
    let mut palette = [GhosttyRgb::default(); 256];
    for (i, slot) in palette.iter_mut().enumerate() {
        *slot = match i {
            0..16 => g(ansi[i]),
            16..232 => {
                let n = i - 16;
                let level = |v: usize| if v == 0 { 0 } else { (55 + v * 40) as u8 };
                GhosttyRgb {
                    r: level(n / 36),
                    g: level(n / 6 % 6),
                    b: level(n % 6),
                }
            }
            _ => {
                let v = (8 + (i - 232) * 10) as u8;
                GhosttyRgb { r: v, g: v, b: v }
            }
        };
    }
    term.set_default_fg_color(Some(g(fg)))?
        .set_default_bg_color(Some(g(bg)))?
        .set_default_cursor_color(Some(g(cursor)))?
        .set_default_color_palette(Some(Palette(palette)))?;
    Ok(())
}

/// Alt with Ctrl (or Super) drags a block, as Ghostty does off a Mac.
fn block(mods: keys::Mods) -> bool {
    mods.alt && (mods.ctrl || mods.super_)
}

fn ghostty_mods(mods: keys::Mods) -> GhosttyMods {
    let mut m = GhosttyMods::empty();
    for (held, bit) in [
        (mods.shift, GhosttyMods::SHIFT),
        (mods.ctrl, GhosttyMods::CTRL),
        (mods.alt, GhosttyMods::ALT),
        (mods.super_, GhosttyMods::SUPER),
    ] {
        m.set(bit, held);
    }
    m
}
