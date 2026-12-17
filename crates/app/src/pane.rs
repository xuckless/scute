//! One terminal pane: a session's bytes in, the grid out. libghostty parses; we draw each row's runs at their
//! columns with GPUI's text system, and put shown things (pictures) over the rows `see` reserved for them.

use crate::grid::paint;
use crate::inlay::{Effect, Shown};
use crate::look::{Look, caps, to_vt, vt};
use crate::menu::{Place, Row};
use base64::Engine as _;
use parallax::gpui::{
    Bounds, ClipboardItem, Context, CursorStyle, EventEmitter, ExternalPaths, FocusHandle,
    FontStyle, FontWeight, HitboxBehavior, Hsla, IntoElement, KeyDownEvent, Modifiers, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement, Pixels, Point, Render,
    ScrollEvent, Size, Styled, Task, Window, canvas, div, px,
};
use parallax::motion::{Curves, Timing};
use parallax::prelude::*;
use seesaw_config::Chord;
use seesaw_config::see::Show;
use seesaw_session::{Answers, Input, Output, Pane};
use seesaw_vt::scan::{Kind, fields};
use seesaw_vt::{Frame, Pointer, Press, Replies, Surface, Term};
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
    /// The last shown thing's id; each new one takes the next.
    shown_ids: u64,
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
            shown_ids: 0,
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

    pub fn set_look(
        &mut self,
        look: Look,
        chords: Rc<Vec<(String, Chord)>>,
        cx: &mut Context<Self>,
    ) {
        Self::colour(&mut self.term, &look);
        self.chords = chords;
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
                            if let Some(mut show) = Show::decode(&fields(&s.body)) {
                                // A command that leaves its width out gets ours (`ui.json` `inlay.cols`).
                                if show.flag("cols").is_none() {
                                    show.cols = self.look.ui.inlay.cols;
                                }
                                self.shown_ids += 1;
                                let host = self.whereabouts().0;
                                let anchor = self.term.anchor(s.row, s.col);
                                self.shown.push(Shown::new(
                                    self.shown_ids,
                                    (s.row, s.col),
                                    anchor,
                                    show,
                                    host,
                                ));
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

    /// Types `line` at the prompt (and Enter after it when `enter`), unless a full-screen program has the screen.
    fn type_line(&mut self, line: String, enter: bool) {
        if !self.term.alternate_screen() {
            self.paste_text(Some(line));
            if enter {
                self.send(Input::Bytes(b"\r".to_vec()));
            }
        }
    }

    /// Something the person did to a shown thing (or a film's news): it changes, and may type at the prompt.
    pub fn inlay(&mut self, id: u64, what: crate::inlay::Do, cx: &mut Context<Self>) {
        let look = self.look.clone();
        let Some(s) = self.shown.iter_mut().find(|s| s.id == id) else {
            return;
        };
        match s.act(what, &look, self.cell_size, cx) {
            Effect::Type(line) => self.type_line(line, false),
            Effect::Run(line) => self.type_line(line, true),
            Effect::Reveal(row) => {
                let by = i64::from(row) - i64::from(self.term.viewport_top());
                if let Err(e) = self.term.scroll(by as isize) {
                    log::warn!("inlay: {e:?}");
                }
            }
            Effect::None => {}
        }
        cx.notify();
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

        // What `see` showed, wherever its rows are on screen now; none over a full-screen program. A playing film
        // scrolled off follows in the corner (the latest one); the rest off screen stop.
        let me = cx.entity().downgrade();
        let alt = self.term.alternate_screen();
        let follow = (look.ui.inlay.follow_film && !alt)
            .then(|| {
                self.shown
                    .iter()
                    .rposition(|s| s.playing() && !s.visible(top, rows_on_screen))
            })
            .flatten();
        // Each follows its anchor; one whose rows are gone (trimmed, cleared) goes too.
        let term = &self.term;
        self.shown
            .retain_mut(|s| match s.anchor.as_ref().map(|a| term.row_of(a)) {
                Some(Some((row, _))) => {
                    s.row = u32::try_from(row).unwrap_or(0);
                    true
                }
                Some(None) => false,
                None => true,
            });
        let mut pictures = Vec::new();
        let ground = frame.as_ref().map(|f| vt(f.bg));
        for (i, s) in self.shown.iter_mut().enumerate() {
            let runs = s
                .row
                .checked_sub(top + 1)
                .and_then(|r| frame.as_ref()?.rows.get(r as usize));
            if let (Some(runs), Some(ground), false) = (runs, ground, alt) {
                pictures.extend(crate::inlay::retold(
                    s,
                    runs,
                    top,
                    self.cell_size,
                    font_size,
                    ground,
                    &look,
                ));
            }
            let corner = (Some(i) == follow).then_some((self.area.width, self.area.height));
            match (s.visible(top, rows_on_screen) && !alt) || corner.is_some() {
                true => pictures.push(crate::inlay::draw(
                    s,
                    top,
                    self.cell_size,
                    corner,
                    &look,
                    &me,
                    window,
                    cx,
                )),
                false => s.rest(cx),
            }
        }

        let menu = self.menu_at.map(|at| {
            let rows = MENU
                .iter()
                .map(|(label, action, glyph)| match *label {
                    "" => Row::Line,
                    _ => Row::Item {
                        icon: (*glyph).into(),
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
            // A web page in the grid keeps the keys until Ctrl+Shift+Esc gives them back.
            .capture_key_down(cx.listener(|p, ev: &KeyDownEvent, window, cx| {
                let m = &ev.keystroke.modifiers;
                if ev.keystroke.key == "escape" && m.control && m.shift {
                    window.focus(&p.focus, cx);
                    cx.stop_propagation();
                }
            }))
            // Files dropped on the grid: their paths, quoted, at the prompt; with Alt, shown with `see`.
            .on_drop(cx.listener(|p, paths: &ExternalPaths, window, _| {
                let words: Vec<String> = paths
                    .paths()
                    .iter()
                    .map(|p| p.display().to_string())
                    .collect();
                let line = seesaw_config::see::quote(&words);
                match window.modifiers().alt {
                    true => p.type_line(format!("see {line}"), true),
                    false => p.type_line(format!("{line} "), false),
                }
            }))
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
