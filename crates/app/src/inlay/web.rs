//! Web pages (WPE WebKit here) and PDF documents (PDFium), each a native view behind its click. A missing engine
//! leaves the placeholder saying what to install, with a way out: the browser, or the system's own viewer.
//! The page has the keys while it has the focus; `keys.releaseKeys` gives them back.

use super::{Do, Source, button, rounded, source, tell};
use crate::look::{Look, hsla};
use crate::pane::TermPane;
use parallax::gpui::{
    AnyElement, App, CornerShape, Corners, IntoElement, ParentElement, Pixels, SharedString,
    Styled, WeakEntity, Window, div, px,
};
use parallax_inlay::{Inlay, NativeObject};
use parallax_inlay_pdf::{PdfView, PdfViewEvent};
use parallax_inlay_web_view::{WebSession, WebSessionEvent, WebView};
use scute_config::scee::Show;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

/// A page: one value for where it is in its life, with what each state holds.
pub enum Web {
    /// Not made yet: the session needs the window, so it is made at the first draw.
    Unmade,
    /// Made, its first address still loading. What it ends on (a redirect, a slash added) is not the person's
    /// doing, so it doesn't rewrite the command.
    Opening(NativeObject<WebSession>),
    /// Its first load is done: from here a new address is a followed link.
    Open(NativeObject<WebSession>),
    /// The engine isn't there or the page failed: why, in words.
    Failed(String),
}

/// A document: shown by its native view (made by the draw itself), or failed and why.
pub enum Pdf {
    /// How many pages it has, once it said.
    Showing(Option<u32>),
    Failed(String),
}

/// Which page to turn to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Turn {
    By(i32),
    First,
    Last,
}

impl Turn {
    /// The page after it, from 1; in a document of `pages`, once that is known.
    pub fn from(self, page: u32, pages: Option<u32>) -> u32 {
        match self {
            Turn::By(by) => page.saturating_add_signed(by),
            Turn::First => 1,
            Turn::Last => pages.unwrap_or(page),
        }
        .clamp(1, pages.unwrap_or(u32::MAX).max(1))
    }
}

/// Tells us what the engine doesn't: that a new document arrived, and where a click was going. Run in every page.
const WATCH: &str = "(() => { const say = t => window.parallax.postMessage('scute:' + t); say('page'); \
    addEventListener('click', e => { if (e.isTrusted) say('click:' + (e.target.closest?.('a[href]')?.href ?? '')) }, true); })();";

/// Whether this engine drops a response it can't show (a download) without a word: WebKit does, on Linux and macOS.
/// Windows' WebView2 downloads by itself.
const REFUSES_DOWNLOADS: bool = cfg!(any(target_os = "linux", target_os = "macos"));

/// What the engine or [`WATCH`] said of a page's loading.
#[derive(Clone, Debug, PartialEq)]
enum Said {
    /// A trusted click, with its link's address (empty: no link).
    Click(String),
    /// A new document arrived.
    Document,
    /// A load is under way, at this address.
    Loading(String),
    /// Nothing is loading.
    Stopped,
    Failed,
    /// The wait after an empty load is over.
    Settled(String),
}

/// Where a page's loading stands, to tell a load that brought nothing: no new document and no failure means the
/// engine refused what came, a download. Every change goes through `Nav::next`.
#[derive(Clone, Debug, PartialEq)]
enum Nav {
    Still,
    /// The person asked for something (a click and its link, or the page's first load).
    Asked(String),
    /// A load: the address it began at, where it was sent on to, and what the person asked for.
    Going {
        from: String,
        via: Option<String>,
        asked: Option<String>,
    },
    /// A load ended with nothing. A load taken over by the next one ends so too, and that one starts at once: the
    /// address goes to the browser only when nothing follows in `ui.json` `inlay.downloadMs`.
    Empty(String),
}

/// What the change asks for.
#[derive(Debug, PartialEq)]
enum Then {
    Nothing,
    /// Say `Said::Settled` with this address in a moment.
    Wait(String),
    /// A refused download: to the browser.
    Open(String),
}

impl Nav {
    /// Every (state, event) is written out here. Only a click or the first load leads to the browser, so a page
    /// can't send an address there by itself again and again.
    fn next(self, said: Said) -> (Nav, Then) {
        match (self, said) {
            (Nav::Still | Nav::Asked(_) | Nav::Empty(_), Said::Click(to)) => {
                (Nav::Asked(to), Then::Nothing)
            }
            (Nav::Going { from, via, .. }, Said::Click(to)) => {
                let asked = Some(to);
                (Nav::Going { from, via, asked }, Then::Nothing)
            }
            (Nav::Still, Said::Loading(from)) => {
                let (via, asked) = (None, None);
                (Nav::Going { from, via, asked }, Then::Nothing)
            }
            // The load after one that was taken over keeps what was asked for.
            (Nav::Asked(to) | Nav::Empty(to), Said::Loading(from)) => {
                let (via, asked) = (None, Some(to));
                (Nav::Going { from, via, asked }, Then::Nothing)
            }
            // A redirect shows for a moment, then the address goes back: the last other one is kept.
            (Nav::Going { from, via, asked }, Said::Loading(at)) => {
                let via = match at == from {
                    true => via,
                    false => Some(at),
                };
                (Nav::Going { from, via, asked }, Then::Nothing)
            }
            (Nav::Going { from, via, asked }, Said::Stopped) => {
                let to = asked.and_then(|asked| {
                    [via, Some(asked), Some(from)]
                        .into_iter()
                        .flatten()
                        .find(|url| source(url) == Source::Url)
                });
                match to {
                    Some(to) => (Nav::Empty(to.clone()), Then::Wait(to)),
                    None => (Nav::Still, Then::Nothing),
                }
            }
            (Nav::Empty(to), Said::Settled(of)) if to == of => (Nav::Still, Then::Open(to)),
            (
                s @ (Nav::Still | Nav::Asked(_) | Nav::Going { .. } | Nav::Empty(_)),
                Said::Settled(_),
            )
            | (s @ (Nav::Still | Nav::Asked(_) | Nav::Empty(_)), Said::Stopped) => {
                (s, Then::Nothing)
            }
            (
                Nav::Still | Nav::Asked(_) | Nav::Going { .. } | Nav::Empty(_),
                Said::Document | Said::Failed,
            ) => (Nav::Still, Then::Nothing),
        }
    }
}

/// Feeds the machine and does what it asks.
fn heard(nav: &Rc<RefCell<Nav>>, said: Said, wait: u64, cx: &mut App) {
    let (next, then) = nav.replace(Nav::Still).next(said);
    nav.replace(next);
    match then {
        Then::Nothing => {}
        Then::Wait(to) => {
            let nav = nav.clone();
            cx.spawn(async move |cx| {
                let timer = cx.background_executor().timer(Duration::from_millis(wait));
                timer.await;
                cx.update(|cx| heard(&nav, Said::Settled(to), wait, cx));
            })
            .detach();
        }
        Then::Open(url) => {
            cx.open_url(&url);
            crate::toast::say(cx, "downloadSent");
        }
    }
}

/// What an engine's event says of loading, if anything.
fn said(e: &WebSessionEvent) -> Option<Said> {
    match e {
        WebSessionEvent::PageStateChanged(s) if s.is_loading => {
            Some(Said::Loading(s.url.to_string()))
        }
        WebSessionEvent::PageStateChanged(_) => Some(Said::Stopped),
        WebSessionEvent::LoadingFailed(_) => Some(Said::Failed),
        WebSessionEvent::PageMessageReceived(m) => match m.strip_prefix("scute:")? {
            "page" => Some(Said::Document),
            other => Some(Said::Click(other.strip_prefix("click:")?.to_owned())),
        },
        _ => None,
    }
}

/// What an engine says when it isn't there at all, lowercased: such a failure reads as the install hint instead.
const MISSING_ENGINE: &[&str] = &["no os view", "pdfium", "wpe"];

/// A local page's address: `#`, `?`, `%`, controls and non-ASCII bytes percent-encoded, so a file named
/// `a#b.html` loads itself and not the fragment before it. `/` stays the separator.
pub(crate) fn file_url(path: &str) -> String {
    // A Windows path starts with a drive or a server, and its separator is another.
    let (start, path) = match path.strip_prefix(r"\\") {
        _ if path.starts_with('/') => ("file://", path.to_owned()),
        Some(share) => ("file://", share.replace('\\', "/")),
        None => ("file:///", path.replace('\\', "/")),
    };
    let mut out = String::from(start);
    for b in path.bytes() {
        match b {
            b'#' | b'?' | b'%' | 0..=0x1f | 0x7f..=0xff => out.push_str(&format!("%{b:02X}")),
            _ => out.push(b as char),
        }
    }
    out
}

/// Whether a failure says that the engine isn't there at all.
pub fn missing(said: &str) -> bool {
    let lower = said.to_lowercase();
    MISSING_ENGINE.iter().any(|m| lower.contains(m))
}

/// A failure in words, with the install hint for `kind` from `ui.json` when the engine isn't there at all. The one
/// place failures turn into words.
pub fn why(kind: &str, said: &str, look: &Look) -> String {
    match missing(said) {
        true => look
            .ui
            .inlay
            .missing
            .get(kind)
            .cloned()
            .unwrap_or_else(|| said.to_owned()),
        false => said.to_owned(),
    }
}

/// What shows where the native view isn't (yet): its words, and the way out.
fn stand_in(why: &str, look: &Look, out: Option<AnyElement>) -> AnyElement {
    let r = &look.roles;
    div()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .gap(px(look.ui.inlay.gap))
        .bg(hsla(r.well))
        .text_size(px(look.ui.kind.size))
        .font_family(SharedString::from(look.ui.kind.text.clone()))
        .text_color(hsla(r.ink3))
        .child(SharedString::from(why.to_owned()))
        .children(out)
        .into_any_element()
}

/// The way out to the browser (an http(s) address) or the system (a page on this computer); none for anything else.
fn way_out(show: &Show, id: u64, look: &Look) -> Option<AnyElement> {
    let src = show.src.clone();
    match source(&src) {
        Source::Url => Some(button(("browser", id), "open", "Open in browser", look, {
            move |_, _, cx| cx.open_url(&src)
        })),
        Source::Path => Some(button(
            ("browser", id),
            "open",
            "Open with the system",
            look,
            {
                let path = std::path::PathBuf::from(src);
                move |_, _, cx| cx.open_with_system(&path)
            },
        )),
        Source::Refused => None,
    }
}

#[allow(clippy::too_many_arguments)]
pub fn draw(
    page: &mut Web,
    show: &Show,
    id: u64,
    corners: Corners<Pixels>,
    look: &Look,
    pane: &WeakEntity<TermPane>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    if let Web::Unmade = page {
        // A page on this computer is a file URL to the engine; `load` let only http(s) and paths through.
        let url = match source(&show.src) {
            Source::Url => show.src.clone(),
            Source::Path | Source::Refused => file_url(&show.src),
        };
        let download_ms = look.ui.inlay.download_ms;
        let session = WebSession::new(url).scripts_run_before_page([WATCH]);
        *page = match NativeObject::new(session, window, cx) {
            Ok(s) => {
                let pane = pane.clone();
                // The first load is as good as asked for.
                let nav = Rc::new(RefCell::new(Nav::Asked(String::new())));
                let wait = download_ms;
                s.on_event(move |_, e, cx| {
                    if let Some(said) = said(e).filter(|_| REFUSES_DOWNLOADS) {
                        heard(&nav, said, wait, cx);
                    }
                    let what = match e {
                        WebSessionEvent::LoadingFailed(why) => Do::Fail(why.to_string()),
                        // A load ended: the first one opens the page, later ones are followed links.
                        WebSessionEvent::PageStateChanged(state) if !state.is_loading => {
                            Do::Went(state.url.to_string())
                        }
                        _ => return,
                    };
                    let _ = pane.update(cx, |p, cx| p.inlay(id, what, cx));
                });
                Web::Opening(s)
            }
            Err(e) => Web::Failed(why("web", &e.to_string(), look)),
        };
    }
    let out = way_out(show, id, look);
    match page {
        // Until the page's first picture: what it is waiting for, so a page that never comes says so.
        Web::Opening(s) | Web::Open(s) => Inlay::new(("web", id), WebView::new(s.clone()))
            .placeholder(stand_in(
                &format!("{} {}", look.ui.inlay.loading, show.src),
                look,
                out,
            ))
            .background_color(hsla(look.roles.well))
            .corner_radii(corners)
            .corner_shape(CornerShape::Continuous)
            .size_full()
            .into_any_element(),
        Web::Failed(failed) => stand_in(failed, look, out),
        // Made above; a failed make is `Failed`.
        Web::Unmade => stand_in(&look.ui.inlay.loading, look, out),
    }
}

pub fn pdf(
    page: &Pdf,
    show: &Show,
    id: u64,
    corners: Corners<Pixels>,
    look: &Look,
    pane: &WeakEntity<TermPane>,
) -> AnyElement {
    let shown = show.page();
    // PDFium counts pages from 0 in an i32; a page past that is its last.
    let index = i32::try_from(shown.saturating_sub(1)).unwrap_or(i32::MAX);
    let turn = |by: i32, glyph| {
        button(
            ("page", id * 2 + u64::from(by > 0)),
            glyph,
            "Turn the page",
            look,
            tell(pane, id, Do::Page(Turn::By(by))),
        )
    };
    let r = &look.roles;
    let view = match page {
        Pdf::Failed(why) => stand_in(why, look, way_out(show, id, look)),
        Pdf::Showing(_) => {
            let pane = pane.clone();
            Inlay::new(
                ("pdf", id),
                PdfView::new(show.src.clone()).page_index(index),
            )
            .placeholder(stand_in(
                &format!("{} {}", look.ui.inlay.loading, show.src),
                look,
                way_out(show, id, look),
            ))
            .background_color(hsla(r.well))
            .on_event(move |e, _, cx| {
                let what = match e {
                    PdfViewEvent::LoadingFailed(why) => Do::Fail(why.to_string()),
                    PdfViewEvent::DocumentOpened(pages) => {
                        Do::Pages(u32::try_from(*pages).unwrap_or(0))
                    }
                    _ => return,
                };
                let _ = pane.update(cx, |p, cx| p.inlay(id, what, cx));
            })
            .size_full()
            .into_any_element()
        }
    };
    div()
        .size_full()
        .flex()
        .flex_col()
        .child(div().flex_1().min_h_0().child(view))
        .child(
            rounded(
                div(),
                Corners {
                    top_left: px(0.),
                    top_right: px(0.),
                    ..corners
                },
            )
            .h(px(look.ui.inlay.bar))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .gap(px(look.ui.inlay.gap))
            .backdrop(look.milk(look.ui.inlay.frost))
            .text_size(px(look.ui.kind.size - 1.))
            .text_color(hsla(r.ink2))
            .child(turn(-1, "chevron-left"))
            .child(SharedString::from(shown.to_string()))
            .child(turn(1, "chevron-right")),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{Nav, Said, Then, Turn, file_url};

    #[test]
    fn a_load_that_brings_nothing_is_a_download() {
        let url = |u: &str| format!("http://a/{u}");
        let going = |via: Option<&str>, asked: Option<&str>| Nav::Going {
            from: url("page"),
            via: via.map(url),
            asked: asked.map(url),
        };
        let asked = || Nav::Asked(url("f.zip"));
        let empty = |u: &str| Nav::Empty(url(u));
        let buttoned = Nav::Going {
            from: url("page"),
            via: None,
            asked: Some(String::new()),
        };
        let (click, loading) = (|u| Said::Click(url(u)), |u| Said::Loading(url(u)));
        let settled = |u| Said::Settled(url(u));
        let (none, wait) = (|| Then::Nothing, |u| Then::Wait(url(u)));
        // name, state, event, next state, what it asks for
        let table = [
            ("click", Nav::Still, click("f.zip"), asked(), none()),
            (
                "another click",
                Nav::Asked(url("x")),
                click("f.zip"),
                asked(),
                none(),
            ),
            (
                "click after empty",
                empty("x"),
                click("f.zip"),
                asked(),
                none(),
            ),
            (
                "click while loading",
                going(None, None),
                click("f.zip"),
                going(None, Some("f.zip")),
                none(),
            ),
            (
                "own load",
                Nav::Still,
                loading("page"),
                going(None, None),
                none(),
            ),
            (
                "asked load",
                asked(),
                loading("page"),
                going(None, Some("f.zip")),
                none(),
            ),
            (
                "load taking over",
                empty("f.zip"),
                loading("page"),
                going(None, Some("f.zip")),
                none(),
            ),
            (
                "redirect",
                going(None, None),
                loading("r"),
                going(Some("r"), None),
                none(),
            ),
            (
                "redirect back",
                going(Some("r"), None),
                loading("page"),
                going(Some("r"), None),
                none(),
            ),
            (
                "refused link",
                going(None, Some("f.zip")),
                Said::Stopped,
                empty("f.zip"),
                wait("f.zip"),
            ),
            (
                "refused redirect",
                going(Some("r"), Some("f")),
                Said::Stopped,
                empty("r"),
                wait("r"),
            ),
            // Asked with no link: the page's own address goes.
            (
                "refused button",
                buttoned,
                Said::Stopped,
                empty("page"),
                wait("page"),
            ),
            (
                "refused unasked",
                going(Some("r"), None),
                Said::Stopped,
                Nav::Still,
                none(),
            ),
            (
                "nothing followed",
                empty("f"),
                settled("f"),
                Nav::Still,
                Then::Open(url("f")),
            ),
            (
                "an older wait",
                empty("f"),
                settled("x"),
                empty("f"),
                none(),
            ),
            (
                "late wait, still",
                Nav::Still,
                settled("f"),
                Nav::Still,
                none(),
            ),
            ("late wait, asked", asked(), settled("f"), asked(), none()),
            (
                "late wait, going",
                going(None, None),
                settled("f"),
                going(None, None),
                none(),
            ),
            (
                "arrived",
                going(None, Some("f.zip")),
                Said::Document,
                Nav::Still,
                none(),
            ),
            (
                "failed",
                going(None, Some("f.zip")),
                Said::Failed,
                Nav::Still,
                none(),
            ),
            ("idle stop", Nav::Still, Said::Stopped, Nav::Still, none()),
            ("asked stop", asked(), Said::Stopped, asked(), none()),
            ("empty stop", empty("f"), Said::Stopped, empty("f"), none()),
            (
                "idle document",
                Nav::Still,
                Said::Document,
                Nav::Still,
                none(),
            ),
            (
                "asked document",
                asked(),
                Said::Document,
                Nav::Still,
                none(),
            ),
            (
                "empty document",
                empty("f"),
                Said::Document,
                Nav::Still,
                none(),
            ),
            ("idle failure", Nav::Still, Said::Failed, Nav::Still, none()),
            ("asked failure", asked(), Said::Failed, Nav::Still, none()),
            (
                "empty failure",
                empty("f"),
                Said::Failed,
                Nav::Still,
                none(),
            ),
        ];
        for (name, state, said, want, then) in table {
            assert_eq!(state.next(said), (want, then), "{name}");
        }
    }

    #[test]
    fn a_page_turns_within_its_document() {
        // what is asked, the page, how many there are, the page after it
        let rows = [
            (Turn::By(1), 1, Some(5), 2),
            (Turn::By(-1), 3, Some(5), 2),
            (Turn::By(1), 5, Some(5), 5),
            (Turn::By(-1), 1, Some(5), 1),
            (Turn::By(1), 5, None, 6),
            (Turn::First, 4, Some(5), 1),
            (Turn::First, 4, None, 1),
            (Turn::Last, 2, Some(5), 5),
            (Turn::Last, 2, None, 2),
            (Turn::By(1), 1, Some(0), 1),
        ];
        for (turn, page, pages, want) in rows {
            assert_eq!(
                turn.from(page, pages),
                want,
                "{turn:?} from {page} of {pages:?}"
            );
        }
    }

    #[test]
    fn a_local_page_is_a_url_by_its_table() {
        let rows: &[(&str, &str, &str)] = &[
            // name, path, address
            ("plain", "/tmp/p.html", "file:///tmp/p.html"),
            ("hash", "/tmp/a#b.html", "file:///tmp/a%23b.html"),
            ("question", "/tmp/a?b.html", "file:///tmp/a%3Fb.html"),
            ("percent", "/tmp/100%.html", "file:///tmp/100%25.html"),
            ("space stays", "/tmp/a b.html", "file:///tmp/a b.html"),
            ("drive", r"C:\a b\p#1.html", "file:///C:/a b/p%231.html"),
            ("share", r"\\box\docs\p.html", "file://box/docs/p.html"),
            ("control", "/tmp/a\nb", "file:///tmp/a%0Ab"),
            ("non-ascii", "/tmp/\u{e9}", "file:///tmp/%C3%A9"),
        ];
        for (name, path, want) in rows {
            assert_eq!(file_url(path), *want, "{name}");
        }
    }
}
