//! One terminal pane: a session's bytes in, the grid out. libghostty parses; we draw each row's runs at their
//! columns with GPUI's text system, and put shown things (pictures) over the rows `see` reserved for them.

use crate::look::{Look, caps, hsla, to_vt, vt};
use crate::menu::{Place, Row};
use base64::Engine as _;
use parallax::gpui::{
    App, Bounds, ClipboardItem, Context, CursorStyle, EventEmitter, FocusHandle, FontStyle,
    FontWeight, HitboxBehavior, Hsla, IntoElement, KeyDownEvent, Modifiers, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, ObjectFit, ParentElement, PathBuilder, Pixels,
    Point, Render, ScrollEvent, SharedString, Size, StrikethroughStyle, Styled, StyledImage, Task,
    TextAlign, TextRun, UnderlineStyle, Window, canvas, div, fill, img, point, px, size,
};
use parallax::gpui::{CornerShape, Corners};
use parallax::motion::{Curves, Timing};
use parallax::prelude::*;
use seesaw_config::Chord;
use seesaw_config::see::{Kind as ShowKind, Show};
use seesaw_session::{Answers, Input, Output, Pane};
use seesaw_vt::scan::{Kind, fields};
use seesaw_vt::{CursorShape, Frame, Pointer, Press, Replies, Surface, Term};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

/// What an agent (or any program) last said about itself, from OSC 7501 or Rex's program status.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Status {
    pub state: String,
    pub message: String,
}

/// Where the pane's program is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Life {
    Running,
    Exited(Option<i32>),
    Closed(String),
}

/// Something shown in the scrollback, anchored to the screen row it arrived on.
struct Shown {
    row: u32,
    col: u16,
    show: Show,
}

/// What a pane asks of the window around it.
pub enum PaneEvent {
    /// An app action by its `ui.json` name, such as `newTab`, from the pane's menu.
    Action(&'static str),
}

pub struct TermPane {
    term: Term,
    pane: Pane,
    frame: Option<Rc<Frame>>,
    pub focus: FocusHandle,
    look: Look,
    chords: Rc<Vec<(String, Chord)>>,
    zoom: f32,
    pub grid: (u16, u16),
    /// The grid's area as last laid out.
    area: Size<Pixels>,
    /// Where the grid starts in the window, and a cell's size, as last laid out (the wheel finds its cell by them).
    origin: Point<Pixels>,
    cell_size: (Pixels, Pixels),
    scroll_rows: f32,
    pub status: Status,
    pub life: Life,
    pub place: String,
    shown: Vec<Shown>,
    /// The caret's half of its blink: shown or not. Output brings it back at once.
    caret_on: bool,
    /// Where the right-click menu is open, if it is.
    menu_at: Option<Point<Pixels>>,
    /// A button went down over this grid and isn't up yet: its moves and its release are ours, wherever they land.
    pressing: bool,
    /// Scrolls the view while a selection drag is past the top or bottom edge.
    _autoscroll: Option<Task<()>>,
    /// Whether the pane had the keys at its last draw, so a change is told to a program that asked (mode 1004).
    had_focus: bool,
    _pump: Task<()>,
    _blink: Task<()>,
}

impl EventEmitter<PaneEvent> for TermPane {}

/// `ui.json` `prompt.caret` → the shape a program's block cursor is drawn as.
const CARETS: &[(&str, CursorShape)] = &[
    ("bar", CursorShape::Bar),
    ("block", CursorShape::Block),
    ("underline", CursorShape::Underline),
];

/// The pane's right-click menu: (label, action, icon); an empty label is a separator. Add a row to add an item; its
/// shortcut comes from the action's binding in `ui.json`.
const MENU: &[(&str, &str, &str)] = &[
    ("Copy", "copy", "copy"),
    ("Paste", "paste", "paste"),
    ("", "", ""),
    ("New tab", "newTab", "plus"),
    ("Close tab", "closeTab", "x"),
    ("", "", ""),
    ("Next theme", "theme", "contrast"),
];

impl TermPane {
    pub fn new(
        pane: Pane,
        look: Look,
        chords: Rc<Vec<(String, Chord)>>,
        cx: &mut Context<Self>,
    ) -> Self {
        let replies = if pane.answers == Answers::Us {
            Replies::Send
        } else {
            Replies::Drop
        };
        let mut term = Term::new(80, 24, 10_000, replies).unwrap_or_else(|e| {
            log::error!("terminal: {e:?}");
            std::process::exit(1)
        });
        Self::colour(&mut term, &look);
        let output = pane.output.clone();
        let pump = cx.spawn(async move |this, cx| {
            while let Ok(first) = output.recv().await {
                let mut batch = vec![first];
                while let Ok(more) = output.try_recv() {
                    batch.push(more);
                    if batch.len() >= 256 {
                        break;
                    }
                }
                let alive = this.update(cx, |p, cx| {
                    for out in batch {
                        p.take(out);
                    }
                    cx.notify();
                });
                if alive.is_err() {
                    break;
                }
            }
        });
        let period = Duration::from_millis(look.ui.prompt.blink as u64);
        let blink = cx.spawn(async move |this, cx| {
            if period.is_zero() {
                return;
            }
            loop {
                cx.background_executor().timer(period).await;
                let alive = this.update(cx, |p, cx| {
                    p.caret_on = !p.caret_on;
                    cx.notify();
                });
                if alive.is_err() {
                    break;
                }
            }
        });
        Self {
            term,
            caret_on: true,
            menu_at: None,
            pressing: false,
            _autoscroll: None,
            had_focus: false,
            _blink: blink,
            place: pane.place.clone(),
            pane,
            frame: None,
            focus: cx.focus_handle(),
            look,
            chords,
            zoom: 1.0,
            grid: (0, 0),
            area: Size::default(),
            origin: Point::default(),
            cell_size: (px(1.), px(1.)),
            scroll_rows: 0.0,
            status: Status::default(),
            life: Life::Running,
            shown: Vec::new(),
            _pump: pump,
        }
    }

    fn colour(term: &mut Term, look: &Look) {
        let r = &look.roles;
        let ansi = look.ansi.map(to_vt);
        if let Err(e) = term.set_colors(to_vt(r.ink), to_vt(r.ground), to_vt(r.accent), ansi) {
            log::warn!("terminal colours: {e:?}");
        }
    }

    pub fn set_look(&mut self, look: Look, cx: &mut Context<Self>) {
        Self::colour(&mut self.term, &look);
        self.look = look;
        self.frame = None;
        cx.notify();
    }

    /// Rex or this machine: who runs the program.
    pub fn via(&self) -> &'static str {
        if self.pane.answers == Answers::Server {
            "rex"
        } else {
            "local"
        }
    }

    /// (host, path) of the working directory from OSC 7 (`file://host/path`), home as `~`.
    pub fn whereabouts(&self) -> (String, String) {
        let url = self.term.pwd();
        let rest = url.strip_prefix("file://").unwrap_or(&url);
        let (host, path) = rest
            .split_once('/')
            .map_or((String::new(), rest.to_owned()), |(h, p)| {
                (h.to_owned(), format!("/{p}"))
            });
        let path = path.replace("%20", " ");
        let home = std::env::var("HOME").unwrap_or_default();
        let path = match path.strip_prefix(&home) {
            Some(tail) if !home.is_empty() => format!("~{tail}"),
            _ => path,
        };
        (host, path)
    }

    /// The colour the program paints most of its top row in (its own ground where it paints none): the pane header
    /// wears it, so the header and the program's first row read as one surface.
    pub fn top_ground(&self) -> Option<Hsla> {
        let frame = self.frame.as_ref()?;
        let mut cover: Vec<(seesaw_vt::Rgb, u16)> = vec![(frame.bg, frame.cols)];
        for run in frame.rows.first()? {
            let bg = if run.look.inverse {
                run.look.fg.unwrap_or(frame.fg)
            } else {
                run.look.bg.unwrap_or(frame.bg)
            };
            cover[0].1 = cover[0].1.saturating_sub(run.cols);
            match cover.iter_mut().find(|(c, _)| *c == bg) {
                Some((_, n)) => *n += run.cols,
                None => cover.push((bg, run.cols)),
            }
        }
        cover
            .into_iter()
            .max_by_key(|(_, n)| *n)
            .map(|(c, _)| vt(c))
    }

    /// What the tab is called and what is under its name. A shell's own `user@host:path` title becomes the folder,
    /// with the host under it; a program's title stays, with the path under it.
    pub fn names(&self) -> (String, String) {
        let (host, path) = self.whereabouts();
        let title = self.term.title();
        let prompt = title.contains('@') && title.contains(':') && !title.contains(' ');
        let folder = path
            .rsplit('/')
            .find(|s| !s.is_empty())
            .unwrap_or(&path)
            .to_owned();
        match (prompt || title.is_empty(), folder.is_empty()) {
            (true, false) => (
                folder,
                if path.len() > 1 && path.contains('/') {
                    path
                } else {
                    host
                },
            ),
            (true, true) => (self.place.clone(), host),
            (false, _) => (title, path),
        }
    }

    pub fn zoom(&mut self, by: f32, cx: &mut Context<Self>) {
        self.zoom = if by == 0.0 {
            1.0
        } else {
            (self.zoom + by).clamp(0.6, 3.0)
        };
        cx.notify();
    }

    /// One message from the session.
    fn take(&mut self, out: Output) {
        match out {
            Output::Bytes(b) => {
                self.caret_on = true;
                for s in self.term.feed(&b) {
                    match s.kind {
                        Kind::See => {
                            if let Some(show) = Show::decode(&fields(&s.body)) {
                                self.shown.push(Shown {
                                    row: s.row,
                                    col: s.col,
                                    show,
                                });
                            }
                        }
                        Kind::Status => self.status = status(&fields(&s.body)),
                        Kind::Prompt | Kind::Rex => {}
                    }
                }
                let reply = self.term.take_replies();
                if !reply.is_empty() {
                    self.send(Input::Bytes(reply));
                }
            }
            Output::Nonce(n) => self.term.set_nonce(n),
            Output::Event { name, payload } if name == "program_status_changed" => {
                let record = &payload["record"];
                let decoded = record["msg"]
                    .as_str()
                    .and_then(|m| base64::engine::general_purpose::STANDARD.decode(m).ok());
                self.status = Status {
                    state: record["state"].as_str().unwrap_or_default().to_owned(),
                    message: decoded
                        .map(|m| String::from_utf8_lossy(&m).into_owned())
                        .unwrap_or_default(),
                };
            }
            Output::Event { name, .. } if name == "program_status_removed" => {
                self.status = Status::default()
            }
            Output::Event { .. } => {}
            Output::Exited(code) => self.life = Life::Exited(code),
            Output::Closed(why) => {
                if self.life == Life::Running {
                    self.life = Life::Closed(why);
                }
            }
        }
    }

    /// Takes the terminal back from any other client of its session, at this pane's size.
    pub fn claim(&self) {
        self.send(Input::Claim);
    }

    fn send(&self, input: Input) {
        if self.pane.input.try_send(input).is_err() {
            log::warn!("the session is gone; input dropped");
        }
    }

    pub fn paste(&mut self, cx: &mut Context<Self>) {
        let text = cx.read_from_clipboard().and_then(|c| c.text());
        self.paste_text(text);
    }

    fn paste_text(&mut self, text: Option<String>) {
        let Some(text) = text else {
            return;
        };
        match self.term.paste(&text) {
            Ok(bytes) => self.send(Input::Bytes(bytes)),
            Err(e) => log::warn!("paste: {e:?}"),
        }
    }

    /// Puts the selection on the clipboard.
    pub fn copy(&mut self, cx: &mut Context<Self>) {
        match self.term.selected_text() {
            Ok(Some(text)) => cx.write_to_clipboard(ClipboardItem::new_string(text)),
            Ok(None) => {}
            Err(e) => log::warn!("copy: {e:?}"),
        }
    }

    /// The grid's size, for the pointer.
    fn surface(&self) -> Surface {
        let (cell_w, line) = self.cell_size;
        Surface {
            cell_w: f32::from(cell_w),
            cell_h: f32::from(line),
            width: f32::from(cell_w) * f32::from(self.grid.0),
            height: f32::from(line) * f32::from(self.grid.1),
        }
    }

    /// The pointer over (or, while a button is held, anywhere after a press on) the grid. A right press opens our
    /// menu and a middle press pastes the primary selection, unless the program reports the mouse and Shift isn't
    /// held; everything else goes to the terminal, which selects or reports it.
    fn pointer(&mut self, what: Pointer, at: Point<Pixels>, m: &Modifiers, cx: &mut Context<Self>) {
        let mods = mods(m);
        let ours = !self.term.mouse_tracking() || m.shift;
        match what {
            Pointer::Down(Press::Right) if ours => {
                self.menu_at = Some(at);
                cx.notify();
                return;
            }
            Pointer::Down(Press::Middle) if ours => {
                self.paste_text(cx.read_from_primary().and_then(|c| c.text()));
                return;
            }
            Pointer::Down(_) => self.pressing = true,
            Pointer::Up(_) if !self.pressing => return,
            Pointer::Up(_) => self.pressing = false,
            Pointer::Move => {}
        }
        let local = at - self.origin;
        match self.term.pointer(
            what,
            (f32::from(local.x), f32::from(local.y)),
            mods,
            self.surface(),
        ) {
            Ok(bytes) if !bytes.is_empty() => self.send(Input::Bytes(bytes)),
            Ok(_) => {}
            Err(e) => log::warn!("pointer: {e:?}"),
        }
        // A drag past the top or bottom edge scrolls on its own, a row every 15 ms (libghostty's suggestion), until it
        // comes back or ends.
        if self.term.wants_autoscroll() && self._autoscroll.is_none() {
            self._autoscroll = Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(15))
                        .await;
                    let more = this.update(cx, |p, cx| {
                        let more = p.term.autoscroll(p.surface()).unwrap_or(false);
                        if !more {
                            p._autoscroll = None;
                        }
                        cx.notify();
                        more
                    });
                    if !matches!(more, Ok(true)) {
                        break;
                    }
                }
            }));
        }
        // A finished selection is the primary selection, as on every Linux terminal.
        if what == Pointer::Up(Press::Left)
            && let Ok(Some(text)) = self.term.selected_text()
        {
            cx.write_to_primary(ClipboardItem::new_string(text));
        }
        cx.notify();
    }

    fn key(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) {
        let k = &ev.keystroke;
        let m = &k.modifiers;
        let app_key = self.chords.iter().any(|(_, c)| {
            c.ctrl == m.control
                && c.shift == m.shift
                && c.alt == m.alt
                && c.super_ == m.platform
                && c.key == k.key
        });
        if app_key {
            return; // bubbles up to the window's shortcuts
        }
        match self.term.encode_key(&k.key, mods(m), k.key_char.as_deref()) {
            Ok(bytes) if !bytes.is_empty() => {
                let _ = self.term.scroll_to_bottom();
                let _ = self.term.clear_selection();
                self.send(Input::Bytes(bytes));
                cx.stop_propagation();
            }
            Ok(_) => {}
            Err(e) => log::warn!("key {}: {e:?}", k.key),
        }
    }

    fn wheel(&mut self, ev: &ScrollEvent, line: Pixels, cx: &mut Context<Self>) {
        self.scroll_rows += f32::from(ev.delta.pixel_delta(line).y) / f32::from(line);
        let rows = self.scroll_rows.trunc();
        if rows == 0.0 {
            return;
        }
        self.scroll_rows -= rows;
        let at = ev.position - self.origin;
        let at = (f32::from(at.x), f32::from(at.y));
        for _ in 0..rows.abs() as usize {
            match self.term.encode_wheel(rows > 0.0, at, self.surface()) {
                Ok(Some(b)) => self.send(Input::Bytes(b)),
                Ok(None) => {
                    if let Err(e) = self.term.scroll(-(rows.signum() as isize)) {
                        log::warn!("scroll: {e:?}");
                    }
                }
                Err(e) => log::warn!("wheel: {e:?}"),
            }
        }
        cx.notify();
    }

    /// Cell size for the current type and zoom.
    fn cell(&self, window: &mut Window) -> (Pixels, Pixels, Pixels) {
        let t = &self.look.ui.kind;
        let font_size = px(t.size * self.zoom);
        let line = px(t.row * self.zoom);
        let id = window
            .text_system()
            .resolve_font(&self.look.mono(FontWeight::NORMAL, FontStyle::Normal));
        let width = window
            .text_system()
            .advance(id, font_size, 'M')
            .map(|s| s.width)
            .unwrap_or(font_size * 0.6);
        // Whole device pixels per cell, so every glyph and cell edge lands on the pixel grid at any scale (1.25 too):
        // a fractional cell smears text and leaves seams between rows.
        let scale = window.scale_factor();
        let snap = |v: Pixels| px((f32::from(v) * scale).round().max(1.0) / scale);
        (font_size, snap(width), snap(line))
    }

    /// The pane was laid out at `bounds`: fit the grid to it and tell the session.
    fn fit(&mut self, bounds: Bounds<Pixels>, cell_w: Pixels, line: Pixels) {
        self.area = bounds.size;
        self.origin = bounds.origin;
        let cols = (f32::from(bounds.size.width) / f32::from(cell_w))
            .floor()
            .max(2.0) as u16;
        let rows = (f32::from(bounds.size.height) / f32::from(line))
            .floor()
            .max(1.0) as u16;
        // The cells stretch by the leftover fraction so the grid covers the sheet edge to edge, no margin.
        self.cell_size = (
            bounds.size.width / f32::from(cols),
            bounds.size.height / f32::from(rows),
        );
        if (cols, rows) == self.grid {
            return;
        }
        self.grid = (cols, rows);
        let (w, h) = (
            f32::from(cell_w).round() as u16,
            f32::from(line).round() as u16,
        );
        // A Rex screen resizes when Rex says it did, in its stream (seesaw-vt); a local one at once.
        if self.pane.answers != Answers::Server
            && let Err(e) = self.term.resize(cols, rows, u32::from(w), u32::from(h))
        {
            log::warn!("resize: {e:?}");
        }
        self.send(Input::Resize {
            cols,
            rows,
            cell_w: w,
            cell_h: h,
        });
    }
}

fn status(f: &[(String, String)]) -> Status {
    let get = |k: &str| {
        f.iter()
            .find(|(key, _)| key == k)
            .map(|(_, v)| v.as_str())
            .unwrap_or_default()
    };
    let msg = base64::engine::general_purpose::STANDARD
        .decode(get("msg"))
        .unwrap_or_default();
    Status {
        state: get("state").to_owned(),
        message: String::from_utf8_lossy(&msg).into_owned(),
    }
}

impl Render for TermPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        match self.term.frame() {
            Ok(Some(f)) => self.frame = Some(Rc::new(f)),
            Ok(None) => {}
            Err(e) => log::warn!("frame: {e:?}"),
        }
        let (font_size, cell_w, line) = self.cell(window);
        // Shown things sit on the grid as drawn: its cells stretched edge to edge (`fit`).
        let (grid_w, grid_h) = self.cell_size;
        let focused = self.focus.is_focused(window);
        let frame = self.frame.clone();
        let look = self.look.clone();
        let this = cx.entity().downgrade();
        let mouse = this.clone();
        let tracking = self.term.mouse_tracking();
        // A program that asked (mode 1004) hears when this pane gains or loses the keys.
        if focused != self.had_focus {
            self.had_focus = focused;
            match self.term.encode_focus(focused) {
                Ok(bytes) if !bytes.is_empty() => self.send(Input::Bytes(bytes)),
                Ok(_) => {}
                Err(e) => log::warn!("focus: {e:?}"),
            }
        }
        let top = self.term.viewport_top();
        let rows_on_screen = u32::from(self.grid.1);
        // The cursor glides to its new cell (`prompt.glide` ms); it jumps under reduce motion.
        let glide = Timing::new(
            Duration::from_millis(look.ui.prompt.glide as u64),
            Curves::EASE_OUT,
        );
        let id = cx.entity_id();
        let caret_on = self.caret_on || !focused;
        let cursor_at = frame
            .as_ref()
            .and_then(|f| f.cursor)
            .filter(|_| caret_on)
            .map(|c| {
                (
                    window.animated(
                        ("cursor-x", id.as_u64()),
                        f32::from(c.col),
                        glide.clone(),
                        cx,
                    ),
                    window.animated(
                        ("cursor-y", id.as_u64()),
                        f32::from(c.row),
                        glide.clone(),
                        cx,
                    ),
                )
            });
        let span = self.term.span();

        // Pictures `see` asked for, wherever their rows are on screen now.
        let shown = self
            .shown
            .iter()
            .filter(|s| s.row + u32::from(s.show.rows) > top && s.row < top + rows_on_screen);
        let pictures = shown
            .map(|s| {
                let y = (s.row as f32 - top as f32) * f32::from(grid_h);
                let x = f32::from(s.col) * f32::from(grid_w);
                let (w, h) = (
                    f32::from(s.show.cols) * f32::from(grid_w),
                    f32::from(s.show.rows) * f32::from(grid_h),
                );
                let body = match s.show.kind {
                    ShowKind::Image => img(PathBuf::from(&s.show.src))
                        .size_full()
                        .object_fit(ObjectFit::Cover)
                        .into_any_element(),
                    ShowKind::Video | ShowKind::Web => div()
                        .size_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(hsla(look.roles.well))
                        .text_color(hsla(look.roles.ink2))
                        .child(SharedString::from(format!(
                            "{} · click to load",
                            s.show.src
                        )))
                        .into_any_element(),
                };
                div()
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(w))
                    .h(px(h))
                    .rounded(px(look.ui.inlay.radius))
                    .corner_shape(parallax::gpui::CornerShape::Continuous)
                    .overflow_hidden()
                    .child(body)
            })
            .collect::<Vec<_>>();

        let me = cx.entity().downgrade();
        let menu = self.menu_at.map(|at| {
            let rows = MENU
                .iter()
                .map(|(label, action, glyph)| match *label {
                    "" => Row::Line,
                    _ => Row::Item {
                        icon: glyph,
                        label: (*label).into(),
                        keys: caps(&self.chords, action).join(" "),
                        on: false,
                        pick: *action,
                    },
                })
                .collect();
            let (pick, close) = (me.clone(), me.clone());
            crate::menu::panel(
                "pane-menu",
                &self.look,
                rows,
                Place::At(at),
                move |action, _, cx| {
                    let _ = pick.update(cx, |p, cx| {
                        p.menu_at = None;
                        cx.emit(PaneEvent::Action(action));
                        cx.notify()
                    });
                },
                move |_, cx| {
                    let _ = close.update(cx, |p, cx| {
                        p.menu_at = None;
                        cx.notify()
                    });
                },
            )
        });
        div()
            .id("pane")
            .track_focus(&self.focus)
            .key_context("Terminal")
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .on_key_down(cx.listener(|p, ev: &KeyDownEvent, _, cx| p.key(ev, cx)))
            .on_scroll(cx.listener(move |p, ev: &ScrollEvent, _, cx| p.wheel(ev, line, cx)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|p, _, window, cx| window.focus(&p.focus, cx)),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|p, _, window, cx| window.focus(&p.focus, cx)),
            )
            .children(menu)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .child(
                        canvas(
                            move |bounds, window, cx| {
                                let _ = this.update(cx, |p, _| p.fit(bounds, cell_w, line));
                                window.insert_hitbox(bounds, HitboxBehavior::Normal)
                            },
                            move |bounds, hitbox, window, cx| {
                                // Text under the pointer reads as selectable, unless the program has the mouse.
                                if !tracking {
                                    window.set_cursor_style(CursorStyle::IBeam, &hitbox);
                                }
                                // A press starts over the grid; its drag and release follow wherever they go.
                                let (down, up, moved) =
                                    (mouse.clone(), mouse.clone(), mouse.clone());
                                let over = hitbox.clone();
                                window.on_mouse_event(
                                    move |ev: &MouseDownEvent, phase, window, cx| {
                                        if phase.bubble() && over.is_hovered(window) {
                                            let what = Pointer::Down(press(ev.button));
                                            let _ = down.update(cx, |p, cx| {
                                                p.pointer(what, ev.position, &ev.modifiers, cx)
                                            });
                                        }
                                    },
                                );
                                window.on_mouse_event(move |ev: &MouseUpEvent, phase, _, cx| {
                                    if phase.bubble() {
                                        let what = Pointer::Up(press(ev.button));
                                        let _ = up.update(cx, |p, cx| {
                                            p.pointer(what, ev.position, &ev.modifiers, cx)
                                        });
                                    }
                                });
                                window.on_mouse_event(
                                    move |ev: &MouseMoveEvent, phase, window, cx| {
                                        if phase.bubble() {
                                            let _ = moved.update(cx, |p, cx| {
                                                if p.pressing
                                                    || (p.term.mouse_tracking()
                                                        && hitbox.is_hovered(window))
                                                {
                                                    p.pointer(
                                                        Pointer::Move,
                                                        ev.position,
                                                        &ev.modifiers,
                                                        cx,
                                                    );
                                                }
                                            });
                                        }
                                    },
                                );
                                if let Some(frame) = frame {
                                    paint(
                                        &frame, &look, bounds, font_size, focused, cursor_at, span,
                                        window, cx,
                                    );
                                }
                            },
                        )
                        .absolute()
                        .inset_0(),
                    )
                    .children(pictures),
            )
    }
}

/// GPUI's modifiers as the terminal's.
fn mods(m: &Modifiers) -> seesaw_vt::keys::Mods {
    seesaw_vt::keys::Mods {
        shift: m.shift,
        ctrl: m.control,
        alt: m.alt,
        super_: m.platform,
    }
}

/// GPUI's buttons as the terminal's (the back and forward buttons count as middle).
fn press(b: MouseButton) -> Press {
    match b {
        MouseButton::Left => Press::Left,
        MouseButton::Right => Press::Right,
        _ => Press::Middle,
    }
}

/// How a Powerline glyph fills its cell. Drawn by us, not the font, so it fills the cell edge to edge and meets the
/// segment beside it (a font's glyph is shrunk to fit and leaves a stub).
enum Sprite {
    /// A filled polygon, in fractions of the cell.
    Fill(&'static [(f32, f32)]),
    /// A one-pixel line through these points.
    Line(&'static [(f32, f32)]),
    /// A half disc bulging right (or left), filled or as a line: radius the smaller of the width and half the height.
    Round { right: bool, filled: bool },
}

/// Ported from Ghostty's `src/font/sprite/draw/powerline.zig` (MIT, Mitchell Hashimoto and Ghostty contributors; see
/// NOTICE): the geometric Powerline and Powerline Extra glyphs. Add a row to draw another.
const SPRITES: &[(char, Sprite)] = &[
    ('\u{E0B0}', Sprite::Fill(&[(0., 0.), (1., 0.5), (0., 1.)])),
    ('\u{E0B1}', Sprite::Line(&[(0., 0.), (1., 0.5), (0., 1.)])),
    ('\u{E0B2}', Sprite::Fill(&[(1., 0.), (0., 0.5), (1., 1.)])),
    ('\u{E0B3}', Sprite::Line(&[(1., 0.), (0., 0.5), (1., 1.)])),
    (
        '\u{E0B4}',
        Sprite::Round {
            right: true,
            filled: true,
        },
    ),
    (
        '\u{E0B5}',
        Sprite::Round {
            right: true,
            filled: false,
        },
    ),
    (
        '\u{E0B6}',
        Sprite::Round {
            right: false,
            filled: true,
        },
    ),
    (
        '\u{E0B7}',
        Sprite::Round {
            right: false,
            filled: false,
        },
    ),
    ('\u{E0B8}', Sprite::Fill(&[(0., 0.), (1., 1.), (0., 1.)])),
    ('\u{E0B9}', Sprite::Line(&[(0., 0.), (1., 1.)])),
    ('\u{E0BA}', Sprite::Fill(&[(1., 0.), (1., 1.), (0., 1.)])),
    ('\u{E0BB}', Sprite::Line(&[(1., 0.), (0., 1.)])),
    ('\u{E0BC}', Sprite::Fill(&[(0., 0.), (1., 0.), (0., 1.)])),
    ('\u{E0BD}', Sprite::Line(&[(1., 0.), (0., 1.)])),
    ('\u{E0BE}', Sprite::Fill(&[(0., 0.), (1., 0.), (1., 1.)])),
    ('\u{E0BF}', Sprite::Line(&[(0., 0.), (1., 1.)])),
];

/// Draws `ch` in the cell at `o` when it is one of ours; false when the font should.
fn sprite(
    ch: char,
    o: Point<Pixels>,
    cell: Size<Pixels>,
    colour: Hsla,
    window: &mut Window,
) -> bool {
    let Some((_, shape)) = SPRITES.iter().find(|(c, _)| *c == ch) else {
        return false;
    };
    let (w, h) = (f32::from(cell.width), f32::from(cell.height));
    let at = |(x, y): (f32, f32)| point(o.x + px(x * w), o.y + px(y * h));
    let line = px(1. / window.scale_factor()).max(px(1.));
    let mut path = match shape {
        Sprite::Fill(_) | Sprite::Round { filled: true, .. } => PathBuilder::fill(),
        Sprite::Line(_) | Sprite::Round { filled: false, .. } => PathBuilder::stroke(line),
    };
    match shape {
        Sprite::Fill(points) => {
            path.add_polygon(&points.iter().map(|p| at(*p)).collect::<Vec<_>>(), true)
        }
        Sprite::Line(points) => {
            path.add_polygon(&points.iter().map(|p| at(*p)).collect::<Vec<_>>(), false)
        }
        Sprite::Round { right, filled } => {
            // Two quarter arcs joined by a straight side, as Ghostty draws it, mirrored for the left-facing ones.
            let r = w.min(h / 2.);
            let k = (std::f32::consts::SQRT_2 - 1.) * 4. / 3.;
            let x = |v: f32| if *right { v } else { w - v };
            let p = |a: f32, b: f32| point(o.x + px(x(a)), o.y + px(b));
            path.move_to(p(0., 0.));
            path.cubic_bezier_to(p(r, r), p(r * k, 0.), p(r, r - r * k));
            path.line_to(p(r, h - r));
            path.cubic_bezier_to(p(0., h), p(r, h - r + r * k), p(r * k, h));
            if *filled {
                path.close();
            }
        }
    }
    match path.build() {
        Ok(path) => window.paint_path(path, colour),
        Err(e) => log::warn!("sprite {ch:?}: {e:?}"),
    }
    true
}

/// Draw one frame: backgrounds, the selection, the cursor, then text. Every character sits at its own cell, so text
/// can't drift off the grid (Ghostty places glyphs the same way).
#[allow(clippy::too_many_arguments)]
fn paint(
    frame: &Frame,
    look: &Look,
    bounds: Bounds<Pixels>,
    font_size: Pixels,
    focused: bool,
    cursor_at: Option<(f32, f32)>,
    span: (u64, u64, u64),
    window: &mut Window,
    cx: &mut App,
) {
    let default_fg = vt(frame.fg);
    let scale = window.scale_factor();
    let origin = point(
        px((f32::from(bounds.origin.x) * scale).round() / scale),
        px((f32::from(bounds.origin.y) * scale).round() / scale),
    );
    // The grid covers the sheet edge to edge: each cell takes its share of it (fit stretched the grid to match).
    let rows = frame.rows.len().max(1);
    let cell_w = (bounds.right() - origin.x) / f32::from(frame.cols.max(1));
    let line = (bounds.bottom() - origin.y) / rows as f32;
    // The sheet's round corners are the terminal's too (ui.json `pane.radius`); under the pane header only the bottom two.
    let r = px(look.ui.pane.radius);
    let top = if look.ui.pane.header { px(0.) } else { r };
    let round = |cell: Bounds<Pixels>, colour: Hsla| {
        let edge = |a: Pixels, b: Pixels| (a - b).abs() < px(0.5);
        let (left, right) = (
            edge(cell.left(), bounds.left()),
            edge(cell.right(), bounds.right()),
        );
        let (up, down) = (
            edge(cell.top(), bounds.top()),
            edge(cell.bottom(), bounds.bottom()),
        );
        let pick = |on: bool, radius: Pixels| if on { radius } else { px(0.) };
        let mut q = fill(cell, colour);
        q.corner_radii = Corners {
            top_left: pick(left && up, top),
            top_right: pick(right && up, top),
            bottom_left: pick(left && down, r),
            bottom_right: pick(right && down, r),
        };
        q.corner_shape = CornerShape::Continuous;
        q
    };
    // The whole sheet in the terminal's own ground first (a program may change it, OSC 11).
    window.paint_quad(round(bounds, vt(frame.bg)));
    let at = |col: u16, row: usize| {
        point(
            origin.x + cell_w * f32::from(col),
            origin.y + line * row as f32,
        )
    };
    for (y, runs) in frame.rows.iter().enumerate() {
        for run in runs {
            // Inverse paints the text colour behind the cell.
            let bg = if run.look.inverse {
                Some(run.look.fg.map(vt).unwrap_or(default_fg))
            } else {
                run.look.bg.map(vt)
            };
            if let Some(bg) = bg {
                let cell = Bounds::new(at(run.col, y), size(cell_w * f32::from(run.cols), line));
                window.paint_quad(round(cell, bg));
            }
        }
    }
    // The selection, over the cell colours and under the text.
    for (y, cols) in frame.selected.iter().enumerate() {
        if let Some((from, to)) = cols {
            window.paint_quad(fill(
                Bounds::new(
                    at(*from, y),
                    size(cell_w * f32::from(to.saturating_sub(*from) + 1), line),
                ),
                hsla(look.roles.select),
            ));
        }
    }
    let snap = |v: f32| px((v * scale).round() / scale);
    if let (Some(c), Some((gx, gy))) = (frame.cursor, cursor_at) {
        let colour: Hsla = frame
            .cursor_color
            .map(vt)
            .unwrap_or(hsla(look.roles.accent));
        let o = point(
            snap(f32::from(origin.x) + gx * f32::from(cell_w)),
            snap(f32::from(origin.y) + gy * f32::from(line)),
        );
        let hair = px(1. / scale);
        let bar = px((2. * scale).round() / scale);
        let soft = px(2.);
        // A program's block becomes our caret (`prompt.caret`): a thin insert, as a text editor's. A program that
        // asks for a bar or an underline gets it.
        let shape = match (focused, c.shape) {
            (false, _) => CursorShape::Hollow,
            (true, CursorShape::Block) => CARETS
                .iter()
                .find(|(name, _)| *name == look.ui.prompt.caret)
                .map_or(CursorShape::Bar, |(_, shape)| *shape),
            (true, shape) => shape,
        };
        let quad = |b: Bounds<Pixels>| fill(b, colour).corner_radii(soft);
        match shape {
            CursorShape::Block => {
                // A soft glow first, then the block: the cursor reads as lit, not stamped.
                window.paint_drop_shadows(
                    Bounds::new(o, size(cell_w, line)),
                    soft.into(),
                    parallax::gpui::CornerShape::Continuous,
                    &[parallax::gpui::BoxShadow {
                        color: Hsla { a: 0.35, ..colour },
                        offset: point(px(0.), px(0.)),
                        blur_radius: px(10.),
                        spread_radius: px(0.),
                        inset: false,
                    }],
                );
                window.paint_quad(quad(Bounds::new(o, size(cell_w, line))));
            }
            CursorShape::Bar => window.paint_quad(quad(Bounds::new(o, size(bar, line)))),
            CursorShape::Underline => window.paint_quad(quad(Bounds::new(
                point(o.x, o.y + line - bar),
                size(cell_w, bar),
            ))),
            CursorShape::Hollow => window.paint_quad(
                fill(
                    Bounds::new(o, size(cell_w, line)),
                    parallax::gpui::transparent_black(),
                )
                .corner_radii(soft)
                .border_widths(hair)
                .border_color(colour),
            ),
        }
    }
    // The history thumb, only while you are looking back.
    let (offset, shown, total) = span;
    if total > shown && offset + shown < total {
        let h = f32::from(bounds.size.height);
        let len = (h * shown as f32 / total as f32).max(24.);
        let top = (h - len) * offset as f32 / (total - shown) as f32;
        let w = px(3.);
        window.paint_quad(
            fill(
                Bounds::new(
                    point(bounds.right() - w - px(2.), bounds.top() + px(top)),
                    size(w, px(len)),
                ),
                Hsla {
                    a: 0.28,
                    ..hsla(look.roles.ink)
                },
            )
            .corner_radii(w / 2.),
        );
    }
    for (y, runs) in frame.rows.iter().enumerate() {
        for run in runs {
            if run.look.invisible || run.text.trim().is_empty() {
                continue;
            }
            let mut fg = run.look.fg.map(vt).unwrap_or(default_fg);
            if run.look.inverse {
                fg = run.look.bg.map(vt).unwrap_or(vt(frame.bg));
            }
            if run.look.faint {
                fg.a *= 0.6;
            }
            let on_cursor = frame
                .cursor
                .filter(|c| focused && c.shape == CursorShape::Block && usize::from(c.row) == y)
                // Ink flips to the cursor's colour only once the glide has landed on this cell.
                .filter(|c| {
                    cursor_at.is_some_and(|(x, cy)| x == f32::from(c.col) && cy == f32::from(c.row))
                });
            let font = look.mono(
                if run.look.bold {
                    FontWeight::BOLD
                } else {
                    FontWeight::NORMAL
                },
                if run.look.italic {
                    FontStyle::Italic
                } else {
                    FontStyle::Normal
                },
            );
            let style = |text: &str, colour: Hsla| TextRun {
                len: text.len(),
                font: font.clone(),
                color: colour,
                background_color: None,
                underline: run.look.underline.then_some(UnderlineStyle {
                    thickness: px(1.),
                    color: Some(colour),
                    wavy: false,
                }),
                strikethrough: run.look.strike.then_some(StrikethroughStyle {
                    thickness: px(1.),
                    color: Some(colour),
                }),
            };
            // One piece per cell, at the cell's own column: a run of one-character cells splits by character; a cell
            // holding a cluster (a combining mark, an emoji sequence) is a run of its own and stays whole.
            let pieces: Vec<(u16, String)> = if run.text.chars().count() == usize::from(run.cols) {
                run.text
                    .chars()
                    .enumerate()
                    .filter(|(_, ch)| *ch != ' ' || run.look.underline || run.look.strike)
                    .map(|(i, ch)| (run.col + i as u16, ch.to_string()))
                    .collect()
            } else {
                vec![(run.col, run.text.clone())]
            };
            for (col, text) in pieces {
                let under_cursor =
                    on_cursor.filter(|c| c.col >= col && c.col < col + text.chars().count() as u16);
                let colour = if under_cursor.is_some() && text.chars().count() == 1 {
                    hsla(look.roles.on_accent)
                } else {
                    fg
                };
                let mut chars = text.chars();
                if let (Some(ch), None) = (chars.next(), chars.next())
                    && sprite(ch, at(col, y), size(cell_w, line), colour, window)
                {
                    continue;
                }
                let shaped = window.text_system().shape_line(
                    text.clone().into(),
                    font_size,
                    &[style(&text, colour)],
                    None,
                );
                if let Err(e) = shaped.paint(at(col, y), line, TextAlign::Left, None, window, cx) {
                    log::warn!("paint: {e:?}");
                }
            }
        }
    }
}
