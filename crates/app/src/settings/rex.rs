//! Rex's row on the shell page: how this machine's server is, and the button that stops it.

use super::Settings;
use crate::controls::{self, Act, act};
use crate::look::hsla;
use parallax::gpui::{
    AnyElement, Context, IntoElement, ParentElement, SharedString, Styled, div, px,
};
use scute_session::{Server, rex_server, stop_rex};

/// What the pane knows of the server. Every change goes through `Rex::next`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Rex {
    #[default]
    Unread,
    Known(Server),
    Stopping,
    /// Stop was refused; how the server is.
    Refused(Server),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Ask {
    /// The row came on show.
    Look,
    Heard(Server),
    /// Stop pressed.
    Press,
    /// The stop is over; how the server is now.
    Ended(Server),
    /// `rex` would not stop it (why is logged); how the server is now.
    Refused(Server),
}

/// What a change asks for beside the new state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Job {
    Read,
    Stop,
}

impl Rex {
    pub(super) fn next(self, ask: Ask) -> (Rex, Option<Job>) {
        use Rex::{Known, Refused, Stopping, Unread};
        match (self, ask) {
            (now @ (Unread | Known(_) | Refused(_)), Ask::Look) => (now, Some(Job::Read)),
            (Unread | Known(_) | Refused(_), Ask::Heard(server)) => (Known(server), None),
            (Known(Server::Running { .. }) | Refused(Server::Running { .. }), Ask::Press) => {
                (Stopping, Some(Job::Stop))
            }
            (
                now @ (Unread
                | Known(Server::Missing | Server::Stopped)
                | Refused(Server::Missing | Server::Stopped)),
                Ask::Press,
            ) => (now, None),
            (now @ (Unread | Known(_) | Refused(_)), Ask::Ended(_) | Ask::Refused(_)) => {
                (now, None)
            }
            // A read begun before the stop says nothing about after it.
            (Stopping, Ask::Look | Ask::Heard(_) | Ask::Press) => (Stopping, None),
            (Stopping, Ask::Ended(server)) => (Known(server), None),
            (Stopping, Ask::Refused(server)) => (Refused(server), None),
        }
    }
}

impl Settings {
    pub(super) fn rex_go(&mut self, ask: Ask, cx: &mut Context<Self>) {
        let (rex, job) = self.rex.next(ask);
        self.rex = rex;
        cx.notify();
        let Some(job) = job else { return };
        cx.spawn(async move |this, cx| {
            let answer = cx.background_executor().spawn(async move {
                match job {
                    Job::Read => Ask::Heard(rex_server()),
                    Job::Stop => match stop_rex() {
                        Ok(()) => Ask::Ended(rex_server()),
                        Err(e) => {
                            log::warn!("rex server stop: {e}");
                            Ask::Refused(rex_server())
                        }
                    },
                }
            });
            let answer = answer.await;
            let _ = this.update(cx, |s, cx| s.rex_go(answer, cx));
        })
        .detach();
    }

    /// Rex, a dot, how it is, and Stop while it runs.
    pub(super) fn rex_row(&self, cx: &mut Context<Self>) -> AnyElement {
        let (look, ui, words) = (&self.look, self.row_ui(), &self.meta.words);
        let r = &look.roles;
        let (state, colour, running) = match self.rex {
            Rex::Unread => (String::new(), r.ink3, false),
            Rex::Known(Server::Missing) => (words.absent.clone(), r.ink3, false),
            Rex::Known(Server::Stopped) => (words.stopped.clone(), r.ink3, false),
            Rex::Known(Server::Running { sessions: 1 }) => (words.session.clone(), r.green, true),
            Rex::Known(Server::Running { sessions }) => {
                let said = words.running.replace("{}", &sessions.to_string());
                (said, r.green, true)
            }
            Rex::Stopping => (words.stopping.clone(), r.ink3, false),
            Rex::Refused(Server::Running { .. }) => (words.unstopped.clone(), r.red, true),
            Rex::Refused(Server::Missing) => (words.absent.clone(), r.ink3, false),
            Rex::Refused(Server::Stopped) => (words.stopped.clone(), r.ink3, false),
        };
        let stop = running.then(|| {
            let press = cx.listener(|s, _, _, cx| s.rex_go(Ask::Press, cx));
            let label = (None, words.stop.clone());
            act("rex-stop", look, label, Act::Plain, press)
        });
        let dot = px(look.ui.tabs.dot);
        controls::line(SharedString::from("rex-row"), look, &ui)
            .child(
                div()
                    .flex_none()
                    .w(look.g(ui.name))
                    .child(words.rex.clone()),
            )
            .child(
                div()
                    .flex_none()
                    .size(dot)
                    .rounded(dot / 2.)
                    .bg(hsla(colour)),
            )
            .child(div().flex_none().child(state))
            .children(stop)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_state_and_ask() {
        use Rex::{Known, Refused, Stopping, Unread};
        use Server::{Running, Stopped};
        let on = Running { sessions: 2 };
        let (read, stop) = (Some(Job::Read), Some(Job::Stop));
        for (now, ask, want) in [
            (Unread, Ask::Look, (Unread, read)),
            (Unread, Ask::Heard(on), (Known(on), None)),
            (Unread, Ask::Press, (Unread, None)),
            (Unread, Ask::Ended(on), (Unread, None)),
            (Known(on), Ask::Look, (Known(on), read)),
            (Known(on), Ask::Heard(Stopped), (Known(Stopped), None)),
            (Known(on), Ask::Press, (Stopping, stop)),
            (Known(Stopped), Ask::Press, (Known(Stopped), None)),
            (Known(on), Ask::Ended(Stopped), (Known(on), None)),
            (Stopping, Ask::Look, (Stopping, None)),
            (Stopping, Ask::Heard(on), (Stopping, None)),
            (Stopping, Ask::Press, (Stopping, None)),
            (Stopping, Ask::Ended(Stopped), (Known(Stopped), None)),
            (Stopping, Ask::Refused(on), (Refused(on), None)),
            (Refused(on), Ask::Look, (Refused(on), read)),
            (Refused(on), Ask::Heard(Stopped), (Known(Stopped), None)),
            (Refused(on), Ask::Press, (Stopping, stop)),
            (Refused(Stopped), Ask::Press, (Refused(Stopped), None)),
            (Refused(on), Ask::Ended(Stopped), (Refused(on), None)),
            (Known(on), Ask::Refused(Stopped), (Known(on), None)),
            (Unread, Ask::Refused(on), (Unread, None)),
        ] {
            assert_eq!(now.next(ask), want, "{now:?} {ask:?}");
        }
    }
}
