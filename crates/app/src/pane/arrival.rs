//! A program on its way: opened on a thread of its own, taken by its pane, or ended before it got there. One value
//! that all three tell what happened to, so ending it never races the pane for it.

use scute_session::{Killed, Pane};
use std::sync::mpsc::Sender;
use std::sync::{Mutex, PoisonError};

/// Where the program is. Every (state, told) pair is an arm of `next`.
pub enum Arrival {
    /// Still being opened.
    Coming,
    /// Open, and the pane has not taken it yet.
    Here(Pane),
    /// Ended on its way: whoever asked is told once it is gone.
    Doomed(Vec<Sender<Killed>>),
    /// Taken, ended, or it never opened.
    Over,
}

pub enum Told {
    /// The opening ended: its program, or none when it failed.
    Came(Option<Pane>),
    /// End it, and say here when it is gone.
    End(Sender<Killed>),
    /// The pane takes it.
    Claim,
}

/// What a step leaves to do, once the lock is let go.
enum Then {
    Nothing,
    Give(Pane),
    End(Option<Pane>, Vec<Sender<Killed>>),
}

impl Arrival {
    fn next(self, told: Told) -> (Arrival, Then) {
        use Arrival::{Coming, Doomed, Here, Over};
        match (self, told) {
            (Coming, Told::Came(Some(pane))) => (Here(pane), Then::Nothing),
            (Coming, Told::Came(None)) => (Over, Then::Nothing),
            (Coming, Told::End(done)) => (Doomed(vec![done]), Then::Nothing),
            (Coming, Told::Claim) => (Coming, Then::Nothing),

            // It comes once: a second would be dropped, which ends a local one.
            (Here(pane), Told::Came(_)) => (Here(pane), Then::Nothing),
            (Here(pane), Told::End(done)) => (Over, Then::End(Some(pane), vec![done])),
            (Here(pane), Told::Claim) => (Over, Then::Give(pane)),

            (Doomed(waiting), Told::Came(pane)) => (Over, Then::End(pane, waiting)),
            (Doomed(mut waiting), Told::End(done)) => {
                waiting.push(done);
                (Doomed(waiting), Then::Nothing)
            }
            (Doomed(waiting), Told::Claim) => (Doomed(waiting), Then::Nothing),

            (Over, Told::Came(_) | Told::Claim) => (Over, Then::Nothing),
            (Over, Told::End(done)) => (Over, Then::End(None, vec![done])),
        }
    }

    /// Steps the shared value and does what that leaves to do; gives the program to a claim that gets one.
    pub fn tell(at: &Mutex<Arrival>, told: Told) -> Option<Pane> {
        let then = {
            let mut at = at.lock().unwrap_or_else(PoisonError::into_inner);
            let (next, then) = std::mem::replace(&mut *at, Arrival::Over).next(told);
            *at = next;
            then
        };
        match then {
            Then::Nothing => None,
            Then::Give(pane) => Some(pane),
            Then::End(pane, waiting) => {
                // On a thread of its own: whoever asked may be waiting on the window's thread.
                std::thread::spawn(move || {
                    let killed = pane.and_then(|p| p.kill().recv().ok());
                    let killed = killed.unwrap_or(Killed::AlreadyGone);
                    for done in waiting {
                        let _ = done.send(killed.clone());
                    }
                });
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Arrival, Then, Told};
    use scute_session::{Answers, Pane};

    fn pane() -> Pane {
        Pane {
            input: async_channel::unbounded().0,
            output: async_channel::unbounded().1,
            answers: Answers::Us,
            place: String::new(),
            remote: None,
            pid: None,
        }
    }

    #[test]
    fn a_program_arrives_by_its_table() {
        let done = || std::sync::mpsc::channel().0;
        let state = |name: &str| match name {
            "coming" => Arrival::Coming,
            "here" => Arrival::Here(pane()),
            "doomed" => Arrival::Doomed(vec![done()]),
            _ => Arrival::Over,
        };
        let told = |name: &str| match name {
            "came" => Told::Came(Some(pane())),
            "failed" => Told::Came(None),
            "end" => Told::End(done()),
            _ => Told::Claim,
        };
        // state, told, next state, what is left to do
        let rows: &[(&str, &str, &str, &str)] = &[
            ("coming", "came", "here", "nothing"),
            ("coming", "failed", "over", "nothing"),
            ("coming", "end", "doomed 1", "nothing"),
            ("coming", "claim", "coming", "nothing"),
            ("here", "came", "here", "nothing"),
            ("here", "failed", "here", "nothing"),
            ("here", "end", "over", "end it, tell 1"),
            ("here", "claim", "over", "give"),
            ("doomed", "came", "over", "end it, tell 1"),
            ("doomed", "failed", "over", "tell 1"),
            ("doomed", "end", "doomed 2", "nothing"),
            ("doomed", "claim", "doomed 1", "nothing"),
            ("over", "came", "over", "nothing"),
            ("over", "failed", "over", "nothing"),
            ("over", "end", "over", "tell 1"),
            ("over", "claim", "over", "nothing"),
        ];
        for (from, word, to, left) in rows {
            let (next, then) = state(from).next(told(word));
            let next = match next {
                Arrival::Coming => "coming".to_owned(),
                Arrival::Here(_) => "here".to_owned(),
                Arrival::Doomed(w) => format!("doomed {}", w.len()),
                Arrival::Over => "over".to_owned(),
            };
            let then = match then {
                Then::Nothing => "nothing".to_owned(),
                Then::Give(_) => "give".to_owned(),
                Then::End(Some(_), w) => format!("end it, tell {}", w.len()),
                Then::End(None, w) => format!("tell {}", w.len()),
            };
            assert_eq!(
                (next.as_str(), then.as_str()),
                (*to, *left),
                "{from} + {word}"
            );
        }
    }
}
