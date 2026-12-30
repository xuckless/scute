//! Links under the pointer: found, underlined and followed.

use super::*;

/// A link under the pointer: its viewport row, first and last column, and where it goes.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Link {
    pub(super) row: u16,
    pub(super) from: u16,
    pub(super) to: u16,
    pub(super) to_url: String,
}

/// A file an editor can show: no NUL in its first bytes.
pub(super) fn is_text(path: &std::path::Path) -> bool {
    let mut head = [0; 1024];
    std::fs::File::open(path)
        .and_then(|mut f| std::io::Read::read(&mut f, &mut head))
        .is_ok_and(|n| !head[..n].contains(&0))
}

/// What each link action does with its link. Open: as trust's `follow_links` allows. Copy: whole, or the path without
/// its `:line:col`. Show here: types `scee <path>` at the prompt, for the person to run.
pub(super) type LinkAct = fn(&mut TermPane, String, &mut Context<TermPane>);

pub(super) const LINK_ACTIONS: &[(&str, LinkAct)] = &[
    ("openLink", |p, to, cx| p.go(&to, cx)),
    ("copyLink", |_, to, cx| {
        crate::toast::copy(cx, ClipboardItem::new_string(to))
    }),
    ("copyPath", |_, to, cx| {
        crate::toast::copy(
            cx,
            ClipboardItem::new_string(path_and_place(&to).0.to_owned()),
        )
    }),
    ("showHere", |p, to, cx| {
        let line = format!("scee {}", path_and_place(&to).0);
        p.paste_text(Some(line), false, true, cx)
    }),
];

impl TermPane {
    /// The link an action is about: the one under the pointer.
    pub(super) fn link_here(&self) -> Option<String> {
        match &self.mouse {
            Mouse::Idle(Some(link)) => Some(link.to_url.clone()),
            Mouse::Idle(None) | Mouse::Pressed(_) | Mouse::Bar => None,
        }
    }

    /// One of `LINK_ACTIONS` by name, on `to` (the menu's link) or else on the link under the pointer.
    pub fn link_act(&mut self, action: &str, to: Option<String>, cx: &mut Context<Self>) {
        let (Some(to), Some((_, act))) = (
            to.or_else(|| self.link_here()),
            LINK_ACTIONS.iter().find(|(n, _)| *n == action),
        ) else {
            return;
        };
        act(self, to, cx)
    }

    pub(super) fn go(&self, to: &str, cx: &mut Context<Self>) {
        if self.follow(cx) == Allow::Never {
            return;
        }
        let in_skink = crate::live::design(cx).shell.open_files_in_skink;
        match self.local_path(to) {
            Some(path) if in_skink && is_text(&path) => {
                let place = to.split_once(path_and_place(to).0).map_or("", |(_, p)| p);
                let at = format!("{}{place}", path.display());
                cx.emit(PaneEvent::Run(vec!["skink".into(), at]))
            }
            Some(path) => cx.open_with_system(&path),
            None => cx.open_url(to),
        }
    }

    /// A link that is a path on this machine, made whole: `~` is home, a relative one is from the working folder.
    pub(super) fn local_path(&self, link: &str) -> Option<std::path::PathBuf> {
        let (path, ..) = path_and_place(link.strip_prefix("file://").unwrap_or(link));
        if link.contains("://") && !link.starts_with("file://") || self.via() == "rex" {
            return None;
        }
        Some(match path.starts_with("~/") {
            true => crate::restore::real(path),
            false => crate::restore::real(&self.whereabouts().1).join(path),
        })
    }

    /// The viewport cell under a window point.
    pub(super) fn cell_under(&self, at: Point<Pixels>) -> (u16, u16) {
        let local = at - self.origin;
        let (w, h) = self.cell_size;
        let cell = |v: Pixels, c: Pixels| (f32::from(v) / f32::from(c).max(1.)).max(0.) as u16;
        (cell(local.x, w), cell(local.y, h))
    }

    /// The link under a window point, with its extent on its row.
    pub(super) fn link_under(&self, at: Point<Pixels>) -> Option<Link> {
        let (col, row) = self.cell_under(at);
        let schemes = &self.look.ui.links.schemes;
        let to_url = self.term.link_at(col, row, schemes)?;
        let same = |c: u16| self.term.link_at(c, row, schemes).as_ref() == Some(&to_url);
        let from = (0..col)
            .rev()
            .take_while(|c| same(*c))
            .last()
            .unwrap_or(col);
        let to = (col + 1..self.grid.0)
            .take_while(|c| same(*c))
            .last()
            .unwrap_or(col);
        Some(Link {
            row,
            from,
            to,
            to_url,
        })
    }

    /// The pointer moved with no button down: a link under it underlines (with `links.open` held, or always).
    pub(super) fn hover(&mut self, at: Point<Pixels>, m: &Modifiers, cx: &mut Context<Self>) {
        let shown = self.look.ui.links.hover == "always" || held(&self.look.ui.links.open, m);
        let now = Mouse::Idle(shown.then(|| self.link_under(at)).flatten());
        if matches!(self.mouse, Mouse::Idle(_)) && now != self.mouse {
            self.mouse = now;
            cx.notify();
        }
    }
}
