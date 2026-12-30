//! What is done to a pane from outside its grid: typing, pasting, clearing, finding.

use super::*;

impl TermPane {
    /// Takes the terminal back from any other client of its session, at this pane's size.
    pub fn claim(&self, cx: &mut App) {
        self.send(cx, Input::Claim);
    }

    /// Types `text` into the program, as if keyed (a palette command at the prompt, an agent's answer).
    pub fn put(&self, text: &str, cx: &mut App) {
        self.type_in(cx, text.as_bytes().to_vec());
    }

    /// Sends what a person types. A terminal at another client's size (a phone's) is taken back first: whoever types
    /// has it at their own size.
    pub(super) fn type_in(&self, cx: &mut App, bytes: Vec<u8>) {
        if self.term.size() != self.grid {
            self.claim(cx);
        }
        self.send(cx, Input::Bytes(bytes));
    }

    /// The screen's last `n` rows as text, for an agent's choices.
    pub fn last_lines(&self, n: usize) -> Vec<String> {
        let rows = self
            .frame
            .as_ref()
            .map(|f| f.rows.as_slice())
            .unwrap_or_default();
        rows[rows.len().saturating_sub(n)..]
            .iter()
            .map(|runs| runs.iter().map(|r| r.text.as_str()).collect())
            .collect()
    }

    /// Hands input to the session. A full queue loses it, and the person is told; a closed one is a session
    /// already gone, which the pane shows by itself.
    pub(super) fn send(&self, cx: &mut App, input: Input) {
        let to = match &self.seat {
            Seat::Open(pane) => &pane.input,
            Seat::Opening {
                held: (hold, _), ..
            } => hold,
        };
        if matches!(input, Input::Bytes(_)) {
            self.sent.set(self.sent.get() + 1);
        }
        match to.try_send(input) {
            Ok(()) => {}
            Err(async_channel::TrySendError::Full(_)) => crate::toast::say(cx, "typingLost"),
            Err(async_channel::TrySendError::Closed(_)) => {
                log::warn!("the session is gone; input dropped")
            }
        }
    }

    pub fn paste(&mut self, cx: &mut Context<Self>) {
        let text = cx
            .read_clipboard(ClipboardKind::Standard)
            .and_then(|c| c.text());
        self.paste_text(text, false, false, cx);
    }

    /// Pastes through libghostty; text that could run commands waits for a yes when `paste.askUnsafe` is on.
    pub(super) fn paste_text(
        &mut self,
        text: Option<String>,
        primary: bool,
        sure: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(text) = text else {
            return;
        };
        let sure = sure || !self.look.ui.paste.ask_unsafe;
        match self.term.paste(&text, primary, sure) {
            Ok(Pasted::Bytes(bytes)) => {
                let _ = self.term.scroll_to_bottom();
                self.type_in(cx, bytes)
            }
            Ok(Pasted::Unsafe) => self.popup = Popup::Ask { text, primary },
            Err(e) => log::warn!("paste: {e:?}"),
        }
        cx.notify();
    }

    /// Squeezes the scrollback a step at a time once output has rested `scroll.idle` ms.
    pub(super) fn rest(&mut self, cx: &mut Context<Self>) {
        let idle = Duration::from_millis(self.look.ui.scroll.idle as u64);
        self._idle = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(idle).await;
            while let Ok(true) = this.update(cx, |p, _| p.term.compress()) {
                cx.background_executor()
                    .timer(Duration::from_millis(1))
                    .await;
            }
        }));
    }

    /// Moves the view: by prompts, rows, or to an end.
    pub fn view(&mut self, to: Scroll, cx: &mut Context<Self>) {
        if let Err(e) = self.term.scroll_to(to) {
            log::warn!("scroll: {e:?}");
        }
        cx.notify();
    }

    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        let _ = self.term.select_all();
        cx.notify();
    }

    /// Puts the last command's output on the clipboard (and leaves it selected).
    pub fn copy_output(&mut self, cx: &mut Context<Self>) {
        if let Ok(true) = self.term.select_last_output() {
            self.copy(cx);
        }
        cx.notify();
    }

    /// Clears the screen the way the shell does (Ctrl+L) and forgets the scrollback.
    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.term.clear_history();
        match self.remote() {
            Some(r) => r.wipe("clear"),
            None if self.term.alternate_screen() => {}
            None => self.send(cx, Input::Bytes(b"\x0c".to_vec())),
        }
        self.shown.clear();
        if let Some(a) = &mut self.aside {
            a.shown.anchor = None;
        }
        cx.notify();
    }

    /// A fresh terminal, as `reset` would leave it.
    pub fn reset(&mut self, cx: &mut Context<Self>) {
        self.term.reset();
        if let Some(r) = self.remote() {
            r.wipe("reset");
        }
        self.shown.clear();
        if let Some(a) = &mut self.aside {
            a.shown.anchor = None;
        }
        self.frame = None;
        // Fresh means fresh: no pre-reset agent state survives on the tab.
        (
            self.status,
            self.progress,
            self.ran,
            self.unread,
            self.preedit,
        ) = (Status::default(), None, None, false, None);
        self.close_find(cx);
    }

    /// The program is gone: nothing is held, open or owed any more.
    pub(super) fn rest_hands(&mut self) {
        (self.mouse, self.popup) = (Mouse::Idle(None), Popup::None);
        (self._autoscroll, self._settle, self.look_later) = (None, None, None);
        (self.status, self.progress, self.ran, self.preedit) =
            (Status::default(), None, None, None);
    }

    /// Opens the find bar (or gives it the keys again).
    pub fn open_find(&mut self, cx: &mut Context<Self>) {
        if self.find.is_none() {
            let look = self.look.clone();
            let field = cx.new(|cx| Field::new("", "Find", look, cx));
            let events = cx.subscribe(&field, |p, field, ev, cx| match ev {
                FieldEvent::Change => {
                    let needle = field.read(cx).text().to_owned();
                    p.search(needle, cx)
                }
                FieldEvent::Submit => p.find_step(true, cx),
                FieldEvent::Cancel => p.close_find(cx),
            });
            self.find = Some(Find {
                _events: events,
                field,
                needle: String::new(),
                at: None,
                total: 0,
            });
        }
        // The bar is the terminal's.
        self.reach(Reach::To(Keys::Terminal), cx);
        self.hand_keys = self.find.as_ref().map(|f| f.field.read(cx).focus.clone());
        cx.notify();
    }

    pub(super) fn search(&mut self, needle: String, cx: &mut Context<Self>) {
        let total = self.term.find(&needle).unwrap_or(0);
        if let Some(f) = &mut self.find {
            (f.needle, f.total, f.at) = (needle, total, None);
        }
        cx.notify();
    }

    /// Picks the next older (`older`) or newer match and scrolls to it.
    pub fn find_step(&mut self, older: bool, cx: &mut Context<Self>) {
        if let (Some(f), Ok(step)) = (&mut self.find, self.term.find_step(older)) {
            f.at = step.map(|(at, _)| at);
            f.total = step.map_or(0, |(_, total)| total);
        }
        cx.notify();
    }

    pub fn close_find(&mut self, cx: &mut Context<Self>) {
        self.term.find_clear();
        self.find = None;
        self.hand_keys = Some(self.focus.clone());
        cx.notify();
    }
}
