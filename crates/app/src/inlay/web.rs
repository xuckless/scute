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

/// What an engine says when it isn't there at all, lowercased: such a failure reads as the install hint instead.
const MISSING_ENGINE: &[&str] = &["no os view", "pdfium", "wpe"];

/// A local page's address: `#`, `?`, `%`, controls and non-ASCII bytes percent-encoded, so a file named
/// `a#b.html` loads itself and not the fragment before it. `/` stays the separator.
pub(crate) fn file_url(path: &str) -> String {
    let mut out = String::from("file://");
    for b in path.bytes() {
        match b {
            b'#' | b'?' | b'%' | 0..=0x1f | 0x7f..=0xff => out.push_str(&format!("%{b:02X}")),
            _ => out.push(b as char),
        }
    }
    out
}

/// A failure in words, with the install hint for `kind` from `ui.json` when the engine isn't there at all. The one
/// place failures turn into words.
pub fn why(kind: &str, said: &str, look: &Look) -> String {
    let lower = said.to_lowercase();
    match MISSING_ENGINE.iter().any(|m| lower.contains(m)) {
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
        *page = match NativeObject::new(WebSession::new(url), window, cx) {
            Ok(s) => {
                let pane = pane.clone();
                s.on_event(move |_, e, cx| {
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
    use super::{Turn, file_url};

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
            ("control", "/tmp/a\nb", "file:///tmp/a%0Ab"),
            ("non-ascii", "/tmp/\u{e9}", "file:///tmp/%C3%A9"),
        ];
        for (name, path, want) in rows {
            assert_eq!(file_url(path), *want, "{name}");
        }
    }
}
