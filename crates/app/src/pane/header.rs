//! The colour the header wears, following a full-screen program's top row.

use super::*;

/// How much of the top row (%) a colour must cover for the header to take it, and to keep it once worn.
pub(super) const TAKES: u32 = 60;

pub(super) const KEEPS: u32 = 40;

/// How many times `pane.headerSettleMs` the top row must have rested for its next change to count as a new look, not
/// as one more turn of a row that keeps changing.
pub(super) const CALM: u32 = 8;

/// The colour of a top row `cols` wide that the header follows, given how many columns each covers and what it wears.
pub(super) fn leading(
    cover: &[(scute_vt::Rgb, u16)],
    cols: u16,
    worn: Option<scute_vt::Rgb>,
) -> Option<scute_vt::Rgb> {
    let over = |share: u32| move |n: u16| u32::from(n) * 100 >= share * u32::from(cols);
    let (takes, keeps) = (over(TAKES), over(KEEPS));
    (cover.iter().find(|(_, n)| takes(*n)))
        .or_else(|| cover.iter().find(|(c, n)| Some(*c) == worn && keeps(*n)))
        .map(|(c, _)| *c)
}

/// The colour the header wears: `None` is the terminal's own ground. Only a program that holds the whole screen dresses
/// it; the shell's output scrolling by is text, whatever its colours. Every pair of state and event is a row of
/// `next`: a new behaviour is a new state or event there (and rows in the test's table).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Header {
    /// The terminal's own ground: the shell has the screen, or a program that hasn't painted its top row yet.
    Own,
    /// A program's top row, that way since `since`.
    Settled {
        worn: Option<scute_vt::Rgb>,
        since: Instant,
    },
    /// The top row turned `to` at `since`; `worn` stays until that has held for `hold`.
    Changing {
        worn: Option<scute_vt::Rgb>,
        to: Option<scute_vt::Rgb>,
        since: Instant,
        hold: Duration,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum HeaderEvent {
    /// A new frame of the main screen.
    Shell,
    /// A new frame of a full-screen program, with this top row.
    Program(Option<scute_vt::Rgb>),
    /// A draw with no new frame: time passed.
    Tick,
}

impl Header {
    /// What the header wears now.
    pub(super) fn worn(self) -> Option<scute_vt::Rgb> {
        match self {
            Header::Own => None,
            Header::Settled { worn, .. } | Header::Changing { worn, .. } => worn,
        }
    }

    pub(super) fn next(self, ev: HeaderEvent, now: Instant, settle: Duration) -> Header {
        use HeaderEvent::{Program, Shell, Tick};
        let turn = |worn, to, hold: Duration| match hold.is_zero() {
            true => Header::Settled {
                worn: to,
                since: now,
            },
            false => Header::Changing {
                worn,
                to,
                since: now,
                hold,
            },
        };
        match (self, ev) {
            // The program left (or never came): its colours go with it.
            (Header::Own | Header::Settled { .. } | Header::Changing { .. }, Shell) => Header::Own,
            (Header::Own, Program(None) | Tick) => Header::Own,
            (Header::Own, Program(to)) => turn(None, to, settle),
            (Header::Settled { .. }, Tick) => self,
            (Header::Settled { worn, .. }, Program(to)) if to == worn => self,
            // A row that keeps changing must hold for longer: the header rests while it blinks.
            (Header::Settled { worn, since }, Program(to)) => {
                let calm = settle * CALM;
                match now.duration_since(since) >= calm {
                    true => turn(worn, to, settle),
                    false => turn(worn, to, calm),
                }
            }
            // Back to what shows before it held: the blink that never was.
            (Header::Changing { worn, .. }, Program(to)) if to == worn => {
                Header::Settled { worn, since: now }
            }
            // Something else again: it starts holding from now.
            (Header::Changing { worn, to, hold, .. }, Program(top)) if top != to => {
                turn(worn, top, hold)
            }
            (
                Header::Changing {
                    to, since, hold, ..
                },
                Program(_) | Tick,
            ) => match now.duration_since(since) >= hold {
                true => Header::Settled { worn: to, since },
                false => self,
            },
        }
    }
}

impl TermPane {
    /// The colour the header wears (`Header`) and how solid it is: a program's own, solid as its cells are, else the
    /// terminal's ground, as see-through as the grid paints it (`pane.opacity`).
    pub fn header_ground(&self) -> (Rgb, f32) {
        let own = self
            .frame
            .as_ref()
            .map_or(to_vt(self.look.roles.ground), |f| f.bg);
        let (c, solid) = match self.header.worn() {
            Some(c) => (c, 1.),
            None => (own, self.look.ui.pane.opacity),
        };
        (Rgb([c.0, c.1, c.2]), solid)
    }

    /// The colour a full-screen program paints its top row in, none where that is mostly the terminal's own ground:
    /// the one over `TAKES` of the row, or the one the header wears while it keeps `KEEPS`. So two colours near half
    /// each never pass the header back and forth.
    pub(super) fn top_ground(&self) -> Option<scute_vt::Rgb> {
        let frame = self.frame.as_ref()?;
        let mut cover: Vec<(scute_vt::Rgb, u16)> = Vec::new();
        for run in frame.rows.first()? {
            let bg = match run.look.inverse {
                true => Some(run.look.fg.unwrap_or(frame.fg)),
                false => run.look.bg,
            };
            let Some(bg) = bg else { continue };
            match cover.iter_mut().find(|(c, _)| *c == bg) {
                Some((_, n)) => *n += run.cols,
                None => cover.push((bg, run.cols)),
            }
        }
        leading(&cover, frame.cols, self.header.worn())
    }

    /// Takes the terminal's newest frame and moves the header on with it. The window calls this before it draws the
    /// pane's header, so header and grid show the same frame: a header moved on by the pane's own draw came a draw
    /// late, and GPUI drops a `notify` made while it draws, so "a draw late" was whenever something else drew next.
    pub fn catch_up(&mut self, cx: &mut Context<Self>) {
        let now = Instant::now();
        let ev = match self.term.frame() {
            Ok(Some(f)) => {
                let alternate = f.alternate;
                self.frame = Some(Rc::new(f));
                match alternate {
                    true => HeaderEvent::Program(self.top_ground()),
                    false => HeaderEvent::Shell,
                }
            }
            Ok(None) => HeaderEvent::Tick,
            Err(e) => {
                log::warn!("frame: {e:?}");
                HeaderEvent::Tick
            }
        };
        let settle = Duration::from_millis(self.look.ui.pane.header_settle_ms);
        self.header = self.header.next(ev, now, settle);
        // A change that starts holding now is looked at again when it would have held.
        if let Header::Changing { since, hold, .. } = self.header
            && since == now
        {
            self._hold = Some(cx.spawn(async move |me, cx| {
                cx.background_executor().timer(hold).await;
                let _ = me.update(cx, |_, cx| cx.notify());
            }));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The header takes a colour that leads clearly and keeps it until it clearly doesn't: a near tie never flips it.
    #[test]
    fn the_header_follows_the_colour_that_leads() {
        let (red, blue) = (scute_vt::Rgb(160, 40, 40), scute_vt::Rgb(30, 60, 150));
        // (red's columns, blue's columns of 100, worn, what leads).
        let rows = [
            (0, 0, None, None),
            (0, 0, Some(red), None),
            (100, 0, None, Some(red)),
            (60, 40, None, Some(red)),
            (59, 41, None, None),
            (52, 48, Some(red), Some(red)),
            (48, 52, Some(red), Some(red)),
            (48, 52, Some(blue), Some(blue)),
            (40, 59, Some(red), Some(red)),
            (39, 59, Some(red), None),
            (40, 60, Some(red), Some(blue)),
        ];
        for (r, b, worn, want) in rows {
            assert_eq!(
                leading(&[(red, r), (blue, b)], 100, worn),
                want,
                "{r} {b} {worn:?}"
            );
        }
    }

    /// The header follows a full-screen program's top row once a colour holds, and rests while the row keeps changing.
    #[test]
    fn every_header_state_meets_every_event() {
        use HeaderEvent::{Program, Shell, Tick};
        let settle = Duration::from_millis(150);
        let calm = settle * CALM;
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let colour = |r| Some(scute_vt::Rgb(r, 40, 40));
        let (green, grey, blue) = (colour(1), colour(2), colour(3));
        let settled = |worn, ms| Header::Settled {
            worn,
            since: at(ms),
        };
        let changing = |worn, to, ms, hold| Header::Changing {
            worn,
            to,
            since: at(ms),
            hold,
        };
        let own = Header::Own;
        // (what, from, event, at ms, to).
        let rows = [
            ("a shell stays bare", own, Shell, 50, own),
            ("time passes over a shell", own, Tick, 50, own),
            (
                "a program that painted nothing yet",
                own,
                Program(None),
                50,
                own,
            ),
            (
                "a program paints",
                own,
                Program(green),
                50,
                changing(None, green, 50, settle),
            ),
            ("the program left", settled(green, 0), Shell, 50, own),
            (
                "time passes",
                settled(green, 0),
                Tick,
                5000,
                settled(green, 0),
            ),
            (
                "the same again",
                settled(green, 0),
                Program(green),
                50,
                settled(green, 0),
            ),
            (
                "a new look after rest",
                settled(green, 0),
                Program(grey),
                1200,
                changing(green, grey, 1200, settle),
            ),
            (
                "another change too soon",
                settled(green, 0),
                Program(grey),
                1199,
                changing(green, grey, 1199, calm),
            ),
            (
                "its row cleared too soon",
                settled(green, 0),
                Program(None),
                400,
                changing(green, None, 400, calm),
            ),
            (
                "the program left mid-change",
                changing(green, grey, 0, settle),
                Shell,
                50,
                own,
            ),
            (
                "back before it held",
                changing(green, grey, 0, settle),
                Program(green),
                50,
                settled(green, 50),
            ),
            (
                "a third colour",
                changing(green, grey, 0, settle),
                Program(blue),
                50,
                changing(green, blue, 50, settle),
            ),
            (
                "a third colour, restless",
                changing(green, grey, 0, calm),
                Program(blue),
                50,
                changing(green, blue, 50, calm),
            ),
            (
                "holding",
                changing(green, grey, 0, settle),
                Program(grey),
                149,
                changing(green, grey, 0, settle),
            ),
            (
                "held",
                changing(green, grey, 0, settle),
                Program(grey),
                150,
                settled(grey, 0),
            ),
            (
                "holding, no new frame",
                changing(green, grey, 0, settle),
                Tick,
                149,
                changing(green, grey, 0, settle),
            ),
            (
                "held, no new frame",
                changing(green, grey, 0, settle),
                Tick,
                150,
                settled(grey, 0),
            ),
            (
                "restless, not held yet",
                changing(green, grey, 0, calm),
                Tick,
                150,
                changing(green, grey, 0, calm),
            ),
        ];
        for (what, from, ev, ms, want) in rows {
            assert_eq!(from.next(ev, at(ms), settle), want, "{what}");
        }
        // `headerSettleMs` 0: every change shows at once.
        for from in [own, settled(green, 0)] {
            assert_eq!(
                from.next(Program(grey), at(50), Duration::ZERO),
                settled(grey, 50)
            );
        }
    }
}
