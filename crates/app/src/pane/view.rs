//! The pane drawn, and its grid fitted to the room it has.

use super::*;

/// The pane's right-click menu: (label, action, icon); an empty label is a separator. Add a row to add an item; its
/// shortcut comes from the action's binding in `ui.json`.
pub(super) const MENU: &[(&str, &str, &str)] = &[
    ("Copy", "copy", "copy"),
    ("Paste", "paste", "paste"),
    ("Select all", "selectAll", ""),
    ("Copy last output", "copyOutput", "copy"),
    ("", "", ""),
    ("Find", "find", "search"),
    ("Clear", "clear", ""),
    ("", "", ""),
    ("Split right", "splitRight", "split-right"),
    ("Split left", "splitLeft", ""),
    ("Split down", "splitDown", "split-down"),
    ("Split up", "splitUp", ""),
    ("Open in new tab", "paneToTab", "open"),
    ("Zoom pane", "zoomPane", "maximize"),
    ("Close pane", "closePane", "x"),
    ("", "", ""),
    ("New tab", "newTab", "plus"),
    ("Close tab", "closeTab", "x"),
    ("", "", ""),
    ("Next theme", "theme", "contrast"),
];

impl Render for TermPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let metrics = self.cell(window);
        let line = px(metrics.cell().1);
        if let Some(keys) = self.hand_keys.take() {
            window.focus(&keys, cx);
        }
        let focused = self.focus.is_focused(window);
        let mut frame = self.frame.clone();
        let look = self.look.clone();
        let this = cx.entity().downgrade();
        let mouse = this.clone();
        let top = self.term.viewport_top();
        let rows_on_screen = u32::from(self.grid.1);
        // The cursor glides to its new cell (`prompt.glide` ms); it jumps under reduce motion.
        let glide_ms = Duration::from_millis(look.ui.prompt.glide as u64);
        // While output streams the caret jumps: gliding behind every character reads as lag.
        let streaming = self.streamed.elapsed() < glide_ms * 2;
        let glide = Timing::new(
            if streaming { Duration::ZERO } else { glide_ms },
            Curves::EASE_OUT,
        );
        let id = cx.entity_id();
        let caret_on = self.caret_on || !focused;
        let blink_on = self.caret_on;
        let cursor_at = frame
            .as_ref()
            .and_then(|f| f.cursor)
            .filter(|c| caret_on || !c.blinking)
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
        // Pixels of scroll only while looking back, where the row under the screen exists to show.
        if frame.as_ref().is_none_or(|f| f.below == 0) {
            self.lift = 0.;
        }
        let lift = self.lift;
        // `scroll.bar` off: grid.rs draws no thumb.
        let thumb = if look.ui.scroll.bar { span } else { (0, 0, 0) };
        // The history thumb (grid.rs draws it) takes a press and a drag over a wider strip, only while looking back.
        let (offset, shown, total) = span;
        let scrollbar =
            (look.ui.scroll.bar && total > shown && offset + shown < total).then(|| {
                div()
                    .id("scrollbar")
                    .occlude()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .right_0()
                    .w(px(look.ui.scroll.grab))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|p, ev: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            if matches!(p.mouse, Mouse::Idle(_)) {
                                p.mouse = Mouse::Bar;
                                p.drag_bar(ev.position, cx)
                            }
                        }),
                    )
            });

        // What `scee` showed, wherever its rows are on screen now; none over a full-screen program. A playing film
        // scrolled off follows in the corner (the latest one); the rest off screen stop.
        let me = cx.entity().downgrade();
        let alt = self.term.alternate_screen();
        // Each follows its anchor; one whose rows are gone (trimmed, cleared) goes too.
        let term = &self.term;
        self.shown
            .retain_mut(|s| match s.anchor.as_ref().map(|a| term.row_of(a)) {
                Some(Some((row, col))) => {
                    (s.row, s.col) = (u32::try_from(row).unwrap_or(0), col);
                    true
                }
                Some(None) => false,
                None => true,
            });
        // The split's thing has a command in the history too; with its row gone there is none to rewrite (row 0).
        if let Some(s) = self.aside.as_mut().map(|a| &mut a.shown) {
            let at = s.anchor.as_ref().and_then(|a| term.row_of(a));
            (s.row, s.col) = at.map_or((0, 0), |(row, col)| (u32::try_from(row).unwrap_or(0), col));
        }
        // Found once the gone ones are out: a position from before would name another.
        let follow = (look.ui.inlay.follow_film && !alt)
            .then(|| {
                self.shown
                    .iter()
                    .rposition(|s| s.playing() && !s.visible(top, rows_on_screen))
            })
            .flatten();
        let mut pictures = Vec::new();
        let remote = self.remote().cloned();
        let remote = remote.as_ref();
        let aside = self.aside.iter().map(|a| &a.shown);
        for s in self.shown.iter().chain(aside) {
            // The command ends on the row above the thing; drawn only when all of it is on screen.
            let typed = s.row.checked_sub(1).and_then(|end| {
                let breaks = s.first.iter().map(|w| w.matches('\n').count()).sum();
                let start = self.term.command_start(end, s.first.first()?, breaks);
                Some(start.checked_sub(top)? as usize..=end.checked_sub(top)? as usize)
            });
            if let (Some(rows), Some(frame), false) = (typed, frame.as_mut(), alt) {
                pictures.extend(crate::inlay::retold(
                    s,
                    frame,
                    rows,
                    self.cell_size,
                    px(metrics.size),
                    &look,
                ));
            }
        }
        for (i, s) in self.shown.iter_mut().enumerate() {
            let stands = if Some(i) == follow {
                Some(Stands::Corner(self.area.width))
            } else {
                (s.visible(top, rows_on_screen) && !alt).then_some(Stands::Rows(top))
            };
            match stands {
                Some(stands) => pictures.push(crate::inlay::draw(
                    s,
                    stands,
                    self.cell_size,
                    &look,
                    &me,
                    remote,
                    window,
                    cx,
                )),
                None => s.rest(cx),
            }
        }

        pictures.extend(crate::kitty::draw(
            &mut self.term,
            &mut self.pictures,
            self.cell_size,
        ));
        // A playing Kitty animation wakes the pane for its next frame.
        if self._animate.is_none()
            && let Some(wait) = self
                .term
                .tick_pictures(self.born.elapsed().as_millis() as u64)
        {
            self._animate = Some(cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(wait.max(8)))
                    .await;
                let _ = this.update(cx, |p, cx| {
                    p._animate = None;
                    cx.notify()
                });
            }));
        }

        let (menu_at, menu_link, asks) = match &self.popup {
            Popup::None | Popup::Dropped { .. } => (None, None, false),
            Popup::Menu { at, link } => (Some(*at), link.clone(), false),
            Popup::Ask { .. } => (None, None, true),
        };
        let about = menu_link.as_deref().map(|l| match source(l) {
            Source::Url => About::Web,
            Source::Path | Source::Refused if self.local_path(l).is_some() => About::Path,
            Source::Path | Source::Refused => About::Other,
        });
        let link_rows = LINK_MENU
            .iter()
            .filter(|(.., on)| about.is_some_and(|a| on.contains(&a)))
            .map(|(label, action, glyph, _)| (*label, *action, *glyph))
            .chain(menu_link.as_ref().map(|_| ("", "", "")));
        let menu = menu_at.map(|at| {
            let rows = link_rows
                .chain(MENU.iter().copied())
                .map(|(label, action, glyph)| match label {
                    "" => Row::Line,
                    _ => Row::Item {
                        icon: glyph.into(),
                        label: label.into(),
                        keys: caps(&self.chords, action).join(" "),
                        on: false,
                        lit: false,
                        pick: action,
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
                        // A link row acts on the link the menu opened on, which goes with the menu.
                        match std::mem::replace(&mut p.popup, Popup::None) {
                            Popup::Menu { link: Some(to), .. }
                                if LINK_ACTIONS.iter().any(|(n, _)| *n == action) =>
                            {
                                p.link_act(action, Some(to), cx)
                            }
                            Popup::Menu { .. }
                            | Popup::Dropped { .. }
                            | Popup::Ask { .. }
                            | Popup::None => cx.emit(PaneEvent::Action(action)),
                        }
                        cx.notify()
                    });
                },
                move |_, cx| {
                    let _ = close.update(cx, |p, cx| {
                        p.popup = Popup::None;
                        cx.notify()
                    });
                },
            )
        });
        // A paste that could run commands asks first, in place, in the menu's words.
        let ask = asks.then(|| {
            let rows = std::iter::once(Row::Head("This paste can run commands".into()))
                .chain(ASK.iter().map(|(label, yes)| Row::Item {
                    icon: "".into(),
                    label: (*label).into(),
                    keys: String::new(),
                    on: false,
                    lit: false,
                    pick: *yes,
                }))
                .collect();
            let (pick, close) = (me.clone(), me.clone());
            crate::menu::panel(
                "paste-ask",
                &self.look,
                rows,
                Place::At(self.origin + parallax::gpui::point(self.look.g(2.), self.look.g(2.))),
                move |yes, _, cx| {
                    let _ = pick.update(cx, |p, cx| {
                        match std::mem::replace(&mut p.popup, Popup::None) {
                            Popup::Ask { text, primary } if yes => {
                                p.paste_text(Some(text), primary, true, cx)
                            }
                            Popup::Ask { .. }
                            | Popup::Menu { .. }
                            | Popup::Dropped { .. }
                            | Popup::None => {}
                        }
                        cx.notify()
                    });
                },
                move |_, cx| {
                    let _ = close.update(cx, |p, cx| {
                        p.popup = Popup::None;
                        cx.notify()
                    });
                },
            )
        });
        // Find matches washed in the accent, and the hovered link underlined.
        let (cw, ch) = (f32::from(self.cell_size.0), f32::from(self.cell_size.1));
        let mark = |row: u16, from: u16, to: u16, top_frac: f32, h: f32| {
            div()
                .absolute()
                .left(px(f32::from(from) * cw))
                .top(px((f32::from(row) + top_frac) * ch))
                .w(px(f32::from(to.saturating_sub(from) + 1) * cw))
                .h(px(h))
        };
        let wash = crate::look::hsla(look.roles.accent).opacity(look.ui.find.highlight);
        let found = if self.find.is_some() {
            let found = self.term.found();
            // Output since the search (`found` reads it): the count follows, and the place in it is no longer known.
            let total = self.term.find_total();
            if let Some(f) = &mut self.find
                && f.total != total
            {
                (f.total, f.at) = (total, None);
            }
            found
        } else {
            Vec::new()
        };
        let link = match &self.mouse {
            Mouse::Idle(link) => link.as_ref(),
            Mouse::OnLink { .. } | Mouse::Pressed(_) | Mouse::Bar => None,
        };
        let marks =
            found
                .into_iter()
                .map(|(row, from, to)| mark(row, from, to, 0., ch).bg(wash))
                .chain(link.map(|l| {
                    mark(l.row, l.from, l.to, 1., 1.).bg(crate::look::hsla(look.roles.ink))
                }))
                .collect::<Vec<_>>();
        let bar = self.find.as_ref().map(|f| {
            let me = me.clone();
            crate::find::bar(f, &look, move |action, _, cx| {
                let _ = me.update(cx, |p, cx| match action {
                    "findNext" => p.find_step(true, cx),
                    "findPrev" => p.find_step(false, cx),
                    _ => p.close_find(cx),
                });
            })
        });
        let drop = self.drop_menu(cx);
        let (typing, keys) = (cx.entity().downgrade(), self.focus.clone());
        // What the input method is composing, underlined at the cursor in the grid's type.
        let composing = self
            .preedit
            .clone()
            .zip(frame.as_ref().and_then(|f| f.cursor))
            .map(|(text, c)| {
                div()
                    .absolute()
                    .left(px(f32::from(c.col) * cw))
                    .top(px(f32::from(c.row) * ch))
                    .h(px(ch))
                    .flex()
                    .items_center()
                    .bg(crate::look::hsla(look.roles.ground))
                    .text_color(crate::look::hsla(look.roles.ink))
                    .font_family(SharedString::from(look.ui.kind.mono.clone()))
                    .text_size(px(metrics.size))
                    .underline()
                    .child(text)
            });
        let pointer_shape = if link.is_some() {
            Some(CursorStyle::PointingHand)
        } else {
            self.term
                .pointer_shape()
                .and_then(|s| SHAPES.iter().find(|(k, _)| *k == s).map(|(_, c)| *c))
        };
        div()
            .id("pane")
            .track_focus(&self.focus)
            .key_context("Terminal")
            .size_full()
            .flex()
            .flex_col()
            // Keys typed in the find bar bubble through here: only the grid's own go to the program.
            .on_key_down(cx.listener(|p, ev: &KeyDownEvent, window, cx| {
                if p.focus.is_focused(window) {
                    p.key_down(ev, cx)
                }
            }))
            .on_key_up(cx.listener(|p, ev: &KeyUpEvent, window, cx| {
                if p.focus.is_focused(window) {
                    p.key(&ev.keystroke, Stroke::Release, false, cx)
                }
            }))
            // A page in the grid keeps the keys until `keys.releaseKeys` gives them back to the grid.
            .capture_key_down(cx.listener(Self::release_keys))
            .on_drop(
                cx.listener(|p, paths: &ExternalPaths, window, cx| p.dropped(paths, window, cx)),
            )
            .on_scroll(
                cx.listener(move |p, ev: &ScrollEvent, window, cx| p.wheel(ev, line, window, cx)),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|p, _, window, cx| window.focus(&p.focus, cx)),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|p, _, window, cx| window.focus(&p.focus, cx)),
            )
            .children(menu)
            .children(drop)
            .children(ask)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .child(
                        canvas(
                            move |bounds, window, cx| {
                                let _ = this.update(cx, |p, cx| p.fit(bounds, &metrics, cx));
                                window.insert_hitbox(bounds, HitboxBehavior::Normal)
                            },
                            move |bounds, hitbox, window, cx| {
                                // The arrow over the grid (owner, 2026-12-18), unless a link or the program
                                // asks for another shape.
                                window.set_cursor_style(
                                    pointer_shape.unwrap_or(CursorStyle::Arrow),
                                    &hitbox,
                                );
                                if let Some(me) = typing.upgrade() {
                                    window.handle_input(
                                        &keys,
                                        ElementInputHandler::new(bounds, me),
                                        cx,
                                    );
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
                                                let over = hitbox.is_hovered(window);
                                                // A release that never reached us (the window lost the pointer
                                                // mid-drag): the first move with no button down is that release.
                                                let lost = match (&p.mouse, ev.pressed_button) {
                                                    (Mouse::Pressed(q), None) => Some(*q),
                                                    (Mouse::OnLink { .. } | Mouse::Bar, None) => {
                                                        Some(Press::Left)
                                                    }
                                                    (
                                                        Mouse::Idle(_)
                                                        | Mouse::OnLink { .. }
                                                        | Mouse::Pressed(_)
                                                        | Mouse::Bar,
                                                        _,
                                                    ) => None,
                                                };
                                                if let Some(q) = lost {
                                                    p.pointer(
                                                        Pointer::Up(q),
                                                        ev.position,
                                                        &ev.modifiers,
                                                        cx,
                                                    );
                                                }
                                                match (&p.mouse, over) {
                                                    (Mouse::Idle(_), true) => {
                                                        p.hover(ev.position, &ev.modifiers, cx)
                                                    }
                                                    (Mouse::Idle(Some(_)), false) => {
                                                        p.mouse = Mouse::Idle(None);
                                                        cx.notify()
                                                    }
                                                    (Mouse::Idle(None), false)
                                                    | (
                                                        Mouse::OnLink { .. }
                                                        | Mouse::Pressed(_)
                                                        | Mouse::Bar,
                                                        _,
                                                    ) => {}
                                                }
                                                if !matches!(p.mouse, Mouse::Idle(_))
                                                    || (p.term.mouse_tracking() && over)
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
                                        &frame,
                                        &look,
                                        bounds,
                                        &metrics,
                                        focused,
                                        cursor_at,
                                        blink_on,
                                        thumb,
                                        px(lift),
                                        window,
                                        cx,
                                    );
                                }
                            },
                        )
                        .absolute()
                        .inset_0(),
                    )
                    .child(
                        div()
                            .absolute()
                            .left_0()
                            .right_0()
                            .top(px(-lift))
                            .bottom(px(lift))
                            .children(pictures)
                            .children(marks)
                            .children(composing),
                    )
                    .children(scrollbar)
                    .children(bar)
                    .children(crate::card::row(
                        &self.place,
                        self.term.alternate_screen(),
                        {
                            let me = cx.entity().downgrade();
                            Box::new(move |cx| {
                                let _ = me.update(cx, |_, cx| {
                                    cx.emit(PaneEvent::Action("recommendations"))
                                });
                            })
                        },
                        &self.look,
                        cx,
                    )),
            )
    }
}

/// What the link under a menu is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum About {
    Web,
    /// A path on this machine.
    Path,
    Other,
}

/// The menu's rows over a link: (label, action, icon, the links it is for). Above `MENU`.
pub(super) const LINK_MENU: &[(&str, &str, &str, &[About])] = &[
    ("Open here", "openHere", "eye", &[About::Web]),
    ("Open in browser", "openInBrowser", "globe", &[About::Web]),
    (
        "Open link",
        "openLink",
        "globe",
        &[About::Path, About::Other],
    ),
    (
        "Copy link",
        "copyLink",
        "copy",
        &[About::Web, About::Path, About::Other],
    ),
    ("Copy path", "copyPath", "copy", &[About::Path]),
    ("Show here", "showHere", "eye", &[About::Path]),
];

/// The question a paste that could run commands asks: (label, what it does).
pub(super) const ASK: &[(&str, bool)] = &[("Paste anyway", true), ("Don't paste", false)];

/// The pointer shape a program asked for (OSC 22), as GPUI's.
pub(super) const SHAPES: &[(scute_vt::Shape, CursorStyle)] = &[
    (scute_vt::Shape::Pointer, CursorStyle::PointingHand),
    // libghostty starts every terminal on `Text`, so this row is what the pointer is over a plain shell: the arrow
    // (owner, 2026-12-18), never the I-beam.
    (scute_vt::Shape::Text, CursorStyle::Arrow),
    (scute_vt::Shape::Crosshair, CursorStyle::Crosshair),
    (scute_vt::Shape::Grab, CursorStyle::OpenHand),
    (scute_vt::Shape::Grabbing, CursorStyle::ClosedHand),
    (scute_vt::Shape::Move, CursorStyle::ClosedHand),
    (
        scute_vt::Shape::NotAllowed,
        CursorStyle::OperationNotAllowed,
    ),
    (scute_vt::Shape::NoDrop, CursorStyle::OperationNotAllowed),
    (scute_vt::Shape::ContextMenu, CursorStyle::ContextualMenu),
    (scute_vt::Shape::Copy, CursorStyle::DragCopy),
    (scute_vt::Shape::Alias, CursorStyle::DragLink),
    (scute_vt::Shape::ColResize, CursorStyle::ResizeColumn),
    (scute_vt::Shape::EwResize, CursorStyle::ResizeLeftRight),
    (scute_vt::Shape::EResize, CursorStyle::ResizeRight),
    (scute_vt::Shape::WResize, CursorStyle::ResizeLeft),
    (scute_vt::Shape::RowResize, CursorStyle::ResizeRow),
    (scute_vt::Shape::NsResize, CursorStyle::ResizeUpDown),
    (scute_vt::Shape::NResize, CursorStyle::ResizeUp),
    (scute_vt::Shape::SResize, CursorStyle::ResizeDown),
    (
        scute_vt::Shape::NwseResize,
        CursorStyle::ResizeUpLeftDownRight,
    ),
    (
        scute_vt::Shape::NeswResize,
        CursorStyle::ResizeUpRightDownLeft,
    ),
];

impl TermPane {
    /// The cell for the current type and zoom, from the font's own metrics, in whole device pixels.
    pub(super) fn cell(&self, window: &mut Window) -> Metrics {
        let t = &self.look.ui.kind;
        let size = px(t.size * self.zoom);
        let text = window.text_system();
        let id = text.resolve_font(&self.look.mono(false, false));
        let face = Face {
            advance: text
                .advance(id, size, 'M')
                .map_or(f32::from(size) * 0.6, |a| f32::from(a.width)),
            ascent: f32::from(text.ascent(id, size)).abs(),
            descent: f32::from(text.descent(id, size)).abs(),
            x_height: f32::from(text.x_height(id, size)).abs(),
        };
        Metrics::new(face, t, self.zoom, window.scale_factor())
    }

    /// The pane was laid out at `bounds`: fit the grid to it and tell the session.
    pub(super) fn fit(&mut self, bounds: Bounds<Pixels>, m: &Metrics, cx: &mut Context<Self>) {
        self.area = bounds.size;
        self.origin = bounds.origin;
        let (cols, rows) = m.fit(f32::from(bounds.size.width), f32::from(bounds.size.height));
        let (cell_w, line) = m.cell();
        self.cell_size = (px(cell_w), px(line));
        if (cols, rows) == self.grid {
            return;
        }
        self.mouse.grid_moved();
        // The first size is the program's from the start; later ones settle.
        let first = self.grid == (0, 0);
        self.grid = (cols, rows);
        let (w, h) = (cell_w.round() as u16, line.round() as u16);
        // While an edge is dragged the program follows at a beat of `scroll.settle` ms, always to the newest size.
        let beat = Duration::from_millis(self.look.ui.scroll.settle as u64);
        if first || beat.is_zero() {
            self.resize_now(cols, rows, w, h, cx);
            return;
        }
        if self._settle.is_some() {
            return;
        }
        self._settle = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(beat).await;
            let _ = this.update(cx, |p, cx| {
                p._settle = None;
                let ((cols, rows), (w, h)) = (p.grid, p.cell_size);
                p.resize_now(
                    cols,
                    rows,
                    f32::from(w).round() as u16,
                    f32::from(h).round() as u16,
                    cx,
                );
                cx.notify()
            });
        }));
    }

    /// Sizes the screen (a local one at once, a Rex one when Rex says so) and tells the session.
    pub(super) fn resize_now(&mut self, cols: u16, rows: u16, w: u16, h: u16, cx: &mut App) {
        if self.answers() == Answers::Us
            && let Err(e) = self.term.resize(cols, rows, u32::from(w), u32::from(h))
        {
            log::warn!("resize: {e:?}");
        }
        // Full or closed is a size too late: the program hears it as any other.
        if let Seat::Opening { laid, .. } = &self.seat {
            let _ = laid.try_send((cols, rows));
        }
        self.send(
            cx,
            Input::Resize {
                cols,
                rows,
                cell_w: w,
                cell_h: h,
            },
        );
    }
}
