//! Web pages (WPE WebKit here) and PDF documents (PDFium), each a native view behind its click. A missing engine
//! leaves the placeholder saying what to install, with a way out: the browser, or the system's own viewer.
//! The page has the keys once clicked; Ctrl+Shift+Esc (the pane's) gives them back.

use super::{Do, button, tell};
use crate::look::{Look, hsla};
use crate::pane::TermPane;
use parallax::gpui::{
    AnyElement, App, IntoElement, ParentElement, SharedString, Styled, WeakEntity, Window, div, px,
};
use parallax_inlay::{Inlay, NativeObject};
use parallax_inlay_pdf::{PdfView, PdfViewEvent};
use parallax_inlay_web_view::{WebSession, WebSessionEvent, WebView};
use seesaw_config::see::Show;

/// A page or a document: its session once made, and why it failed if it did.
#[derive(Default)]
pub struct Web {
    session: Option<NativeObject<WebSession>>,
    pub failed: Option<String>,
}

/// What shows where the native view isn't (yet): its words, and the way out.
fn stand_in(why: Option<&str>, look: &Look, out: AnyElement) -> AnyElement {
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
        .child(SharedString::from(why.unwrap_or_default().to_owned()))
        .child(out)
        .into_any_element()
}

/// A failure in words, with the install hint for `kind` from `ui.json` when the engine isn't there at all.
fn why(kind: &str, said: &str, look: &Look) -> String {
    let hint = look.ui.inlay.missing.get(kind).cloned().unwrap_or_default();
    match said.contains("no OS view")
        || said.to_lowercase().contains("pdfium")
        || said.to_lowercase().contains("wpe")
    {
        true => hint,
        false => said.to_owned(),
    }
}

pub fn draw(
    page: &mut Web,
    show: &Show,
    id: u64,
    look: &Look,
    pane: &WeakEntity<TermPane>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    if page.session.is_none() && page.failed.is_none() {
        // A page on this computer is a file URL to the engine.
        let url = match show.src.contains("://") {
            true => show.src.clone(),
            false => format!("file://{}", show.src),
        };
        match NativeObject::new(WebSession::new(url), window, cx) {
            Ok(s) => {
                let pane = pane.clone();
                s.on_event(move |e, cx| {
                    let what = match e {
                        WebSessionEvent::LoadingFailed(why) => Do::Fail(why.to_string()),
                        // A followed link: the command now names where the page is.
                        WebSessionEvent::PageStateChanged(state) if !state.is_loading => {
                            Do::Went(state.url.to_string())
                        }
                        _ => return,
                    };
                    let _ = pane.update(cx, |p, cx| p.inlay(id, what, cx));
                });
                page.session = Some(s);
            }
            Err(e) => page.failed = Some(why("web", &e.to_string(), look)),
        }
    }
    let browser = button(("browser", id), "open", "Open in browser", look, {
        let url = show.src.clone();
        move |_, _, cx| cx.open_url(&url)
    });
    match (&page.session, &page.failed) {
        // Until the page's first picture: what it is waiting for, so a page that never comes says so.
        (Some(s), None) => Inlay::new(("web", id), WebView::new(s.clone()))
            .placeholder(stand_in(
                Some(&format!("{} {}", look.ui.inlay.loading, show.src)),
                look,
                browser,
            ))
            .background_color(hsla(look.roles.well))
            .corner_radii(px(look.ui.inlay.radius))
            .size_full()
            .into_any_element(),
        (_, failed) => stand_in(failed.as_deref(), look, browser),
    }
}

pub fn pdf(
    page: &Web,
    show: &Show,
    id: u64,
    look: &Look,
    pane: &WeakEntity<TermPane>,
) -> AnyElement {
    let index = show
        .flag("page")
        .and_then(|p| p.parse::<i32>().ok())
        .unwrap_or(1)
        - 1;
    let system = button(("system", id), "open", "Open with the system", look, {
        let path = std::path::PathBuf::from(&show.src);
        move |_, _, cx| cx.open_with_system(&path)
    });
    let turn = |by: i32, glyph| {
        button(
            ("page", id * 2 + u64::from(by > 0)),
            glyph,
            "Turn the page",
            look,
            tell(pane, id, Do::Page(by)),
        )
    };
    let r = &look.roles;
    let view = match &page.failed {
        Some(why) => stand_in(Some(why), look, system),
        None => {
            let pane = pane.clone();
            let missing = why("pdf", "pdfium", look);
            Inlay::new(
                ("pdf", id),
                PdfView::new(show.src.clone()).page_index(index.max(0)),
            )
            .placeholder(stand_in(Some(&missing), look, system))
            .background_color(hsla(r.well))
            .on_event(move |e, _, cx| {
                if let PdfViewEvent::LoadingFailed(why) = e {
                    let why = Do::Fail(why.to_string());
                    let _ = pane.update(cx, |p, cx| p.inlay(id, why, cx));
                }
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
            div()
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
                .child(SharedString::from(format!("{}", index + 1)))
                .child(turn(1, "chevron-right")),
        )
        .into_any_element()
}
