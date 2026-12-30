//! Links under the pointer: found, underlined and followed.

use super::*;
use scute_config::LinksIn;
use scute_config::scee::{CELLS, Kind, choose};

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

/// What each link action does with its link. Open: as trust's `follow_links` allows, here (the split beside the
/// terminal), in the browser, or where `links.opens` says. Copy: whole, or the path without
/// its `:line:col`. Show here: types `scee <path>` at the prompt, for the person to run.
pub(super) type LinkAct = fn(&mut TermPane, String, &mut Context<TermPane>);

pub(super) const LINK_ACTIONS: &[(&str, LinkAct)] = &[
    ("openLink", |p, to, cx| p.go(&to, cx)),
    ("openHere", |p, to, cx| p.go_to(&to, LinksIn::Split, cx)),
    ("openInBrowser", |p, to, cx| {
        p.go_to(&to, LinksIn::Browser, cx)
    }),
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
            Mouse::Idle(None) | Mouse::OnLink { .. } | Mouse::Pressed(_) | Mouse::Bar => None,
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

    /// Whether a click with `m` held opens `to`: with `links.open`'s key anything, with nothing held a web address, where
    /// the click isn't the program's.
    pub(super) fn opens(&self, to: &str, m: &Modifiers) -> bool {
        let links = &self.look.ui.links;
        let plain = links.click && !m.modified() && !self.term.mouse_tracking();
        held(&links.open, m) || plain && source(to) == Source::Url
    }

    pub(super) fn go(&mut self, to: &str, cx: &mut Context<Self>) {
        self.go_to(to, self.look.ui.links.opens, cx)
    }

    /// Follows a link: a web address `within` the split or the browser, a file in skink or its own app.
    fn go_to(&mut self, to: &str, within: LinksIn, cx: &mut Context<Self>) {
        if self.follow(cx) == Allow::Never {
            return;
        }
        match (source(to), within) {
            (Source::Url, LinksIn::Split) => return self.show_link(to, cx),
            (Source::Url, LinksIn::Browser) => return cx.open_url(to),
            (Source::Path | Source::Refused, LinksIn::Split | LinksIn::Browser) => {}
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

    /// Shows a web address beside the terminal as `scee` would. The second press of a double click finds it there.
    fn show_link(&mut self, to: &str, cx: &mut Context<Self>) {
        if self.aside.as_ref().is_some_and(|a| a.shown.shows(to)) {
            return;
        }
        let kind = choose(&crate::live::design(cx).commands, to, false, None)
            .and_then(|c| Kind::named(&c.inlay))
            .unwrap_or(Kind::Web);
        let show = Show {
            kind,
            src: to.to_owned(),
            opens: Opens::Split,
            cols: self.look.ui.inlay.cols.min(self.grid.0),
            rows: *CELLS.start(),
            argv: vec!["scee".into(), to.to_owned()],
        };
        self.shown_ids += 1;
        let (id, host) = (self.shown_ids, self.whereabouts().0);
        let shown = Shown::new(id, (0, 0), None, show, host, Asked::Person);
        self.show_aside(shown, cx);
        cx.notify()
    }

    /// A link that is a path on this machine, made whole: `~` is home, a relative one is from the working folder.
    pub(super) fn local_path(&self, link: &str) -> Option<std::path::PathBuf> {
        let (path, ..) = path_and_place(link.strip_prefix("file://").unwrap_or(link));
        let schemes = &self.look.ui.links.schemes;
        let address = link.contains("://") || schemes.iter().any(|s| link.starts_with(s.as_str()));
        if address && !link.starts_with("file://") || self.via() == "rex" {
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

    /// The pointer moved with no button down: a link under it underlines when a click would open it, or always.
    pub(super) fn hover(&mut self, at: Point<Pixels>, m: &Modifiers, cx: &mut Context<Self>) {
        let always = self.look.ui.links.hover == "always";
        let link = self.link_under(at);
        let now = Mouse::Idle(link.filter(|l| always || self.opens(&l.to_url, m)));
        if matches!(self.mouse, Mouse::Idle(_)) && now != self.mouse {
            self.mouse = now;
            cx.notify();
        }
    }
}
