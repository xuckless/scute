//! One terminal: libghostty-vt parses the bytes, Seesaw's own sequences come out as signals, the renderer gets
//! rows of styled runs. libghostty types are `!Send`, so a `Term` lives on the thread that draws it.

pub mod keys;
pub mod scan;

use libghostty_vt::color::{Palette, Rgb as GhosttyRgb};
use libghostty_vt::effect::OnPtyWrite;
use libghostty_vt::key::{Action, Encoder, Event, Mods as GhosttyMods};
use libghostty_vt::mode::Mode;
use libghostty_vt::mouse::{
    Action as MouseAction, Button, Encoder as MouseEncoder, EncoderSize, Event as MouseEvent,
    Position,
};
use libghostty_vt::point::{Coordinate, Point};
use libghostty_vt::render::{CellIterator, Dirty, RowIterator};
use libghostty_vt::screen::{CellWide, Screen};
use libghostty_vt::snapshot::Decoder;
use libghostty_vt::style::Underline;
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
    pub underline: bool,
    pub strike: bool,
    pub inverse: bool,
    pub invisible: bool,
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

/// What to draw: the visible rows, the default colours and the cursor.
#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    pub cols: u16,
    pub rows: Vec<Vec<Run>>,
    pub fg: Rgb,
    pub bg: Rgb,
    pub cursor: Option<Cursor>,
    pub cursor_color: Option<Rgb>,
}

/// What libghostty hands back while it parses. Registered as its effect handler.
#[derive(Default)]
struct Effects {
    replies: Vec<u8>,
}
impl OnPtyWrite for Effects {
    fn on_pty_write<'t>(&mut self, _: &'t Terminal<'_>, data: &'t [u8]) {
        self.replies.extend_from_slice(data);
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
    scanner: Scanner,
    replies: Replies,
    scrollback: usize,
    stage: Stage,
    keys: Encoder<'static>,
    mouse: MouseEncoder<'static>,
    wheel: MouseEvent<'static>,
    key: Event<'static>,
}

impl Term {
    pub fn new(cols: u16, rows: u16, scrollback: usize, replies: Replies) -> Result<Self> {
        Ok(Self {
            term: Self::prepare(Terminal::new(cols, rows)?, scrollback, replies)?,
            render: RenderState::new()?,
            rows: RowIterator::new()?,
            cells: CellIterator::new()?,
            scanner: Scanner::new(None),
            replies,
            scrollback,
            stage: Stage::Opening(Vec::new()),
            keys: Encoder::new()?,
            mouse: MouseEncoder::new()?,
            wheel: MouseEvent::new()?,
            key: Event::new()?,
        })
    }

    fn prepare(
        mut term: Terminal<'static>,
        scrollback: usize,
        replies: Replies,
    ) -> Result<Terminal<'static>> {
        term.set_scrollback_max_lines(Some(scrollback))?;
        let effects = term.register_effects(Effects::default())?;
        if replies == Replies::Send {
            effects.with_on_pty_write()?;
        }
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
                            let _ = self.term.resize(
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
        self.term
            .effect_handler_mut::<Effects>()
            .map(|e| std::mem::take(&mut e.replies))
            .unwrap_or_default()
    }

    pub fn resize(&mut self, cols: u16, rows: u16, cell_w: u32, cell_h: u32) -> Result<()> {
        self.term.resize(cols, rows, cell_w, cell_h)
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
    /// What one wheel step at cell (`col`, `row`) of a `cols` x `rows` grid sends the program, if it wants it: a
    /// wheel event when it reports the mouse, an arrow key when it asked for alternate scroll (mode 1007) on the
    /// alternate screen. `None`: the program doesn't want it, so the wheel scrolls our own history.
    pub fn encode_wheel(
        &mut self,
        up: bool,
        (col, row): (u16, u16),
        (cols, rows): (u16, u16),
    ) -> Result<Option<Vec<u8>>> {
        if self.mouse_tracking() {
            // One pixel per cell: the encoder only needs to know which cell the pointer is on.
            self.mouse
                .set_options_from_terminal(&self.term)
                .set_size(EncoderSize {
                    screen_width: u32::from(cols.max(1)),
                    screen_height: u32::from(rows.max(1)),
                    cell_width: 1,
                    cell_height: 1,
                    ..EncoderSize::default()
                })?;
            self.wheel
                .set_action(MouseAction::Press)
                .set_button(Some(if up { Button::Four } else { Button::Five }))
                .set_position(Position {
                    x: f32::from(col) + 0.5,
                    y: f32::from(row) + 0.5,
                });
            let mut out = Vec::new();
            self.mouse.encode_to_vec(&self.wheel, &mut out)?;
            return Ok(Some(out));
        }
        if self.alternate_screen() && self.term.mode(Mode::ALT_SCROLL)? {
            let key = if up { "up" } else { "down" };
            return self.encode_key(key, keys::Mods::default(), None).map(Some);
        }
        Ok(None)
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
        let mut m = GhosttyMods::empty();
        for (held, bit) in [
            (mods.shift, GhosttyMods::SHIFT),
            (mods.ctrl, GhosttyMods::CTRL),
            (mods.alt, GhosttyMods::ALT),
            (mods.super_, GhosttyMods::SUPER),
        ] {
            m.set(bit, held);
        }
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
        if let Some(c) = name.chars().next().filter(|_| name.chars().count() == 1) {
            self.key.set_unshifted_codepoint(c);
        }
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
        let mut rows = Vec::new();
        let mut row_iter = self.rows.update(&snap)?;
        while let Some(row) = row_iter.next() {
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
                    underline: style.underline != Underline::None,
                    strike: style.strikethrough,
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
        snap.set_dirty(Dirty::Clean)?;
        Ok(Some(Frame {
            cols,
            rows,
            fg: colors.foreground.into(),
            bg: colors.background.into(),
            cursor,
            cursor_color: colors.cursor.map(Rgb::from),
        }))
    }
}
