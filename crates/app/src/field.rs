//! Our one-line text field, drawn from primitives on the `well` ground: caret, selection by mouse and by shift with
//! the arrows, word jumps, home and end, copy, cut, paste, undo, and the platform's input method (IME) through GPUI's
//! input handler. The editing follows GPUI's own input example; the drawing is ours.

use crate::look::{Look, hsla};
use parallax::gpui::prelude::FluentBuilder as _;
use parallax::gpui::{
    App, Bounds, ClipboardItem, ClipboardKind, Context, CornerShape, CursorStyle, Element,
    ElementId, ElementInputHandler, Entity, EntityInputHandler, EventEmitter, FocusHandle,
    Focusable, GlobalElementId, InspectorElementId, InteractiveElement, IntoElement, KeyDownEvent,
    LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent, ParentElement, Pixels, Point, Render,
    ShapedLine, SharedString, Style, Styled, TextAlign, TextRun, UTF16Selection, UnderlineStyle,
    Window, div, fill, point, px, relative, size,
};
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation as _;

/// What a field tells whoever holds it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldEvent {
    /// The words changed by the person's hand (not by `set_text`).
    Change,
    /// Enter.
    Submit,
    /// Escape.
    Cancel,
}

/// How far a caret move goes.
#[derive(Clone, Copy)]
enum Step {
    Char,
    Word,
    Line,
}

/// What a key does. Moves and deletes go by the `Step` the held modifiers give.
#[derive(Clone, Copy)]
enum Do {
    Back,
    On,
    Home,
    End,
    DelBack,
    DelOn,
    All,
    Copy,
    Cut,
    Paste,
    Undo,
    Redo,
    Submit,
    Cancel,
}

/// The keys a field takes: (key, the platform's command modifier held, shift held or `None` for either, what it does).
/// Every other key goes on to the input method and then to the window.
const KEYS: &[(&str, bool, Option<bool>, Do)] = &[
    ("left", false, None, Do::Back),
    ("right", false, None, Do::On),
    ("left", true, None, Do::Back),
    ("right", true, None, Do::On),
    ("home", false, None, Do::Home),
    ("end", false, None, Do::End),
    ("up", false, None, Do::Home),
    ("down", false, None, Do::End),
    ("backspace", false, None, Do::DelBack),
    ("backspace", true, None, Do::DelBack),
    ("delete", false, None, Do::DelOn),
    ("delete", true, None, Do::DelOn),
    ("a", true, Some(false), Do::All),
    ("c", true, Some(false), Do::Copy),
    ("x", true, Some(false), Do::Cut),
    ("v", true, Some(false), Do::Paste),
    ("z", true, Some(false), Do::Undo),
    ("z", true, Some(true), Do::Redo),
    ("y", true, Some(false), Do::Redo),
    ("enter", false, Some(false), Do::Submit),
    ("escape", false, Some(false), Do::Cancel),
];

/// What a field is drawn on.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Ground {
    /// A well of its own.
    Well,
    /// Whatever holds it, which is a well already.
    Bare,
    /// The same, with its words in the middle, as a number sits in its well.
    Middle,
}

/// A one-line text field.
pub struct Field {
    pub focus: FocusHandle,
    text: String,
    placeholder: SharedString,
    look: Look,
    pub ground: Ground,
    /// The selection, in bytes: from where it was begun to where the caret is (the same place when nothing is).
    anchor: usize,
    caret: usize,
    /// Text the input method is still composing.
    marked: Option<Range<usize>>,
    /// Earlier and undone states, (words, selection).
    undo: Vec<(String, Range<usize>)>,
    redo: Vec<(String, Range<usize>)>,
    /// The last change was typing: more typing joins the same undo step.
    typing: bool,
    selecting: bool,
    /// How far the words are slid left so the caret stays in view.
    scroll: Pixels,
    /// The words as last drawn, and where.
    line: Option<ShapedLine>,
    bounds: Option<Bounds<Pixels>>,
}

impl EventEmitter<FieldEvent> for Field {}

impl Focusable for Field {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Field {
    pub fn new(text: &str, placeholder: &str, look: Look, cx: &mut Context<Self>) -> Self {
        Field {
            focus: cx.focus_handle(),
            text: text.to_owned(),
            placeholder: placeholder.to_owned().into(),
            look,
            ground: Ground::Well,
            anchor: text.len(),
            caret: text.len(),
            marked: None,
            undo: Vec::new(),
            redo: Vec::new(),
            typing: false,
            selecting: false,
            scroll: px(0.),
            line: None,
            bounds: None,
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// New words from the program: no `Change`, the caret at the end, and no undo back into what they replaced.
    pub fn set_text(&mut self, text: &str, cx: &mut Context<Self>) {
        if self.text == text {
            return;
        }
        self.text = text.to_owned();
        self.pick(text.len()..text.len());
        self.marked = None;
        self.undo.clear();
        self.redo.clear();
        self.typing = false;
        cx.notify()
    }

    /// Every word picked, so the first letter typed takes their place.
    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        self.pick(0..self.text.len());
        cx.notify()
    }

    pub fn set_look(&mut self, look: Look, cx: &mut Context<Self>) {
        self.look = look;
        cx.notify()
    }

    /// The selection, start first.
    fn sel(&self) -> Range<usize> {
        self.anchor.min(self.caret)..self.anchor.max(self.caret)
    }

    /// Selects `range`, the caret at its end.
    fn pick(&mut self, range: Range<usize>) {
        (self.anchor, self.caret) = (range.start, range.end);
    }

    fn go(&mut self, to: usize, extend: bool, window: &Window, cx: &mut Context<Self>) {
        self.caret = to;
        if !extend {
            self.anchor = to;
        }
        self.typing = false;
        window.notify_text_selection_changed(&self.focus);
        cx.notify()
    }

    /// Puts `new` in place of `range`, keeping an undo step unless this continues typing.
    fn put(&mut self, range: Range<usize>, new: &str, window: &Window, cx: &mut Context<Self>) {
        let typing = range.is_empty() && !new.is_empty() && !new.contains(' ');
        if !(typing && self.typing) {
            self.undo.push((self.text.clone(), self.sel()));
            self.redo.clear();
        }
        self.typing = typing;
        self.text.replace_range(range.clone(), new);
        let at = range.start + new.len();
        self.pick(at..at);
        self.marked = None;
        window.notify_text_input_changed(&self.focus);
        cx.emit(FieldEvent::Change);
        cx.notify()
    }

    fn swap(&mut self, back: bool, window: &Window, cx: &mut Context<Self>) {
        let (from, to) = if back {
            (&mut self.undo, &mut self.redo)
        } else {
            (&mut self.redo, &mut self.undo)
        };
        let Some((text, sel)) = from.pop() else {
            return;
        };
        let now = self.anchor.min(self.caret)..self.anchor.max(self.caret);
        to.push((std::mem::replace(&mut self.text, text), now));
        self.pick(sel);
        self.typing = false;
        // What was being composed was over the old text.
        self.marked = None;
        window.notify_text_input_changed(&self.focus);
        cx.emit(FieldEvent::Change);
        cx.notify()
    }

    fn key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = &ev.keystroke;
        let m = &k.modifiers;
        let mac = cx.platform_info().is_mac();
        let cmd = m.secondary(cx);
        let word = if mac { m.alt } else { m.control };
        let Some(&(.., act)) = KEYS.iter().find(|(key, c, shift, _)| {
            *key == k.key && *c == cmd && shift.is_none_or(|s| s == m.shift)
        }) else {
            return;
        };
        let step = match (word, cmd && mac) {
            (true, _) => Step::Word,
            (_, true) => Step::Line,
            _ => Step::Char,
        };
        let (caret, sel) = (self.caret, self.sel());
        let picked = self.text[sel.clone()].to_owned();
        let reach = |step, back| reach(&self.text, caret, step, back);
        match act {
            Do::Back | Do::On if !m.shift && !sel.is_empty() => {
                let to = if matches!(act, Do::Back) {
                    sel.start
                } else {
                    sel.end
                };
                self.go(to, false, window, cx)
            }
            Do::Back => self.go(reach(step, true), m.shift, window, cx),
            Do::On => self.go(reach(step, false), m.shift, window, cx),
            Do::Home => self.go(0, m.shift, window, cx),
            Do::End => self.go(self.text.len(), m.shift, window, cx),
            Do::DelBack | Do::DelOn if !sel.is_empty() => self.put(sel, "", window, cx),
            Do::DelBack => self.put(reach(step, true)..caret, "", window, cx),
            Do::DelOn => self.put(caret..reach(step, false), "", window, cx),
            Do::All => {
                self.go(0, false, window, cx);
                self.go(self.text.len(), true, window, cx)
            }
            Do::Copy | Do::Cut if picked.is_empty() => {}
            Do::Copy => crate::toast::copy(cx, ClipboardItem::new_string(picked)),
            Do::Cut => {
                crate::toast::copy(cx, ClipboardItem::new_string(picked));
                self.put(sel, "", window, cx)
            }
            Do::Paste => {
                if let Some(t) = cx
                    .read_clipboard(ClipboardKind::Standard)
                    .and_then(|c| c.text())
                {
                    self.typing = false;
                    self.put(sel, &t.replace(['\n', '\r'], " "), window, cx);
                    // `put` takes a pasted word for typing, which the next letter would join.
                    self.typing = false;
                }
            }
            Do::Undo => self.swap(true, window, cx),
            Do::Redo => self.swap(false, window, cx),
            Do::Submit => cx.emit(FieldEvent::Submit),
            Do::Cancel => cx.emit(FieldEvent::Cancel),
        }
        cx.stop_propagation()
    }

    fn index_at(&self, at: Point<Pixels>) -> usize {
        match (&self.bounds, &self.line) {
            (Some(b), Some(line)) if !self.text.is_empty() => {
                // The line is as last painted: of other text, its index may be past this one's end or inside a
                // letter.
                let i = line.closest_index_for_x(at.x - b.left() + self.scroll);
                (self.text.grapheme_indices(true).map(|(at, _)| at))
                    .chain([self.text.len()])
                    .take_while(|at| *at <= i)
                    .last()
                    .unwrap_or(0)
            }
            _ => 0,
        }
    }

    fn press(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        let at = self.index_at(ev.position);
        match ev.click_count {
            1 => {
                self.selecting = true;
                self.go(at, ev.modifiers.shift, window, cx)
            }
            2 => {
                let end = reach(&self.text, at, Step::Word, false);
                let from = reach(&self.text, end, Step::Word, true);
                self.go(from, false, window, cx);
                let to = reach(&self.text, from, Step::Word, false);
                self.go(to, true, window, cx)
            }
            _ => {
                self.go(0, false, window, cx);
                self.go(self.text.len(), true, window, cx)
            }
        }
    }

    fn utf16_to(&self, u: usize) -> usize {
        let mut n = 0;
        for (i, c) in self.text.char_indices() {
            if n >= u {
                return i;
            }
            n += c.len_utf16();
        }
        self.text.len()
    }

    fn to_utf16(&self, b: usize) -> usize {
        self.text[..b.min(self.text.len())].encode_utf16().count()
    }

    fn range_from(&self, r: &Range<usize>) -> Range<usize> {
        // A range handed over backwards is the same range.
        let (a, b) = (self.utf16_to(r.start), self.utf16_to(r.end));
        a.min(b)..a.max(b)
    }

    fn range_to(&self, r: &Range<usize>) -> Range<usize> {
        self.to_utf16(r.start)..self.to_utf16(r.end)
    }
}

/// A letter or digit, or a mark inside a word (`_`), with whatever is joined to it.
fn word_char(s: &str) -> bool {
    s.starts_with(|c: char| c.is_alphanumeric() || c == '_')
}

/// Where a move of `step` from `at` in `t` lands, backwards or on: a `Char` is what reads as one (an accented letter,
/// a joined emoji).
fn reach(t: &str, at: usize, step: Step, back: bool) -> usize {
    let char_back = |i: usize| i - t[..i].graphemes(true).next_back().map_or(0, str::len);
    let char_on = |i: usize| i + t[i..].graphemes(true).next().map_or(0, str::len);
    match (step, back) {
        (Step::Char, true) => char_back(at),
        (Step::Char, false) => char_on(at),
        (Step::Line, true) => 0,
        (Step::Line, false) => t.len(),
        // A word: skip the spaces and marks, then the letters.
        (Step::Word, true) => {
            let mut i = at;
            while i > 0 && !word_char(&t[char_back(i)..i]) {
                i = char_back(i);
            }
            while i > 0 && word_char(&t[char_back(i)..i]) {
                i = char_back(i);
            }
            i
        }
        (Step::Word, false) => {
            let mut i = at;
            while i < t.len() && !word_char(&t[i..char_on(i)]) {
                i = char_on(i);
            }
            while i < t.len() && word_char(&t[i..char_on(i)]) {
                i = char_on(i);
            }
            i
        }
    }
}

impl EntityInputHandler for Field {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let r = self.range_from(&range);
        actual.replace(self.range_to(&r));
        Some(self.text[r].to_owned())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.range_to(&self.sel()),
            reversed: self.caret < self.anchor,
        })
    }

    fn set_selected_text_range(
        &mut self,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pick(self.range_from(&range));
        window.notify_text_selection_changed(&self.focus);
        cx.notify()
    }

    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.to_utf16(self.text.len()))
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.as_ref().map(|r| self.range_to(r))
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        window.notify_text_input_changed(&self.focus);
        cx.notify()
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        new: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let r = range
            .map(|r| self.range_from(&r))
            .or(self.marked.clone())
            .unwrap_or_else(|| self.sel());
        self.put(r, new, window, cx)
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        new: &str,
        new_sel: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let r = range
            .map(|r| self.range_from(&r))
            .or(self.marked.clone())
            .unwrap_or_else(|| self.sel());
        self.text.replace_range(r.clone(), new);
        self.marked = (!new.is_empty()).then(|| r.start..r.start + new.len());
        let start = self.to_utf16(r.start);
        let len = new.encode_utf16().count();
        let picked = new_sel
            .map(|s| self.range_from(&(start + s.start.min(len)..start + s.end.min(len))))
            .unwrap_or(r.start + new.len()..r.start + new.len());
        self.pick(picked);
        window.notify_text_input_changed(&self.focus);
        cx.notify()
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let line = self.line.as_ref()?;
        let r = self.range_from(&range);
        let x = |i| bounds.left() + line.x_for_index(i) - self.scroll;
        Some(Bounds::from_corners(
            point(x(r.start), bounds.top()),
            point(x(r.end), bounds.bottom()),
        ))
    }

    fn character_index_for_point(
        &mut self,
        at: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        self.bounds?.localize(&at)?;
        Some(self.to_utf16(self.index_at(at)))
    }
}

/// The words, the selection and the caret, painted; also where the input method's handler is set.
struct Words(Entity<Field>);

impl Element for Words {
    /// The line's height as laid out: what a menu hangs from may give another at the painting.
    type RequestLayoutState = Pixels;
    type PrepaintState = Option<ShapedLine>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Pixels) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        let line_height = window.line_height();
        style.size.height = line_height.into();
        (window.request_layout(style, [], cx), line_height)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Pixels,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<ShapedLine> {
        let f = self.0.read(cx);
        let style = window.text_style();
        let r = &f.look.roles;
        let (shown, color) = if f.text.is_empty() {
            (f.placeholder.clone(), hsla(r.ink3))
        } else {
            (SharedString::from(f.text.clone()), style.color)
        };
        let run = TextRun {
            len: shown.len(),
            font: style.font(),
            color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let runs = match &f.marked {
            Some(m) => vec![
                TextRun {
                    len: m.start,
                    ..run.clone()
                },
                TextRun {
                    len: m.end - m.start,
                    underline: Some(UnderlineStyle {
                        color: Some(color),
                        thickness: f.look.px(1.),
                        wavy: false,
                    }),
                    ..run.clone()
                },
                TextRun {
                    len: shown.len() - m.end,
                    ..run
                },
            ]
            .into_iter()
            .filter(|r| r.len > 0)
            .collect(),
            None => vec![run],
        };
        let font_size = style.font_size.to_pixels(window.rem_size());
        let line = window
            .text_system()
            .shape_line(shown, font_size, &runs, None);
        // Slide the words so the caret stays inside, and no further than their end allows.
        let caret = if f.text.is_empty() {
            px(0.)
        } else {
            line.x_for_index(f.caret)
        };
        let room = bounds.size.width;
        let scroll = f
            .scroll
            .max(caret - room + f.look.px(2.))
            .min(caret)
            .min((line.width() - room + f.look.px(2.)).max(px(0.)))
            .max(px(0.));
        let scroll = match f.ground {
            Ground::Middle if line.width() < room => (line.width() - room) / 2.,
            Ground::Well | Ground::Bare | Ground::Middle => scroll,
        };
        self.0.update(cx, |f, _| f.scroll = scroll);
        Some(line)
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        line_height: &mut Pixels,
        line: &mut Option<ShapedLine>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(line) = line.take() else {
            return;
        };
        let f = self.0.read(cx);
        let focus = f.focus.clone();
        let (sel, caret, scroll, empty) = (f.sel(), f.caret, f.scroll, f.text.is_empty());
        let r = f.look.roles.clone();
        // One icon unit wide: a whole number of device pixels.
        let unit = f.look.unit();
        window.handle_input(&focus, ElementInputHandler::new(bounds, self.0.clone()), cx);
        let x = |i: usize| bounds.left() + line.x_for_index(i) - scroll;
        let focused = focus.is_focused(window);
        if !sel.is_empty() && !empty {
            window.paint_quad(fill(
                Bounds::from_corners(
                    point(x(sel.start), bounds.top()),
                    point(x(sel.end), bounds.bottom()),
                ),
                hsla(r.select),
            ));
        }
        let origin = point(bounds.left() - scroll, bounds.top());
        if let Err(e) = line.paint(origin, *line_height, TextAlign::Left, None, window, cx) {
            log::warn!("field: {e:?}");
        }
        if focused && sel.is_empty() {
            let at = if empty { origin.x } else { x(caret) };
            window.paint_quad(fill(
                Bounds::new(point(at, bounds.top()), size(unit, bounds.size.height)),
                hsla(r.accent),
            ));
        }
        self.0.update(cx, |f, _| {
            f.line = Some(line);
            f.bounds = Some(bounds);
        });
    }
}

impl Render for Field {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = &self.look;
        let r = &look.roles;
        let g = |n: f32| look.g(n);
        div()
            .id("field")
            .key_context("Field")
            .track_focus(&self.focus)
            .h(g(7.))
            .flex()
            .items_center()
            .overflow_hidden()
            .map(|d| match self.ground {
                Ground::Well => d
                    .px(g(2.))
                    .rounded(g(2.))
                    .corner_shape(CornerShape::Continuous)
                    .bg(hsla(r.well))
                    .font_family(SharedString::from(look.ui.kind.text.clone()))
                    .text_size(look.text()),
                Ground::Middle => d.text_size(look.text()),
                // In the type and size of what holds it.
                Ground::Bare => d,
            })
            .text_color(hsla(r.ink))
            .cursor(CursorStyle::IBeam)
            .on_key_down(cx.listener(Self::key))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::press))
            .on_mouse_move(cx.listener(|f, ev: &MouseMoveEvent, window, cx| {
                // A release outside the window never arrives: a move with no button down ends the drag.
                f.selecting &= ev.pressed_button == Some(MouseButton::Left);
                if f.selecting {
                    f.go(f.index_at(ev.position), true, window, cx)
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|f, _, _, _| f.selecting = false),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|f, _, _, _| f.selecting = false),
            )
            .child(Words(cx.entity()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_move_takes_what_reads_as_one() {
        // e + acute, a family of three joined, two flags.
        let t = "ae\u{301} \u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}\u{1F1E8}\u{1F1E6}\u{1F1EB}\u{1F1F7}";
        let (family, flag) = (5, 23);
        let rows = [
            ("on over an accent", 1, Step::Char, false, 4),
            ("back over an accent", 4, Step::Char, true, 1),
            ("on over a family", family, Step::Char, false, flag),
            ("back over a flag", t.len(), Step::Char, true, t.len() - 8),
            ("a word keeps its accent", t.len(), Step::Word, true, 0),
            ("on at the end", t.len(), Step::Char, false, t.len()),
            ("back at the start", 0, Step::Char, true, 0),
        ];
        for (row, at, step, back, to) in rows {
            assert_eq!(reach(t, at, step, back), to, "{row}");
        }
    }
}
