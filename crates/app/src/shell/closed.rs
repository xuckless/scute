//! Closed tabs, and what `reopenTab` brings back: for a while (`tabs.keepClosed`) their programs run on, so the tab
//! comes back as it was; after that, or when programs don't end with their tab, its folders and splits.

use super::{Followed, Scute, Tab, session_of};
use crate::pane::{Life, TermPane};
use crate::restore::SavedTab;
use parallax::gpui::{App, Context, Entity, Task, Window};
use scute_session::{Change, Link, default_socket};
use std::time::Duration;

pub(super) enum Closed {
    /// Out of sight, its programs running until `_end`; dropping that (reopened) lets them run on.
    Held {
        tab: Tab,
        saved: SavedTab,
        _end: Task<()>,
    },
    /// A window of a session Rex keeps: Rex holds its programs, for about a minute.
    Rex(Link, SavedTab),
    /// Only what it was is left.
    Ended(SavedTab),
}

impl Closed {
    /// The panes it holds out of sight, whose programs end when it is let go.
    pub(super) fn panes(&self) -> Vec<Entity<TermPane>> {
        match self {
            Closed::Held { tab, .. } => tab.root.panes(),
            Closed::Rex(..) | Closed::Ended(_) => Vec::new(),
        }
    }
}

impl Scute {
    /// Keeps `tab`, just taken out of the row, for `reopenTab`.
    pub(super) fn put_away(&mut self, tab: Tab, saved: SavedTab, cx: &mut Context<Self>) {
        let t = &self.look.ui.tabs;
        let (ends, keep, most) = (t.end_programs, t.keep_closed, t.reopen);
        let closed = if !ends {
            Closed::Ended(saved)
        } else if keep <= 0. {
            self.end(&tab.root.panes(), cx);
            Closed::Ended(saved)
        } else if let Some((rex, close)) = self.closes(&tab, cx) {
            rex.change(&close);
            // Off the list now, so its coming back is news even when its leaving was never heard of.
            if let Change::Close(gone) = &close
                && let Some(Followed::Shown(wins)) = self.followed.get_mut(&session_of(&rex))
            {
                wins.retain(|w| w.id != *gone);
            }
            Closed::Rex(rex.link.clone(), saved)
        } else {
            for p in tab.root.panes() {
                p.update(cx, |p, cx| p.hush(cx));
            }
            let id = tab.id;
            let end = cx.spawn(async move |this, cx| {
                // A day at most: a number past what a timer holds would panic.
                cx.background_executor()
                    .timer(Duration::from_secs_f32(keep.min(86_400.)))
                    .await;
                let _ = this.update(cx, |s, cx| s.let_go(id, cx));
            });
            Closed::Held {
                tab,
                saved,
                _end: end,
            }
        };
        self.closed.push(closed);
        let over = self.closed.len().saturating_sub(most);
        for old in self.closed.drain(..over).collect::<Vec<_>>() {
            self.end(&old.panes(), cx);
        }
    }

    /// The time of the closed tab `id` is up: its programs end, and its folders and splits are left.
    fn let_go(&mut self, id: u64, cx: &mut Context<Self>) {
        let held = |c: &Closed| matches!(c, Closed::Held { tab, .. } if tab.id == id);
        if let Some(i) = self.closed.iter().position(held)
            && let Closed::Held { tab, saved, .. } = self.closed.remove(i)
        {
            self.end(&tab.root.panes(), cx);
            self.closed.insert(i, Closed::Ended(saved));
        }
    }

    /// Ends the programs in `panes`, but for one whose session was opened again meanwhile, from the sessions menu.
    pub(super) fn end(&self, panes: &[Entity<TermPane>], cx: &mut Context<Self>) {
        let shown = |p: &Entity<TermPane>, cx: &App| {
            let at = p.read(cx).at();
            at.is_some()
                && (self.tabs.iter().flat_map(|t| t.root.panes())).any(|q| q.read(cx).at() == at)
        };
        let ends = (panes.iter().filter(|p| !shown(p, cx)))
            .map(|p| p.read(cx).kill())
            .collect();
        Self::tell_ended(ends, cx);
    }

    /// The window goes. The last one's tabs are kept for the next start, so what runs in them is left (Rex's is found
    /// again, a local shell ends with the app). One closed for good ends its programs as closing its tabs would, but
    /// for a session opened whole: that one is Rex's, and lives on.
    pub(super) fn leave(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.save(window, cx);
        let kept = !self.forget(window) && self.look.ui.restore.tabs;
        let ends = !kept && self.look.ui.tabs.end_programs;
        let followed = |p: &Entity<TermPane>| {
            let p = p.read(cx);
            match p.remote() {
                Some(r) => self.followed.contains_key(&session_of(r)),
                // Still opening on a session of this machine's Rex.
                None => (p.at().zip(default_socket())).is_some_and(|((s, _), sock)| {
                    self.followed.contains_key(&(sock, s.to_owned()))
                }),
            }
        };
        let dying: Vec<_> = (self.tabs.iter().flat_map(|t| t.root.panes()))
            .filter(|p| ends && !followed(p))
            .collect();
        self.end_closed(&dying, cx);
    }

    /// What closed tabs still run ends now, with `also`. Waits a moment, as the app may go with it.
    pub(super) fn end_closed(&mut self, also: &[Entity<TermPane>], cx: &App) {
        let held = std::mem::take(&mut self.closed);
        let dying: Vec<_> = (held.iter().flat_map(Closed::panes))
            .chain(also.iter().cloned())
            .map(|p| p.read(cx).kill())
            .collect();
        for gone in dying {
            let _ = gone.recv_timeout(Duration::from_secs(1));
        }
    }

    pub(super) fn reopen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.closed.pop() {
            None => {}
            Some(Closed::Ended(saved)) => self.open_saved(&saved, window, cx),
            Some(Closed::Held { mut tab, saved, .. }) => {
                let ran_out = |p: &Entity<TermPane>, cx: &App| match p.read(cx).life {
                    Life::Exited(_) | Life::Closed(_) => true,
                    Life::Running | Life::Reconnecting(_) => false,
                };
                for p in tab.root.panes().iter().filter(|p| ran_out(p, cx)) {
                    if tab.root.remove(p.entity_id()) {
                        return self.open_saved(&saved, window, cx);
                    }
                }
                if let Some(first) = tab.root.panes().first()
                    && !tab.root.panes().contains(&tab.focused)
                {
                    tab.focused = first.clone();
                }
                self.tabs.push(tab);
                self.select(self.tabs.len() - 1, window, cx);
                // A pane that opened while it was out of sight was not heard: its server is served now.
                self.serve_rex(window, cx, None)
            }
            Some(Closed::Rex(link, saved)) => cx
                .spawn_in(window, async move |this, cx| {
                    let back = link.undo_close().await;
                    let _ = this.update_in(cx, |s, window, cx| match back {
                        Ok(back) => s.go_to_block(&link, back, window, cx),
                        // Rex let it go already.
                        Err(e) => {
                            log::info!("Rex: {e}");
                            s.open_saved(&saved, window, cx)
                        }
                    });
                })
                .detach(),
        }
    }
}
