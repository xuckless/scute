//! What the session says: its bytes fed to the terminal, its signals and news acted on.

use super::*;

/// How much of the stream is kept from one chunk to the next: more than a clipboard query is long.
pub(super) const QUERY: usize = 32;

/// Whether `chunk` brings the `?` of a clipboard query (`ESC ] 52 ; <which> ; ?`), however much of its start came
/// before. `tail` is the end of what did, and is left as the end of the stream with `chunk` on it.
pub(super) fn asks_clipboard(tail: &mut Vec<u8>, chunk: &[u8]) -> bool {
    let is_query = |before: &[u8]| {
        let Some(mut head) = before.strip_suffix(b";") else {
            return false;
        };
        while let [rest @ .., c] = head
            && c.is_ascii_alphanumeric()
        {
            head = rest;
        }
        head.ends_with(b"\x1b]52;")
    };
    // Only a `?` near the start can have its own start in the chunk before.
    let kept = tail.len();
    tail.extend_from_slice(&chunk[..chunk.len().min(QUERY)]);
    let asks = (chunk.iter().enumerate())
        .filter(|(_, c)| **c == b'?')
        .any(|(i, _)| match i < QUERY {
            true => is_query(&tail[..kept + i]),
            false => is_query(&chunk[..i]),
        });
    if chunk.len() > QUERY {
        tail.clear();
        tail.extend_from_slice(&chunk[chunk.len() - QUERY..]);
    } else {
        tail.drain(..tail.len().saturating_sub(QUERY));
    }
    asks
}

pub(super) fn status(f: &[(String, String)]) -> Status {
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

impl TermPane {
    /// A program that asked (mode 1004) hears when this pane gains or loses the keys.
    pub(super) fn keys_came_or_went(&mut self, focused: bool, cx: &mut Context<Self>) {
        self.had_focus = focused;
        // Seen, once, as the keys arrive: marking it unread while it has them holds until they come back.
        self.unread &= !focused;
        match self.term.encode_focus(focused) {
            Ok(bytes) if !bytes.is_empty() => self.send(cx, Input::Bytes(bytes)),
            Ok(_) => {}
            Err(e) => log::warn!("focus: {e:?}"),
        }
        cx.notify();
    }

    /// One message from the session.
    pub(super) fn take(&mut self, out: Output, cx: &mut Context<Self>) {
        match out {
            Output::Bytes(b) => {
                // The text moves under the pointer: the link it underlined is found again at its next move.
                self.mouse.grid_moved();
                self.look(false, cx);
                self.caret_on = true;
                self.streamed = Instant::now();
                // A program asking for the clipboard (OSC 52 `?`) gets what is there now. Read only when asked:
                // every chunk of output comes through here.
                if asks_clipboard(&mut self.tail, &b)
                    && matches!(self.answers(), Answers::Us)
                    && crate::live::design(cx)
                        .trust
                        .rules_for(&self.whereabouts().0)
                        .clipboard_read
                        == Allow::Show
                {
                    let clip = cx.read_clipboard(ClipboardKind::Standard);
                    self.term
                        .set_clip(clip.and_then(|c| c.text()).unwrap_or_default());
                }
                let signals = self.term.feed(&b);
                // A Rex snapshot that could not be taken: the screen starts empty, and the person is told why.
                if let Some(why) = self.term.take_snapshot_fault() {
                    log::warn!("the session's history was dropped: {why:?}");
                    crate::toast::say(cx, "historyLost");
                }
                for s in signals {
                    match s.kind {
                        Kind::Scee => {
                            if let Some(mut show) = Show::decode(&fields(&s.body)) {
                                // A command that leaves its width out gets ours (`ui.json` `inlay.cols`), kept in the pane.
                                if show.flag("cols").is_none() {
                                    show.cols = self.look.ui.inlay.cols.min(self.grid.0);
                                }
                                self.shown_ids += 1;
                                let (host, opens) = (self.whereabouts().0, show.opens);
                                let anchor = self.term.anchor(s.row, s.col);
                                let at = (s.row, s.col);
                                let shown = Shown::new(
                                    self.shown_ids,
                                    at,
                                    anchor,
                                    show,
                                    host,
                                    Asked::Program,
                                );
                                match opens {
                                    Opens::Line => self.shown.push(shown),
                                    Opens::Split => self.show_aside(shown, cx),
                                }
                            }
                        }
                        Kind::Status => self.status = status(&fields(&s.body)),
                        // A command starts (OSC 133 C) and ends (D): how long it ran, for "finished" notices.
                        Kind::Prompt => match s.body.first().inspect(|_| self.look(true, cx)) {
                            Some(b'C') => self.ran = Some(Instant::now()),
                            Some(b'D') => {
                                if let Some(t) = self.ran.take() {
                                    cx.emit(PaneEvent::Finished(t.elapsed()))
                                }
                            }
                            _ => {}
                        },
                        // `clear` or Ctrl+L: what showed on the screen's rows goes with them; the history keeps its own.
                        Kind::Erased => {
                            let term = &self.term;
                            // Judged by where the screen was when it was erased: the same output may have scrolled on.
                            let above = |a: &Anchor| {
                                term.row_of(a)
                                    .is_some_and(|(row, _)| row < i64::from(s.row))
                            };
                            self.shown.retain(|s| s.anchor.as_ref().is_some_and(above));
                            // The split stays; the row its command was on is another's now.
                            if let Some(s) = self.aside.as_mut().map(|a| &mut a.shown)
                                && !s.anchor.as_ref().is_some_and(above)
                            {
                                s.anchor = None;
                            }
                        }
                        Kind::Rex | Kind::Iterm | Kind::Sixel => {}
                    }
                }
                let reply = self.term.take_replies();
                if !reply.is_empty() {
                    self.send(cx, Input::Bytes(reply));
                }
                for news in self.term.take_news() {
                    match news {
                        News::Named => self.limits(cx),
                        News::Bell => {
                            self.unread = true;
                            cx.emit(PaneEvent::Bell)
                        }
                        News::Notify { title, body } => {
                            self.unread = true;
                            cx.emit(PaneEvent::Notify { title, body })
                        }
                        News::Progress(p) => {
                            self.progress = (p != Progress::Done).then_some(p);
                            cx.emit(PaneEvent::Progress(p))
                        }
                        News::Copy {
                            text,
                            primary: true,
                        } => to_primary(cx, text),
                        News::Copy { text, .. } => {
                            crate::toast::copy(cx, ClipboardItem::new_string(text))
                        }
                    }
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
            Output::Event { name, payload } if name == "foreground" => {
                let words = payload["words"].as_array().into_iter().flatten();
                let words = words
                    .filter_map(|w| w.as_str().map(str::to_owned))
                    .collect();
                // Synchronous with the stream, so the newest look: an answer still on its way is older.
                self.look_gen += 1;
                let stamp = self.look_gen;
                self.front(&[words], payload["first"] != false, stamp, cx)
            }
            Output::Event { .. } => {}
            Output::Link(link) => {
                // The link's news is the pane's life, which the tab shows (`ui.json` `programs` rows `reconnecting`
                // and `gone`); a program that has ended stays ended whatever the link does after.
                self.life = match (link, std::mem::replace(&mut self.life, Life::Running)) {
                    (_, ended @ (Life::Exited(_) | Life::Closed(_))) => ended,
                    (LinkState::Connected, Life::Running | Life::Reconnecting(_)) => Life::Running,
                    (
                        LinkState::Reconnecting { attempt },
                        Life::Running | Life::Reconnecting(_),
                    ) => Life::Reconnecting(attempt),
                    (LinkState::Gone(why), Life::Running | Life::Reconnecting(_)) => {
                        self.rest_hands();
                        Life::Closed(why)
                    }
                }
            }
            // Typing Rex could not take (it was away too long, or a write went unanswered): never sent twice, so said.
            Output::InputLost { bytes } => {
                log::warn!("{bytes} bytes of typing did not reach the session");
                crate::toast::say(cx, "typingLost");
            }
            Output::Exited(code) => {
                self.life = Life::Exited(code);
                if let Seat::Open(pane) = &mut self.seat {
                    pane.pid = None;
                }
                self.rest_hands();
                cx.emit(PaneEvent::Ended)
            }
            Output::Closed(why) => {
                if matches!(self.life, Life::Running | Life::Reconnecting(_)) {
                    self.life = Life::Closed(why);
                    self.rest_hands();
                }
            }
        }
    }
}
