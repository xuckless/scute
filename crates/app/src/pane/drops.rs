//! Files dropped on a pane: their paths typed at the prompt, or the files put in its folder.

use super::*;

impl TermPane {
    /// Types `line` at the prompt (and Enter after it when `enter`), unless a full-screen program has the screen.
    pub(super) fn type_line(&mut self, line: String, enter: bool, cx: &mut Context<Self>) {
        if !self.term.alternate_screen() {
            // Our own words (quoted), so no question first.
            self.paste_text(Some(line), false, true, cx);
            if enter {
                self.send(cx, Input::Bytes(b"\r".to_vec()));
            }
        }
    }

    /// Files dropped on the grid: their paths, quoted, at the prompt, and a small menu to copy or move them into the
    /// pane's folder instead (`mouse.dropMenu`); with Alt, shown with `scee`.
    pub(super) fn dropped(
        &mut self,
        paths: &ExternalPaths,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let words: Vec<String> = (paths.paths().iter())
            .map(|p| p.display().to_string())
            .collect();
        let line = scute_config::scee::quote(&words);
        if window.modifiers().alt {
            return self.type_line(format!("scee {line}"), true, cx);
        }
        let line = format!("{line} ");
        let programs = &self.look.ui.programs;
        // Only a shell's own prompt takes the letters back one by one; what a program made of them is its own.
        let at_prompt = programs.of(&self.program()) == &programs.shell;
        let typed = match at_prompt && !self.term.alternate_screen() {
            true => line.chars().count(),
            false => 0,
        };
        self.type_line(line, false, cx);
        if !self.look.ui.mouse.drop_menu {
            return;
        }
        let sent = self.sent.get();
        let (at, paths) = (window.mouse_position(), paths.paths().to_vec());
        let (host, folder) = self.whereabouts();
        let folder = (cx.background_executor())
            .spawn(async move { crate::drop::here(&host, crate::restore::real(&folder)) });
        cx.spawn(async move |this, cx| {
            if let Some(into) = folder.await {
                let _ = this.update(cx, |p, cx| {
                    p.popup = Popup::Dropped {
                        at,
                        paths,
                        typed,
                        sent,
                        into,
                    };
                    cx.notify()
                });
            }
        })
        .detach();
    }

    /// Copies or moves the files just dropped into the pane's folder; their paths leave the prompt.
    pub(super) fn put_dropped(&mut self, how: Put, cx: &mut Context<Self>) {
        let Popup::Dropped {
            paths,
            typed,
            sent,
            into,
            ..
        } = std::mem::replace(&mut self.popup, Popup::None)
        else {
            return;
        };
        if sent == self.sent.get() {
            self.send(cx, Input::Bytes(vec![0x7f; typed]));
        }
        let done =
            (cx.background_executor()).spawn(async move { crate::drop::put(how, &paths, &into) });
        cx.spawn(async move |_, cx| {
            let word = match (done.await, how) {
                (Ok(()), Put::Copy) => "putCopy",
                (Ok(()), Put::Move) => "putMove",
                (Err(e), _) => {
                    log::warn!("dropped files: {e}");
                    "notPut"
                }
            };
            cx.update(|cx| crate::toast::say(cx, word))
        })
        .detach();
        cx.notify()
    }

    /// The menu after a drop.
    pub(super) fn drop_menu(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let Popup::Dropped { at, .. } = &self.popup else {
            return None;
        };
        let rows = (crate::drop::ROWS.iter())
            .map(|(label, glyph, how)| Row::Item {
                icon: (*glyph).into(),
                label: (*label).into(),
                keys: String::new(),
                on: false,
                lit: false,
                pick: *how,
            })
            .collect();
        let (pick, close) = (cx.entity().downgrade(), cx.entity().downgrade());
        Some(crate::menu::panel(
            "drop-menu",
            &self.look,
            rows,
            Place::At(*at),
            move |how, _, cx| {
                let _ = pick.update(cx, |p, cx| p.put_dropped(how, cx));
            },
            move |_, cx| {
                let _ = close.update(cx, |p, cx| {
                    p.popup = Popup::None;
                    cx.notify()
                });
            },
        ))
    }
}
