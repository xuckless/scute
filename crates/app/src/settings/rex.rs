//! Rex's row on the shell page: how this machine's server is, and the button that starts or stops it.

use super::{Settings, pair};
use crate::controls::{Act, act};
use crate::look::hsla;
use parallax::gpui::{AnyElement, Context, IntoElement, ParentElement, Styled, div, px};
use scute_session::{Server, rex_server, start_rex, stop_rex};

/// What the pane knows of the server. Every change goes through `Rex::next`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Rex {
    #[default]
    Unread,
    Known(Server),
    Starting,
    Stopping,
    /// The last press did nothing: one that runs would not stop, one that is stopped would not start.
    Refused(Server),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Ask {
    /// The row came on show.
    Look,
    Heard(Server),
    /// Start or Stop pressed, whichever the row shows.
    Press,
    /// The press is done; how the server is now.
    Ended(Server),
    /// `rex` would not (why is logged); how the server is now.
    Refused(Server),
}

/// What a change asks for beside the new state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Job {
    Read,
    Start,
    Stop,
}

impl Rex {
    pub(super) fn next(self, ask: Ask) -> (Rex, Option<Job>) {
        use Rex::{Known, Refused, Starting, Stopping, Unread};
        match (self, ask) {
            (now @ (Unread | Known(_) | Refused(_)), Ask::Look) => (now, Some(Job::Read)),
            (Unread | Known(_) | Refused(_), Ask::Heard(server)) => (Known(server), None),
            (Known(Server::Running { .. }) | Refused(Server::Running { .. }), Ask::Press) => {
                (Stopping, Some(Job::Stop))
            }
            (Known(Server::Stopped) | Refused(Server::Stopped), Ask::Press) => {
                (Starting, Some(Job::Start))
            }
            (now @ (Unread | Known(Server::Missing) | Refused(Server::Missing)), Ask::Press) => {
                (now, None)
            }
            (now @ (Unread | Known(_) | Refused(_)), Ask::Ended(_) | Ask::Refused(_)) => {
                (now, None)
            }
            // A read begun before the press says nothing about after it.
            (now @ (Starting | Stopping), Ask::Look | Ask::Heard(_) | Ask::Press) => (now, None),
            (Starting | Stopping, Ask::Ended(server)) => (Known(server), None),
            // Refused, but it stands as asked all the same.
            (Starting, Ask::Refused(server @ Server::Running { .. }))
            | (Stopping, Ask::Refused(server @ Server::Stopped)) => (Known(server), None),
            (Starting, Ask::Refused(server @ (Server::Stopped | Server::Missing)))
            | (Stopping, Ask::Refused(server @ (Server::Running { .. } | Server::Missing))) => {
                (Refused(server), None)
            }
        }
    }
}

impl Settings {
    pub(super) fn rex_go(&mut self, ask: Ask, cx: &mut Context<Self>) {
        let (rex, job) = self.rex.next(ask);
        self.rex = rex;
        cx.notify();
        // Pairing is asked about only where a server runs: a question alone would start one.
        match self.rex {
            Rex::Known(Server::Running { .. }) => self.pairs_look(cx),
            Rex::Known(Server::Stopped | Server::Missing) => self.pair_go(pair::Ask::Unheard, cx),
            Rex::Unread | Rex::Starting | Rex::Stopping | Rex::Refused(_) => {}
        }
        let Some(job) = job else { return };
        cx.spawn(async move |this, cx| {
            let answer = cx.background_executor().spawn(async move {
                let done = match job {
                    Job::Read => return Ask::Heard(rex_server()),
                    Job::Start => start_rex(),
                    Job::Stop => stop_rex(),
                };
                match done {
                    Ok(()) => Ask::Ended(rex_server()),
                    Err(e) => {
                        log::warn!("rex server, {job:?}: {e}");
                        Ask::Refused(rex_server())
                    }
                }
            });
            let answer = answer.await;
            let _ = this.update(cx, |s, cx| s.rex_go(answer, cx));
        })
        .detach();
    }

    /// What Rex's row says once Rex is here: a dot, how the server is, and Start or Stop. None until heard.
    pub(super) fn rex_server(&self, cx: &mut Context<Self>) -> Option<Vec<AnyElement>> {
        let (look, words) = (&self.look, &self.meta.words);
        let r = &look.roles;
        let (state, colour, press) = match self.rex {
            Rex::Unread | Rex::Known(Server::Missing) | Rex::Refused(Server::Missing) => {
                return None;
            }
            Rex::Known(Server::Stopped) => (words.stopped.clone(), r.ink3, Some(&words.start)),
            Rex::Refused(Server::Stopped) => (words.unstarted.clone(), r.red, Some(&words.start)),
            Rex::Known(Server::Running { sessions: 1 }) => {
                (words.session.clone(), r.green, Some(&words.stop))
            }
            Rex::Known(Server::Running { sessions }) => {
                let said = words.running.replace("{}", &sessions.to_string());
                (said, r.green, Some(&words.stop))
            }
            Rex::Starting => (words.starting.clone(), r.ink3, None),
            Rex::Stopping => (words.stopping.clone(), r.ink3, None),
            Rex::Refused(Server::Running { .. }) => {
                (words.unstopped.clone(), r.red, Some(&words.stop))
            }
        };
        let button = press.map(|label| {
            let press = cx.listener(|s, _, _, cx| s.rex_go(Ask::Press, cx));
            let label = (None, label.clone());
            act("rex-switch", look, label, Act::Plain, press).into_any_element()
        });
        let dot = px(look.ui.tabs.dot);
        let dot = div()
            .flex_none()
            .size(dot)
            .rounded(dot / 2.)
            .bg(hsla(colour));
        let said = [
            dot.into_any_element(),
            div().flex_none().child(state).into_any_element(),
        ];
        Some(said.into_iter().chain(button).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_state_and_ask() {
        use Rex::{Known, Refused, Starting, Stopping, Unread};
        use Server::{Missing, Running, Stopped};
        let on = Running { sessions: 2 };
        let (read, start, stop) = (Some(Job::Read), Some(Job::Start), Some(Job::Stop));
        for (now, ask, want) in [
            (Unread, Ask::Look, (Unread, read)),
            (Unread, Ask::Heard(on), (Known(on), None)),
            (Unread, Ask::Press, (Unread, None)),
            (Unread, Ask::Ended(on), (Unread, None)),
            (Known(on), Ask::Look, (Known(on), read)),
            (Known(on), Ask::Heard(Stopped), (Known(Stopped), None)),
            (Known(on), Ask::Press, (Stopping, stop)),
            (Known(Stopped), Ask::Press, (Starting, start)),
            (Known(Missing), Ask::Press, (Known(Missing), None)),
            (Starting, Ask::Look, (Starting, None)),
            (Starting, Ask::Heard(Stopped), (Starting, None)),
            (Starting, Ask::Press, (Starting, None)),
            (Starting, Ask::Ended(on), (Known(on), None)),
            (Starting, Ask::Refused(Stopped), (Refused(Stopped), None)),
            (Starting, Ask::Refused(on), (Known(on), None)),
            (Known(on), Ask::Ended(Stopped), (Known(on), None)),
            (Stopping, Ask::Look, (Stopping, None)),
            (Stopping, Ask::Heard(on), (Stopping, None)),
            (Stopping, Ask::Press, (Stopping, None)),
            (Stopping, Ask::Ended(Stopped), (Known(Stopped), None)),
            (Stopping, Ask::Refused(on), (Refused(on), None)),
            (Stopping, Ask::Refused(Stopped), (Known(Stopped), None)),
            (Refused(on), Ask::Look, (Refused(on), read)),
            (Refused(on), Ask::Heard(Stopped), (Known(Stopped), None)),
            (Refused(on), Ask::Press, (Stopping, stop)),
            (Refused(Stopped), Ask::Press, (Starting, start)),
            (Refused(on), Ask::Ended(Stopped), (Refused(on), None)),
            (Known(on), Ask::Refused(Stopped), (Known(on), None)),
            (Unread, Ask::Refused(on), (Unread, None)),
        ] {
            assert_eq!(now.next(ask), want, "{now:?} {ask:?}");
        }
    }
}
