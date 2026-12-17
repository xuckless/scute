//! One terminal pane: a session's bytes in, the grid out. libghostty parses; we draw each row's runs at their
//! columns with GPUI's text system, and put shown things (pictures) over the rows `see` reserved for them.

use crate::look::{Look, hsla, to_vt, vt};
use base64::Engine as _;
use parallax::gpui::{
    App, Bounds, Context, EventEmitter, FocusHandle, FontStyle, FontWeight, Hsla, IntoElement,
    KeyDownEvent, MouseButton, ObjectFit, ParentElement, Pixels, Render, ScrollEvent, SharedString,
    StrikethroughStyle, Styled, StyledImage, Task, TextAlign, TextRun, UnderlineStyle, Window,
    canvas, div, fill, img, point, px, size,
};
use parallax::prelude::*;
use parallax_system::{NativeContextMenuExt, NativeMenuItem};
use seesaw_config::Chord;
use seesaw_config::see::{Kind as ShowKind, Show};
use seesaw_session::{Answers, Input, Output, Pane};
use seesaw_vt::scan::{Kind, fields};
use seesaw_vt::{CursorShape, Frame, Replies, Term};
use std::path::PathBuf;
use std::rc::Rc;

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
    grid: (u16, u16),
    scroll_rows: f32,
    pub status: Status,
    pub life: Life,
    pub place: String,
    shown: Vec<Shown>,
    _pump: Task<()>,
}

impl EventEmitter<PaneEvent> for TermPane {}

/// The pane's right-click menu: (id, label, action). Add a row to add an item.
const MENU: &[(&str, &str, &str)] = &[
    ("copy", "Copy", "copy"),
    ("paste", "Paste", "paste"),
    ("-", "", ""),
    ("new", "New tab", "newTab"),
    ("close", "Close tab", "closeTab"),
    ("-", "", ""),
    ("theme", "Next theme", "theme"),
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
        Self {
            term,
            place: pane.place.clone(),
            pane,
            frame: None,
            focus: cx.focus_handle(),
            look,
            chords,
            zoom: 1.0,
            grid: (0, 0),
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

    pub fn title(&self) -> String {
        let t = self.term.title();
        if t.is_empty() { self.place.clone() } else { t }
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

    fn send(&self, input: Input) {
        if self.pane.input.try_send(input).is_err() {
            log::warn!("the session is gone; input dropped");
        }
    }

    pub fn paste(&mut self, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) else {
            return;
        };
        match self.term.paste(&text) {
            Ok(bytes) => self.send(Input::Bytes(bytes)),
            Err(e) => log::warn!("paste: {e:?}"),
        }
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
        let mods = seesaw_vt::keys::Mods {
            shift: m.shift,
            ctrl: m.control,
            alt: m.alt,
            super_: m.platform,
        };
        match self.term.encode_key(&k.key, mods, k.key_char.as_deref()) {
            Ok(bytes) if !bytes.is_empty() => {
                let _ = self.term.scroll_to_bottom();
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
        if self.term.alternate_screen() {
            // A full-screen program scrolls itself: give it arrow keys (mouse reporting comes with the mouse encoder).
            let key = if rows > 0.0 { "up" } else { "down" };
            for _ in 0..rows.abs() as usize {
                if let Ok(b) = self.term.encode_key(key, Default::default(), None) {
                    self.send(Input::Bytes(b));
                }
            }
        } else if let Err(e) = self.term.scroll(-(rows as isize)) {
            log::warn!("scroll: {e:?}");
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
        (font_size, width, line)
    }

    /// The pane was laid out at `bounds`: fit the grid to it and tell the session.
    fn fit(&mut self, bounds: Bounds<Pixels>, cell_w: Pixels, line: Pixels) {
        let cols = (f32::from(bounds.size.width) / f32::from(cell_w))
            .floor()
            .max(2.0) as u16;
        let rows = (f32::from(bounds.size.height) / f32::from(line))
            .floor()
            .max(1.0) as u16;
        if (cols, rows) == self.grid {
            return;
        }
        self.grid = (cols, rows);
        let (w, h) = (
            f32::from(cell_w).round() as u16,
            f32::from(line).round() as u16,
        );
        if let Err(e) = self.term.resize(cols, rows, u32::from(w), u32::from(h)) {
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
        let top = self.term.viewport_top();
        let rows_on_screen = u32::from(self.grid.1);
        let pad = px(look.ui.pane.pad * f32::from(cell_w));

        // Pictures `see` asked for, wherever their rows are on screen now.
        let shown = self
            .shown
            .iter()
            .filter(|s| s.row + u32::from(s.show.rows) > top && s.row < top + rows_on_screen);
        let pictures = shown
            .map(|s| {
                let y = (s.row as f32 - top as f32) * f32::from(line);
                let x = f32::from(s.col) * f32::from(cell_w);
                let (w, h) = (
                    f32::from(s.show.cols) * f32::from(cell_w),
                    f32::from(s.show.rows) * f32::from(line),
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

        let menu_this = cx.entity().downgrade();
        div()
            .id("pane")
            .track_focus(&self.focus)
            .key_context("Terminal")
            .size_full()
            .p(pad)
            .on_key_down(cx.listener(|p, ev: &KeyDownEvent, _, cx| p.key(ev, cx)))
            .on_scroll(cx.listener(move |p, ev: &ScrollEvent, _, cx| p.wheel(ev, line, cx)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|p, _, window, cx| window.focus(&p.focus, cx)),
            )
            .child(
                div()
                    .relative()
                    .size_full()
                    .overflow_hidden()
                    .child(
                        canvas(
                            move |bounds, _, cx| {
                                let _ = this.update(cx, |p, _| p.fit(bounds, cell_w, line));
                            },
                            move |bounds, _, window, cx| {
                                if let Some(frame) = frame {
                                    paint(
                                        &frame, &look, bounds, font_size, cell_w, line, focused,
                                        window, cx,
                                    );
                                }
                            },
                        )
                        .size_full(),
                    )
                    .children(pictures),
            )
            .native_context_menu(
                "pane-menu",
                |_, _| {
                    MENU.iter()
                        .map(|(id, label, _)| {
                            if *id == "-" {
                                NativeMenuItem::separator()
                            } else {
                                NativeMenuItem::new(*id, *label)
                            }
                        })
                        .collect()
                },
                move |item, _, cx| {
                    let Some((_, _, action)) = MENU.iter().find(|(id, _, _)| *id == item.as_str())
                    else {
                        return;
                    };
                    let _ = menu_this.update(cx, |_, cx| cx.emit(PaneEvent::Action(action)));
                },
            )
    }
}

/// Draw one frame: backgrounds, the cursor, then text. Runs are placed at their own columns, so a glyph from a
/// fallback font of another width can't push the rest of the row out of the grid.
#[allow(clippy::too_many_arguments)]
fn paint(
    frame: &Frame,
    look: &Look,
    bounds: Bounds<Pixels>,
    font_size: Pixels,
    cell_w: Pixels,
    line: Pixels,
    focused: bool,
    window: &mut Window,
    cx: &mut App,
) {
    let default_fg = vt(frame.fg);
    let origin = bounds.origin;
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
                window.paint_quad(fill(
                    Bounds::new(at(run.col, y), size(cell_w * f32::from(run.cols), line)),
                    bg,
                ));
            }
        }
    }
    if let Some(c) = frame.cursor {
        let colour: Hsla = frame
            .cursor_color
            .map(vt)
            .unwrap_or(hsla(look.roles.accent));
        let o = at(c.col, usize::from(c.row));
        let thin = px(2.);
        let shape = if focused {
            c.shape
        } else {
            CursorShape::Hollow
        };
        let quads = match shape {
            CursorShape::Block => vec![Bounds::new(o, size(cell_w, line))],
            CursorShape::Bar => vec![Bounds::new(o, size(thin, line))],
            CursorShape::Underline => vec![Bounds::new(
                point(o.x, o.y + line - thin),
                size(cell_w, thin),
            )],
            CursorShape::Hollow => vec![
                Bounds::new(o, size(cell_w, px(1.))),
                Bounds::new(point(o.x, o.y + line - px(1.)), size(cell_w, px(1.))),
                Bounds::new(o, size(px(1.), line)),
                Bounds::new(point(o.x + cell_w - px(1.), o.y), size(px(1.), line)),
            ],
        };
        for q in quads {
            window.paint_quad(fill(q, colour));
        }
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
                .filter(|c| focused && c.shape == CursorShape::Block && usize::from(c.row) == y);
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
            // ASCII is one cell per byte in a mono font: shape it whole. Anything else goes glyph by glyph.
            let pieces: Vec<(u16, String)> = if run.text.is_ascii() {
                vec![(run.col, run.text.clone())]
            } else {
                run.text
                    .chars()
                    .enumerate()
                    .map(|(i, ch)| (run.col + i as u16, ch.to_string()))
                    .collect()
            };
            for (col, text) in pieces {
                let under_cursor =
                    on_cursor.filter(|c| c.col >= col && c.col < col + text.chars().count() as u16);
                let colour = if under_cursor.is_some() && text.chars().count() == 1 {
                    hsla(look.roles.on_accent)
                } else {
                    fg
                };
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
