//! A Rex session opened whole is Rex's to keep: what a person changes in it here (its sizes, places, names, focus and
//! zoom) shows at once and is told to Rex, so it is the same wherever the session is open, and after a restart.

use super::{Axis, End, Followed, Scute, Split, Tab, on_block, session_of};
use crate::pane::TermPane;
use parallax::gpui::{App, Entity, EntityId};
use scute_session::{Change, Remote, Window as RexWindow, default_socket};
use std::collections::HashMap;

/// The Rex block a pane is on.
fn block(pane: &Entity<TermPane>, cx: &App) -> Option<String> {
    pane.read(cx).at().map(|(_, block)| block.to_owned())
}

impl Split {
    /// Where each block stands when the whole is at `at` ([x, y, w, h]), gaps aside.
    fn places(&self, at: [f32; 4], cx: &App) -> HashMap<String, [f32; 4]> {
        match self {
            Split::Pane(p) => block(p, cx).map(|b| (b, at)).into_iter().collect(),
            Split::Run(axis, kids) => {
                let i = match axis {
                    Axis::Across => 0,
                    Axis::Down => 1,
                };
                let total: f32 = kids.iter().map(|(w, _)| w).sum();
                let mut from = at[i];
                (kids.iter())
                    .flat_map(|(w, kid)| {
                        let mut here = at;
                        (here[i], here[i + 2]) = (from, at[i + 2] * w / total);
                        from += here[i + 2];
                        kid.places(here, cx)
                    })
                    .collect()
            }
        }
    }
}

impl Scute {
    /// The Rex window a tab shows, when its session is opened whole, and the way to change it.
    fn kept(&self, t: &Tab, cx: &App) -> Option<(Remote, &RexWindow)> {
        let r = t.focused.read(cx).remote()?.clone();
        let of = |w: &&RexWindow| {
            (w.layout.as_ref()).is_some_and(|l| l.blocks().contains(&r.at.block.as_str()))
        };
        let w = match self.followed.get(&session_of(&r))? {
            Followed::Asked(_) => None,
            Followed::Shown(wins) => wins.iter().find(of),
        }?;
        Some((r, w))
    }

    /// The session `t` is in, when it is opened whole on this machine's Rex: what the next start follows again.
    pub(super) fn whole(&self, t: &Tab, cx: &App) -> Option<String> {
        let (session, _) = on_block(&t.focused, cx)?;
        let key = (default_socket()?, session);
        self.followed.contains_key(&key).then_some(key.1)
    }

    /// Tells Rex of a change to tab `i`: `change` makes it from the tab and its Rex window.
    fn keep(&self, i: usize, cx: &App, change: impl FnOnce(&Tab, &RexWindow) -> Option<Change>) {
        if let Some(t) = self.tabs.get(i)
            && let Some((rex, w)) = self.kept(t, cx)
            && let Some(change) = change(t, w)
        {
            rex.change(&change)
        }
    }

    /// The active tab and its focused pane: the session's active window, and the block typed at there.
    pub(super) fn keep_focus(&self, cx: &App) {
        self.keep(self.active, cx, |t, _| {
            block(&t.focused, cx).map(Change::Focus)
        })
    }

    pub(super) fn keep_zoom(&self, cx: &App) {
        self.keep(self.active, cx, |t, _| {
            let block = block(&t.focused, cx)?;
            Some(Change::Zoom {
                block,
                on: t.zoomed,
            })
        })
    }

    pub(super) fn keep_name(&self, i: usize, cx: &App) {
        self.keep(i, cx, |t, w| {
            Some(Change::Name {
                window: w.id.clone(),
                name: t.name.clone(),
            })
        })
    }

    /// The window of the first tab after `i` in the session `i` is in.
    pub(super) fn window_after(&self, i: usize, cx: &App) -> Option<String> {
        let (rex, _) = self.kept(self.tabs.get(i)?, cx)?;
        (self.tabs.iter().skip(i + 1))
            .filter_map(|t| self.kept(t, cx))
            .find(|(r, _)| r.at.session == rex.at.session)
            .map(|(_, w)| w.id.clone())
    }

    /// Tab `i` has a new place in the row: its window goes before the next tab's of the same session.
    pub(super) fn keep_order(&self, i: usize, cx: &App) {
        self.keep(i, cx, |_, w| {
            Some(Change::Order {
                window: w.id.clone(),
                before: self.window_after(i, cx),
            })
        })
    }

    /// The sizes of the active tab's splits.
    pub(super) fn keep_sizes(&self, cx: &App) {
        if let Some(t) = self.tabs.get(self.active)
            && let Some((rex, w)) = self.kept(t, cx)
            && let Some(layout) = &w.layout
        {
            for border in layout.shares(&t.root.places([0., 0., 1., 1.], cx)) {
                rex.change(&border)
            }
        }
    }

    /// What dropping tab `from` beside `anchor` in the active tab is to Rex: a move of its block, when it has one alone
    /// and both are in the same session.
    pub(super) fn beside(
        &self,
        from: usize,
        anchor: EntityId,
        (axis, end): (Axis, End),
        cx: &App,
    ) -> Option<(Remote, Change)> {
        let (tab, into) = (self.tabs.get(from)?, self.tabs.get(self.active)?);
        let ((rex, _), (other, _)) = (self.kept(tab, cx)?, self.kept(into, cx)?);
        let alone = matches!(tab.root, Split::Pane(_)) && rex.at.session == other.at.session;
        let anchor = (into.root.panes().into_iter()).find(|p| p.entity_id() == anchor)?;
        let change = Change::Beside {
            block: rex.at.block.clone(),
            anchor: block(&anchor, cx)?,
            across: axis == Axis::Across,
            after: end == End::After,
        };
        alone.then_some((rex, change))
    }

    /// What closing `gone`, just taken out of the row, is to Rex, when a tab of the same session stays to show it come
    /// back (`follow`).
    pub(super) fn closes(&self, gone: &Tab, cx: &App) -> Option<(Remote, Change)> {
        let (rex, w) = self.kept(gone, cx)?;
        let stays = (self.tabs.iter().filter_map(|t| self.kept(t, cx)))
            .any(|(r, _)| r.at.session == rex.at.session);
        stays.then(|| (rex, Change::Close(w.id.clone())))
    }

    /// Two panes of the active tab traded places.
    pub(super) fn keep_swap(&self, a: &Entity<TermPane>, b: &Entity<TermPane>, cx: &App) {
        self.keep(self.active, cx, |_, _| {
            Some(Change::Swap(block(a, cx)?, block(b, cx)?))
        })
    }
}
