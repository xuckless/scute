//! The mouse and the keys on the grid.

use super::*;

/// What the mouse is doing on this pane: one of these, never two.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Mouse {
    /// No button of ours is down; the link under the pointer, if one underlines.
    Idle(Option<Link>),
    /// Left went down on this web address, in this cell, and a release there opens it: the pointer has not left the
    /// cell by more than one, which would make it a selection.
    OnLink { to: String, cell: (u16, u16) },
    /// This button went down over the grid and isn't up yet: its moves and its release are ours, wherever they
    /// land. Another button meanwhile is not heard.
    Pressed(Press),
    /// The scrollbar is held: moves scroll the view.
    Bar,
}

impl Mouse {
    /// The text moved under the pointer (output, a new size): the link it underlined is found again at its next move.
    pub(super) fn grid_moved(&mut self) {
        match self {
            Mouse::Idle(link) => *link = None,
            Mouse::OnLink { .. } | Mouse::Pressed(_) | Mouse::Bar => {}
        }
    }

    /// What a press, a release or a move makes of the mouse, and whether the terminal hears of it. Every pair is
    /// written out: a new state or event gets its rows here (and in the test's table).
    pub(super) fn after(&self, what: Pointer) -> (Mouse, bool) {
        match (what, self) {
            (Pointer::Down(p), Mouse::Idle(_)) => (Mouse::Pressed(p), true),
            // One button at a time: a second one while the first is held, or while the bar is, is not heard.
            (Pointer::Down(_), Mouse::Pressed(q)) => (Mouse::Pressed(*q), false),
            (Pointer::Down(_), Mouse::Bar) => (Mouse::Bar, false),
            (Pointer::Down(_), Mouse::OnLink { .. }) => (self.clone(), false),
            (Pointer::Up(Press::Left), Mouse::OnLink { .. }) => (Mouse::Idle(None), true),
            (Pointer::Up(Press::Middle | Press::Right), Mouse::OnLink { .. }) => {
                (self.clone(), false)
            }
            // Off its cell (a move inside it never gets here): the press begins a selection after all.
            (Pointer::Move, Mouse::OnLink { .. }) => (Mouse::Pressed(Press::Left), true),
            (Pointer::Up(p), Mouse::Pressed(q)) if p == *q => (Mouse::Idle(None), true),
            // A release of a button that never went down here.
            (Pointer::Up(_), Mouse::Pressed(q)) => (Mouse::Pressed(*q), false),
            (Pointer::Up(_), Mouse::Idle(link)) => (Mouse::Idle(link.clone()), false),
            (Pointer::Up(Press::Left), Mouse::Bar) => (Mouse::Idle(None), false),
            (Pointer::Up(Press::Middle | Press::Right), Mouse::Bar) => (Mouse::Bar, false),
            (Pointer::Move, Mouse::Idle(link)) => (Mouse::Idle(link.clone()), true),
            (Pointer::Move, Mouse::Pressed(q)) => (Mouse::Pressed(*q), true),
            (Pointer::Move, Mouse::Bar) => (Mouse::Bar, false),
        }
    }
}

/// Whether the modifier a setting names (`shift`, `ctrl`, `alt`, `super`, `mod`, joined by `+`) is held.
pub(super) fn held(spec: &str, m: &Modifiers) -> bool {
    scute_config::Chord::parse(&format!("{spec}+x"), Platform::current()).is_some_and(|c| {
        (!c.ctrl || m.control)
            && (!c.shift || m.shift)
            && (!c.alt || m.alt)
            && (!c.super_ || m.platform)
    })
}

/// GPUI's modifiers as the terminal's.
pub(super) fn mods(m: &Modifiers) -> scute_vt::keys::Mods {
    scute_vt::keys::Mods {
        shift: m.shift,
        ctrl: m.control,
        alt: m.alt,
        super_: m.platform,
    }
}

/// GPUI's buttons as the terminal's (the back and forward buttons count as middle).
pub(super) fn press(b: MouseButton) -> Press {
    match b {
        MouseButton::Left => Press::Left,
        MouseButton::Right => Press::Right,
        _ => Press::Middle,
    }
}

impl TermPane {
    /// Something the person did to a shown thing (or a film's news): it changes, and may type at the prompt.
    pub fn inlay(&mut self, id: u64, what: crate::inlay::Do, cx: &mut Context<Self>) {
        let look = self.look.clone();
        let aside = self.aside.iter_mut().map(|a| &mut a.shown);
        let Some(s) = self.shown.iter_mut().chain(aside).find(|s| s.id == id) else {
            return;
        };
        match s.act(what, &look, self.cell_size, cx) {
            Effect::Type(line) => self.type_line(line, false, cx),
            Effect::Run(line) => self.type_line(line, true, cx),
            Effect::Reveal(row) => {
                let by = i64::from(row) - i64::from(self.term.viewport_top());
                if let Err(e) = self.term.scroll(by as isize) {
                    log::warn!("inlay: {e:?}");
                }
            }
            Effect::None => {}
        }
        if self.aside.as_ref().is_some_and(|a| a.shown.removed()) {
            self.shut_aside(cx);
        }
        cx.notify();
    }

    /// Its tab closed but may come back: nothing in it plays on meanwhile.
    pub fn hush(&mut self, cx: &mut Context<Self>) {
        let aside = self.aside.iter_mut().map(|a| &mut a.shown);
        for s in self.shown.iter_mut().chain(aside) {
            s.rest(cx)
        }
    }

    /// Opens the right-click menu at `at`, about `link` when it is on one.
    pub fn open_menu(&mut self, at: Point<Pixels>, link: Option<String>, cx: &mut Context<Self>) {
        self.popup = Popup::Menu { at, link };
        cx.notify()
    }

    /// `keys.releaseKeys` gives the keys a page took back to the grid.
    pub(super) fn release_keys(
        &mut self,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let press = pressed(&ev.keystroke);
        let release = self
            .chords
            .iter()
            .any(|(name, c)| name == "releaseKeys" && *c == press);
        if release {
            window.focus(&self.focus, cx);
            cx.stop_propagation();
        }
    }

    /// Puts the selection on the clipboard.
    pub fn copy(&mut self, cx: &mut Context<Self>) {
        match self.term.selected_text() {
            Ok(Some(text)) => crate::toast::copy(cx, ClipboardItem::new_string(text)),
            Ok(None) => {}
            Err(e) => log::warn!("copy: {e:?}"),
        }
    }

    /// The grid's size, for the pointer.
    pub(super) fn surface(&self) -> Surface {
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
    pub(super) fn pointer(
        &mut self,
        what: Pointer,
        at: Point<Pixels>,
        m: &Modifiers,
        cx: &mut Context<Self>,
    ) {
        let mut mods = mods(m);
        let take_back = held(&self.look.ui.mouse.take_back, m);
        let ours = !self.term.mouse_tracking() || take_back;
        // The terminal's own rule takes Shift back; the setting may name another key, which then counts as Shift.
        mods.shift |= take_back;
        // Every (what happened, what the mouse was doing) pair, written out: a new state or event must be placed here.
        match (what, &self.mouse) {
            (Pointer::Down(Press::Left), Mouse::Idle(_)) if held(&self.look.ui.links.open, m) => {
                if let Some(link) = self.link_under(at) {
                    // Through the table like every press: the button is down whatever it did.
                    self.mouse = self.mouse.after(what).0;
                    return self.go(&link.to_url, cx);
                }
            }
            (Pointer::Move, Mouse::OnLink { cell, .. }) => {
                let (col, row) = self.cell_under(at);
                if row == cell.1 && col.abs_diff(cell.0) <= 1 {
                    return;
                }
            }
            (Pointer::Up(Press::Left), Mouse::OnLink { to, .. }) => {
                let to = to.clone();
                self.go(&to, cx)
            }
            (Pointer::Down(Press::Right), Mouse::Idle(_)) if ours => {
                self.mouse = self.mouse.after(what).0;
                let link = self.link_under(at).map(|l| l.to_url);
                return self.open_menu(at, link, cx);
            }
            (Pointer::Down(Press::Middle), Mouse::Idle(_))
                if ours && self.look.ui.mouse.middle_paste =>
            {
                self.mouse = self.mouse.after(what).0;
                // Only X11 and Wayland have a primary selection; elsewhere a middle press has nothing to paste.
                #[cfg(any(target_os = "linux", target_os = "freebsd"))]
                let text = cx
                    .read_clipboard(ClipboardKind::Primary)
                    .and_then(|c| c.text());
                #[cfg(not(any(target_os = "linux", target_os = "freebsd")))]
                let text = None::<String>;
                return self.paste_text(text, true, false, cx);
            }
            (Pointer::Move, Mouse::Bar) => return self.drag_bar(at, cx),
            (Pointer::Down(_) | Pointer::Up(_) | Pointer::Move, _) => {}
        }
        let pressed = (what == Pointer::Down(Press::Left) && matches!(self.mouse, Mouse::Idle(_)))
            .then(|| self.link_under(at))
            .flatten()
            .filter(|l| self.opens(&l.to_url, m));
        let (next, heard) = self.mouse.after(what);
        self.mouse = match pressed {
            Some(link) => Mouse::OnLink {
                to: link.to_url,
                cell: self.cell_under(at),
            },
            None => next,
        };
        if !heard {
            return;
        }
        let local = at - self.origin;
        match self.term.pointer(
            what,
            (f32::from(local.x), f32::from(local.y)),
            mods,
            self.surface(),
        ) {
            Ok(bytes) if !bytes.is_empty() => self.send(cx, Input::Bytes(bytes)),
            Ok(_) => {}
            Err(e) => log::warn!("pointer: {e:?}"),
        }
        // A drag past the top or bottom edge scrolls on its own, a row every `mouse.autoscroll` ms (libghostty
        // suggests 15), until it comes back or ends.
        let every = Duration::from_millis(self.look.ui.mouse.autoscroll.max(1.) as u64);
        if self.term.wants_autoscroll() && self._autoscroll.is_none() {
            self._autoscroll = Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(every).await;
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
            if self.look.ui.mouse.copy_on_select {
                cx.write_clipboard(
                    ClipboardKind::Standard,
                    ClipboardItem::new_string(text.clone()),
                );
            }
            to_primary(cx, text);
        }
        cx.notify();
    }

    /// Plain typing goes on to the input method, which hands back the text (dead keys, compose, IME).
    pub(super) fn types(&self, k: &Keystroke) -> bool {
        let m = &k.modifiers;
        // A Mac's Option types characters, accents among them, unless it is set to be Alt.
        let alt =
            m.alt && !(cfg!(target_os = "macos") && self.look.ui.keyboard.option_as_alt == "none");
        (k.key_char.as_deref()).is_some_and(|t| !t.chars().any(char::is_control))
            && !(m.control || alt || m.platform)
            && self.term.plain_typing()
    }

    pub(super) fn key_down(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) {
        let stroke = match ev.is_held {
            true => Stroke::Repeat,
            false => Stroke::Press,
        };
        let m = &ev.keystroke.modifiers;
        // AltGr comes as Ctrl+Alt with a character to type; a real chord has none, and stays one.
        let altgr = ev.prefer_character_input && m.control && m.alt;
        self.key(&ev.keystroke, stroke, altgr, cx)
    }

    pub(super) fn key(
        &mut self,
        k: &Keystroke,
        stroke: Stroke,
        altgr: bool,
        cx: &mut Context<Self>,
    ) {
        let m = &k.modifiers;
        let press = pressed(k);
        let app_key = self.chords.iter().any(|(_, c)| *c == press);
        // Unheard, Windows does its own: Alt+F4 closes the window, Alt+Space opens its menu.
        let system = cfg!(target_os = "windows")
            && m.alt
            && !m.control
            && matches!(k.key.as_str(), "f4" | "space");
        if app_key || system {
            return; // bubbles up to the window's shortcuts
        }
        // Escape closes our own popup; the program only sees it when no popup is up.
        if k.key == "escape" && !m.modified() && self.popup != Popup::None {
            self.popup = Popup::None;
            cx.stop_propagation();
            cx.notify();
            return;
        }
        // Typing on is the answer to a drop's menu: the paths stay.
        if matches!(self.popup, Popup::Dropped { .. }) && stroke == Stroke::Press {
            self.popup = Popup::None;
            cx.notify();
        }
        if self.types(k) || self.preedit.is_some() {
            return;
        }
        let mut held_down = mods(m);
        if altgr {
            (held_down.ctrl, held_down.alt) = (false, false);
        }
        match self
            .term
            .encode_stroke(stroke, &k.key, held_down, k.key_char.as_deref())
        {
            Ok(bytes) if !bytes.is_empty() => {
                if stroke != Stroke::Release {
                    let _ = self.term.scroll_to_bottom();
                    let _ = self.term.clear_selection();
                }
                self.send(cx, Input::Bytes(bytes));
                cx.stop_propagation();
            }
            Ok(_) => {}
            Err(e) => log::warn!("key {}: {e:?}", k.key),
        }
    }

    pub(super) fn wheel(
        &mut self,
        ev: &ScrollEvent,
        line: Pixels,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let moved = f32::from(ev.delta.pixel_delta(line, window.viewport_size()).y)
            * self.look.ui.scroll.speed;
        if self.look.ui.scroll.smooth && self.term.wheel_is_ours() {
            self.glide(moved, cx);
            return;
        }
        self.scroll_rows += moved / f32::from(line);
        let rows = self.scroll_rows.trunc();
        if rows == 0.0 {
            return;
        }
        // Bounded work per event; the rest stays in the accumulator for the next one.
        let rows = rows.clamp(-256.0, 256.0);
        self.scroll_rows -= rows;
        let at = ev.position - self.origin;
        let at = (f32::from(at.x), f32::from(at.y));
        for _ in 0..rows.abs() as usize {
            match self.term.encode_wheel(rows > 0.0, at, self.surface()) {
                Ok(Some(b)) => self.send(cx, Input::Bytes(b)),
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

    /// Moves our history by pixels (positive: back): whole rows go to the terminal's view, the rest is `lift`,
    /// how far the rows stand higher with the next one showing under them.
    pub(super) fn glide(&mut self, moved: f32, cx: &mut Context<Self>) {
        let line = f32::from(self.cell_size.1).max(1.);
        self.lift -= moved;
        let rows = (self.lift / line).floor();
        self.lift -= rows * line;
        if let Err(e) = self.term.scroll(rows as isize) {
            log::warn!("scroll: {e:?}");
        }
        let (top, shown, total) = self.term.span();
        if top + shown >= total {
            self.lift = 0.;
        }
        cx.notify();
    }

    /// The scrollbar held at a window point: the thumb's middle goes there.
    pub(super) fn drag_bar(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let (_, shown, total) = self.term.span();
        let h = f32::from(self.area.height);
        // The thumb's length as grid.rs draws it.
        let len = (h * shown as f32 / total.max(1) as f32).max(24.);
        let y = f32::from(at.y - self.origin.y) - len / 2.;
        let share = (y / (h - len).max(1.)).clamp(0., 1.);
        let row = (share * total.saturating_sub(shown) as f32).round() as usize;
        self.lift = 0.;
        self.view(Scroll::Row(row), cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_mouse_state_meets_every_event() {
        use Pointer::{Down, Move, Up};
        use Press::{Left, Middle, Right};
        let link = || {
            Some(Link {
                row: 1,
                from: 2,
                to: 5,
                to_url: "https://example.org".into(),
            })
        };
        let idle = || Mouse::Idle(None);
        let on_link = || Mouse::OnLink {
            to: "https://example.org".into(),
            cell: (3, 1),
        };
        // (name, state, event, state after, the terminal hears it)
        let rows = [
            (
                "press from rest",
                idle(),
                Down(Left),
                Mouse::Pressed(Left),
                true,
            ),
            (
                "press over a link drops its underline",
                Mouse::Idle(link()),
                Down(Right),
                Mouse::Pressed(Right),
                true,
            ),
            (
                "release at rest is nobody's",
                idle(),
                Up(Left),
                idle(),
                false,
            ),
            (
                "release at rest keeps the link",
                Mouse::Idle(link()),
                Up(Middle),
                Mouse::Idle(link()),
                false,
            ),
            ("move at rest is heard", idle(), Move, idle(), true),
            (
                "move at rest keeps the link",
                Mouse::Idle(link()),
                Move,
                Mouse::Idle(link()),
                true,
            ),
            (
                "second button while one is held",
                Mouse::Pressed(Left),
                Down(Middle),
                Mouse::Pressed(Left),
                false,
            ),
            (
                "same button again while held",
                Mouse::Pressed(Left),
                Down(Left),
                Mouse::Pressed(Left),
                false,
            ),
            (
                "its own release lets go",
                Mouse::Pressed(Left),
                Up(Left),
                idle(),
                true,
            ),
            (
                "right's own release lets go",
                Mouse::Pressed(Right),
                Up(Right),
                idle(),
                true,
            ),
            (
                "another button's release holds on",
                Mouse::Pressed(Left),
                Up(Middle),
                Mouse::Pressed(Left),
                false,
            ),
            (
                "another button's release holds on (right)",
                Mouse::Pressed(Middle),
                Up(Right),
                Mouse::Pressed(Middle),
                false,
            ),
            (
                "drag is heard",
                Mouse::Pressed(Left),
                Move,
                Mouse::Pressed(Left),
                true,
            ),
            (
                "second button over a pressed link",
                on_link(),
                Down(Right),
                on_link(),
                false,
            ),
            (
                "left release opens the link, and is heard",
                on_link(),
                Up(Left),
                idle(),
                true,
            ),
            (
                "another button's release keeps the link pressed",
                on_link(),
                Up(Middle),
                on_link(),
                false,
            ),
            (
                "dragged off a pressed link, it selects",
                on_link(),
                Move,
                Mouse::Pressed(Left),
                true,
            ),
            (
                "press while the bar is held",
                Mouse::Bar,
                Down(Left),
                Mouse::Bar,
                false,
            ),
            (
                "other press while the bar is held",
                Mouse::Bar,
                Down(Right),
                Mouse::Bar,
                false,
            ),
            (
                "left release lets the bar go",
                Mouse::Bar,
                Up(Left),
                idle(),
                false,
            ),
            (
                "middle release keeps the bar",
                Mouse::Bar,
                Up(Middle),
                Mouse::Bar,
                false,
            ),
            (
                "right release keeps the bar",
                Mouse::Bar,
                Up(Right),
                Mouse::Bar,
                false,
            ),
            (
                "bar drag is ours, not the terminal's",
                Mouse::Bar,
                Move,
                Mouse::Bar,
                false,
            ),
        ];
        for (name, from, what, to, heard) in rows {
            assert_eq!(from.after(what), (to, heard), "{name}");
        }
    }
}
