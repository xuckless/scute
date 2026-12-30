//! The platform's input method, typing into the terminal.

use super::*;

/// The input method's view of the pane: no text of its own, only what it is composing, at the cursor.
impl EntityInputHandler for TermPane {
    fn text_for_range(
        &mut self,
        range: std::ops::Range<usize>,
        actual: &mut Option<std::ops::Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let units: Vec<u16> = self
            .preedit
            .as_deref()
            .unwrap_or("")
            .encode_utf16()
            .collect();
        let end = range.end.min(units.len());
        let r = range.start.min(end)..end;
        actual.replace(r.clone());
        Some(String::from_utf16_lossy(units.get(r)?))
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let end = self.preedit.as_deref().unwrap_or("").encode_utf16().count();
        Some(UTF16Selection {
            range: end..end,
            reversed: false,
        })
    }

    fn set_selected_text_range(
        &mut self,
        _: std::ops::Range<usize>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) {
    }

    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.preedit.as_deref().unwrap_or("").encode_utf16().count())
    }

    fn marked_text_range(
        &self,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<std::ops::Range<usize>> {
        self.preedit.as_ref().map(|t| 0..t.encode_utf16().count())
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.preedit = None;
        cx.notify()
    }

    /// Only while the terminal has the keys: the panel beside it lends it its text input, and an input method that is
    /// asked first there would take the panel's own keys.
    fn accepts_text_input(&self, window: &mut Window, _: &mut Context<Self>) -> bool {
        self.focus.is_focused(window)
    }

    /// Text the input method committed: typed, as the program hears typing.
    fn replace_text_in_range(
        &mut self,
        _: Option<std::ops::Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.preedit = None;
        if !text.is_empty() {
            self.typed_in_panel(window, cx);
            let _ = self.term.scroll_to_bottom();
            let _ = self.term.clear_selection();
            self.send(cx, Input::Bytes(text.as_bytes().to_vec()));
        }
        cx.notify()
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<std::ops::Range<usize>>,
        text: &str,
        _: Option<std::ops::Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.preedit = (!text.is_empty()).then(|| text.to_owned());
        cx.notify()
    }

    /// Where the composing text sits: the cursor's cell, so the input method's window opens beside it.
    fn bounds_for_range(
        &mut self,
        _: std::ops::Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let c = self.frame.as_ref()?.cursor?;
        let (w, h) = self.cell_size;
        Some(Bounds::new(
            bounds.origin + parallax::gpui::point(w * f32::from(c.col), h * f32::from(c.row)),
            parallax::gpui::size(w, h),
        ))
    }

    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}
