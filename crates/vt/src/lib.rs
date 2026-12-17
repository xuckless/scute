//! One terminal: libghostty-vt parses the bytes, Seesaw's own sequences come out as signals, the renderer gets
//! rows of styled runs. libghostty types are `!Send`, so a `Term` lives on the thread that draws it.

pub mod keys;
pub mod scan;

use libghostty_vt::color::{Palette, Rgb as GhosttyRgb};
use libghostty_vt::effect::{
    ClipboardLocation, ClipboardWrite, ClipboardWriteError, DesktopNotification, OnBell,
    OnClipboardWrite, OnColorScheme, OnDesktopNotification, OnProgressReport, OnPtyWrite,
    OnPwdChanged, OnRenderHold, OnSize, OnTitleChanged, OnXtversion, ProgressReport, ProgressState,
    Replied,
};
use libghostty_vt::fmt::{Format, Formatter};
use libghostty_vt::focus::Event as FocusEvent;
use libghostty_vt::key::{Action, Encoder, Event, Mods as GhosttyMods};
use libghostty_vt::mode::Mode;
use libghostty_vt::mouse::{
    Action as MouseAction, Button, Encoder as MouseEncoder, EncoderSize, Event as MouseEvent,
    Position,
};
use libghostty_vt::point::{Coordinate, Point};
use libghostty_vt::render::{CellIterator, Dirty, RowIterator};
use libghostty_vt::report::{ColorScheme, SizeReportSize};
use libghostty_vt::screen::{CellWide, Screen};
use libghostty_vt::selection::gesture::{
    Autoscroll, AutoscrollTickEvent, DragEvent, Geometry, Gesture, PressEvent, ReleaseEvent,
};
use libghostty_vt::snapshot::Decoder;
use libghostty_vt::style::{StyleColor, Underline};

/// libghostty's underline styles as ours.
const LINES: &[(Underline, Line)] = &[
    (Underline::None, Line::None),
    (Underline::Single, Line::Single),
    (Underline::Double, Line::Double),
    (Underline::Curly, Line::Curly),
    (Underline::Dotted, Line::Dotted),
    (Underline::Dashed, Line::Dashed),
];
use libghostty_vt::terminal::{CursorStyle, ScrollViewport};
use libghostty_vt::{RenderState, Terminal};
use scan::{Kind, Piece, Scanner};

pub use libghostty_vt::Error;
pub type Result<T> = std::result::Result<T, Error>;

/// Who answers the program's queries (device attributes, cursor reports). A Rex server answers for its own
/// terminals, so a client that answered too would send every reply twice.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Replies {
    Send,
    Drop,
}

/// A sequence Seesaw reads, and the screen row it arrived on (counted from the top of the scrollback).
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
    pub fg: Rgb,
    pub bg: Rgb,
    pub cursor: Option<Cursor>,
    pub cursor_color: Option<Rgb>,
    /// Each row's selected columns, both ends included.
    pub selected: Vec<Option<(u16, u16)>>,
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

/// What a program may do with the clipboard (trust.json `clipboard_write`), set by the app.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ClipboardWrites {
    Allow,
    #[default]
    Deny,
}

/// What libghostty hands back while it parses: our one effect handler, every effect we use registered on it.
struct Effects {
    /// Bytes for the program (query answers, paste). Kept only with `Replies::Send`: a Rex server answers its own.
    replies: Vec<u8>,
    keep_replies: bool,
    /// Since when the program has held the screen (mode 2026); drawing waits for it, a second at most.
    held: Option<std::time::Instant>,
    size: SizeReportSize,
    dark: bool,
    clipboard: ClipboardWrites,
    news: Vec<News>,
}

impl Effects {
    fn new(keep_replies: bool) -> Self {
        Self {
            replies: Vec::new(),
            keep_replies,
            held: None,
            size: SizeReportSize {
                rows: 0,
                columns: 0,
                cell_width: 0,
                cell_height: 0,
            },
            dark: true,
            clipboard: ClipboardWrites::Deny,
            news: Vec::new(),
        }
    }
}

impl OnPtyWrite for Effects {
    fn on_pty_write<'t>(&mut self, _: &'t Terminal<'_>, data: &'t [u8]) {
        if self.keep_replies {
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
        Some(concat!("Seesaw ", env!("CARGO_PKG_VERSION")).as_bytes())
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
        if self.clipboard == ClipboardWrites::Deny {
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

/// Where the stream is: a Rex stream opens with a Ghostty snapshot, held until it is whole.
enum Stage {
    /// The first bytes, held until they show whether a snapshot comes, and if so until it decodes.
    Opening(Vec<u8>),
    Live,
}

/// The most snapshot we hold before giving up on it (Ghostty's own APC limit is 65 MiB).
const MAX_SNAPSHOT: usize = 256 << 20;
const SNAPSHOT_MAGIC: &[u8] = b"GHOSTSNP";

pub struct Term {
    term: Terminal<'static>,
    render: RenderState<'static>,
    rows: RowIterator<'static>,
    cells: CellIterator<'static>,
    /// The rows last drawn: a row libghostty didn't mark dirty is reused, not read again.
    drawn: Vec<Vec<Run>>,
    scanner: Scanner,
    replies: Replies,
    scrollback: usize,
    stage: Stage,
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

impl Term {
    pub fn new(cols: u16, rows: u16, scrollback: usize, replies: Replies) -> Result<Self> {
        Ok(Self {
            term: Self::prepare(Terminal::new(cols, rows)?, scrollback, replies)?,
            render: RenderState::new()?,
            rows: RowIterator::new()?,
            cells: CellIterator::new()?,
            drawn: Vec::new(),
            scanner: Scanner::new(None),
            replies,
            scrollback,
            stage: Stage::Opening(Vec::new()),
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

    fn prepare(
        mut term: Terminal<'static>,
        scrollback: usize,
        replies: Replies,
    ) -> Result<Terminal<'static>> {
        term.set_scrollback_max_lines(Some(scrollback))?;
        term.set_terminfo_name("xterm-256color")?;
        term.register_effects(Effects::new(replies == Replies::Send))?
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
            .with_on_clipboard_write()?;
        Ok(term)
    }

    /// The Rex data connection's nonce, from its WELCOME. Rex messages with any other nonce are dropped.
    pub fn set_nonce(&mut self, nonce: u64) {
        self.scanner.nonce = Some(nonce);
    }

    /// Parse program output. Returns the signals in it, each placed where the cursor was when it came.
    /// A stream that opens with a Ghostty snapshot (Rex sends one) is restored from it first.
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<Signal> {
        let (stage, live) = match std::mem::replace(&mut self.stage, Stage::Live) {
            Stage::Live => (Stage::Live, bytes.to_vec()),
            Stage::Opening(mut held) => {
                held.extend_from_slice(bytes);
                if held.starts_with(SNAPSHOT_MAGIC) {
                    self.restore(held)
                } else if SNAPSHOT_MAGIC.starts_with(&held) {
                    (Stage::Opening(held), Vec::new()) // too short to tell yet
                } else {
                    (Stage::Live, held)
                }
            }
        };
        self.stage = stage;
        self.write_live(&live)
    }

    /// Try to decode the held snapshot. On success the terminal is replaced and the bytes after it are live.
    fn restore(&mut self, held: Vec<u8>) -> (Stage, Vec<u8>) {
        let decoded = Decoder::new_buf(&held).and_then(|d| {
            let mut inc = d.ready()?;
            while inc.next()?.is_some() {}
            let used = inc.decoder().source_offset()?;
            Ok((inc.into_terminal(), used))
        });
        match decoded {
            // The snapshot carries the server's size; Rex follows with a resize message and we send ours.
            Ok((term, used)) => match Self::prepare(term, self.scrollback, self.replies) {
                Ok(t) => {
                    self.term = t;
                    (Stage::Live, held.get(used..).unwrap_or_default().to_vec())
                }
                Err(_) => (Stage::Live, Vec::new()),
            },
            Err(_) if held.len() < MAX_SNAPSHOT => (Stage::Opening(held), Vec::new()),
            Err(_) => (Stage::Live, Vec::new()), // never decoded: drop it rather than print binary
        }
    }

    fn write_live(&mut self, bytes: &[u8]) -> Vec<Signal> {
        let mut signals = Vec::new();
        for piece in self.scanner.push(bytes) {
            match piece {
                Piece::Bytes(b) => self.term.vt_write(&b),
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
                    let (col, row) = self.cursor_on_screen();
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

    /// Bytes the terminal wants to send back to the program (answers to queries). Empty with `Replies::Drop`.
    pub fn take_replies(&mut self) -> Vec<u8> {
        self.effects()
            .map(|e| std::mem::take(&mut e.replies))
            .unwrap_or_default()
    }

    pub fn resize(&mut self, cols: u16, rows: u16, cell_w: u32, cell_h: u32) -> Result<()> {
        if let Some(e) = self.effects() {
            e.size = SizeReportSize {
                rows,
                columns: cols,
                cell_width: cell_w,
                cell_height: cell_h,
            };
        }
        self.term.resize(cols, rows, cell_w, cell_h)
    }

    fn effects(&mut self) -> Option<&mut Effects> {
        self.term.effect_handler_mut::<Effects>().ok()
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

    /// Whether programs may put text on the clipboard (trust.json `clipboard_write`).
    pub fn set_clipboard(&mut self, writes: ClipboardWrites) {
        if let Some(e) = self.effects() {
            e.clipboard = writes;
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
                self.held = None;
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
        let m = ghostty_mods(mods);
        let text = text.filter(|t| !t.is_empty() && !t.chars().any(char::is_control));
        // Shift that already shaped the text (A, !) is spent; the encoder must not add it again.
        let consumed = if text.is_some() && mods.shift {
            GhosttyMods::SHIFT
        } else {
            GhosttyMods::empty()
        };
        let key = keys::key(name);
        self.key
            .set_action(Action::Press)
            .set_key(key)
            .set_mods(m)
            .set_consumed_mods(consumed)
            .set_utf8(text);
        // The event is reused: every key sets its own unshifted codepoint, none ('\0') for keys like arrows, or
        // Enter after "a" would carry an 'a'.
        let single = name.chars().next().filter(|_| name.chars().count() == 1);
        self.key.set_unshifted_codepoint(single.unwrap_or('\0'));
        self.keys.set_options_from_terminal(&self.term);
        let mut out = Vec::new();
        self.keys.encode_to_vec(&self.key, &mut out)?;
        Ok(out)
    }

    /// The colours a program gets when it doesn't choose: the theme's ink, ground, cursor and 16 ANSI colours.
    /// The other 240 are xterm's cube and grey ramp, as every terminal has them.
    pub fn set_colors(&mut self, fg: Rgb, bg: Rgb, cursor: Rgb, ansi: [Rgb; 16]) -> Result<()> {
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
        self.term
            .set_default_fg_color(Some(g(fg)))?
            .set_default_bg_color(Some(g(bg)))?
            .set_default_cursor_color(Some(g(cursor)))?
            .set_default_color_palette(Some(Palette(palette)))?;
        Ok(())
    }

    /// The bytes pasting `text` sends: bracketed when the program asked for it, with anything that could end
    /// the bracket early taken out (libghostty's paste encoder).
    pub fn paste(&self, text: &str) -> Result<Vec<u8>> {
        let bracketed = self.term.mode(Mode::BRACKETED_PASTE)?;
        let mut data = text.as_bytes().to_vec();
        let mut out = vec![0u8; data.len() + 16];
        let n = libghostty_vt::paste::encode(&mut data, bracketed, &mut out)?;
        out.truncate(n);
        Ok(out)
    }

    /// The libghostty terminal, for its key and mouse encoders.
    pub fn ghostty(&self) -> &Terminal<'static> {
        &self.term
    }

    /// A screen row as plain text (for tests, copying and adapters).
    pub fn row_text(&self, row: u32) -> String {
        let cols = self.term.cols().unwrap_or(0);
        let mut text = String::new();
        let mut buf = ['\0'; 16];
        for x in 0..cols {
            let Ok(cell) = self.term.grid_ref(Point::Screen(Coordinate { x, y: row })) else {
                break;
            };
            let n = cell.graphemes(&mut buf).unwrap_or(0);
            if n == 0 {
                text.push(' ');
            }
            text.extend(&buf[..n]);
        }
        text.trim_end().to_owned()
    }

    /// What to draw now, or `None` when nothing changed since the last frame.
    pub fn frame(&mut self) -> Result<Option<Frame>> {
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
        if snap.dirty()? == Dirty::Clean {
            return Ok(None);
        }
        let colors = snap.colors()?;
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
            }),
            _ => None,
        };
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
                match runs.last_mut() {
                    Some(last)
                        if last.look == look
                            && width == 1
                            && text.chars().count() == 1
                            && last.cols == last.text.chars().count() as u16 =>
                    {
                        last.text.push_str(&text);
                        last.cols += 1;
                    }
                    _ => runs.push(Run {
                        col,
                        cols: width,
                        text: text.clone(),
                        look,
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
            fg: colors.foreground.into(),
            bg: colors.background.into(),
            cursor,
            cursor_color: colors.cursor.map(Rgb::from),
            selected,
        }))
    }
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
