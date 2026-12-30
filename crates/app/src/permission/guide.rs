//! The guide: a small window over everything, beside System Settings' list, with the app to drag into it.

use super::{At, Event, at, go};
use crate::controls;
use crate::live;
use crate::look::{Look, Screen, hsla};
use parallax::gpui::{
    AnyElement, App, AppContext as _, Bounds, Context, CornerShape, ExternalDragPayload,
    FileDragPaths, Image, InteractiveElement, IntoElement, ObjectFit, ParentElement, Pixels,
    Render, Role, SharedString, StatefulInteractiveElement, Styled, StyledImage as _, Subscription,
    Window, WindowBackgroundAppearance, WindowBounds, WindowKind, WindowOptions, div, img, point,
    px, size,
};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

/// Opens the guide once System Settings shows, or after `permission.waitMs` without it.
pub(super) fn open(cx: &mut App) {
    let ui = live::design(cx).ui.permission.clone();
    cx.spawn(async move |cx| {
        let every = Duration::from_millis(ui.look_ms);
        let mut beside = settings_window();
        for _ in 0..ui.wait_ms / ui.look_ms.max(1) {
            if beside.is_some() {
                break;
            }
            cx.background_executor().timer(every).await;
            beside = settings_window();
        }
        cx.update(|cx| match at(cx) {
            At::Asking(app) => show(app, beside, cx),
            At::Unread | At::Untold | At::Missing(_) | At::Granted => {}
        })
    })
    .detach()
}

#[cfg(target_os = "macos")]
fn settings_window() -> Option<Bounds<Pixels>> {
    super::mac::settings_window()
}
#[cfg(not(target_os = "macos"))]
fn settings_window() -> Option<Bounds<Pixels>> {
    None
}

#[cfg(target_os = "macos")]
fn icon(app: &Path, side: isize) -> Option<Arc<Image>> {
    super::mac::icon(app, side).map(Arc::new)
}
#[cfg(not(target_os = "macos"))]
fn icon(_: &Path, _: isize) -> Option<Arc<Image>> {
    None
}

/// Under `beside` and in its middle, but never off the `screen`: where there is no room below, over its foot.
fn place(
    beside: Bounds<Pixels>,
    screen: Bounds<Pixels>,
    [w, h, gap]: [Pixels; 3],
) -> Bounds<Pixels> {
    let x = beside.center().x - w / 2.;
    let x = x.min(screen.right() - w - gap).max(screen.left() + gap);
    let y = (beside.bottom() + gap).min(screen.bottom() - h - gap);
    Bounds::new(point(x, y), size(w, h))
}

fn show(app: PathBuf, beside: Option<Bounds<Pixels>>, cx: &mut App) {
    let look = Look::new(live::design(cx), Screen::PLAIN);
    let ui = &look.ui.permission;
    let [w, h, gap] = [ui.size[0], ui.size[1], ui.gap].map(|n| look.g(n));
    let screens = cx.displays();
    let screen = beside
        .and_then(|b| {
            (screens.iter())
                .map(|d| d.visible_bounds())
                .find(|s| s.contains(&b.center()))
        })
        .or_else(|| cx.primary_display().map(|d| d.visible_bounds()))
        .unwrap_or_default();
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(place(
            beside.unwrap_or(screen),
            screen,
            [w, h, gap],
        ))),
        titlebar: None,
        focus: false,
        kind: WindowKind::PopUp,
        is_resizable: false,
        is_minimizable: false,
        window_background: WindowBackgroundAppearance::Transparent,
        ..Default::default()
    };
    // Sharp at the two pixels a point of a Mac's screen.
    let icon = icon(&app, f32::from(look.g(ui.icon) * 2.) as isize);
    let opened = cx.open_window(options, move |window, cx| {
        cx.new(|cx| Guide {
            app,
            icon,
            look,
            _gone: cx.observe_global_in::<super::Permission>(window, |_, window, cx| {
                match at(cx) {
                    At::Asking(_) => {}
                    At::Unread | At::Untold | At::Missing(_) | At::Granted => {
                        window.remove_window()
                    }
                }
            }),
        })
    });
    cx.spawn(async move |cx| {
        if let Err(e) = opened.await {
            log::error!("cannot open the permission's guide: {e:#}");
            cx.update(|cx| go(Event::Leave, cx))
        }
    })
    .detach()
}

struct Guide {
    app: PathBuf,
    icon: Option<Arc<Image>>,
    look: Look,
    _gone: Subscription,
}

/// The app's icon, as it stands in the guide and as it hangs from the pointer inside it.
struct Held(Option<Arc<Image>>, Pixels);

fn picture(icon: &Option<Arc<Image>>, side: Pixels) -> AnyElement {
    div()
        .flex_none()
        .size(side)
        .children((icon.clone()).map(|i| img(i).size_full().object_fit(ObjectFit::Contain)))
        .into_any_element()
}

impl Render for Held {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        picture(&self.0, self.1)
    }
}

impl Render for Guide {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let (look, icon) = (&self.look, self.icon.clone());
        let (r, ui) = (&look.roles, &look.ui.permission);
        let side = look.g(ui.icon);
        let name = (self.app.file_stem()).map(|n| n.to_string_lossy().into_owned());
        let name = name.unwrap_or_default();
        div()
            .id("guide")
            .size_full()
            .flex()
            .items_center()
            .gap(look.g(ui.gap))
            .px(look.g(ui.gap))
            .rounded(px(look.ui.pane.radius))
            .corner_shape(CornerShape::Continuous)
            .bg(hsla(r.ground))
            .border_1()
            .border_color(hsla(r.line))
            .font_family(SharedString::from(look.ui.kind.text.clone()))
            .text_size(look.text())
            .text_color(hsla(r.ink))
            .role(Role::Dialog)
            .aria_label(SharedString::from(ui.words.name.clone()))
            .child(
                div()
                    .id("app")
                    .flex_none()
                    .cursor_grab()
                    .aria_label(SharedString::from(name.clone()))
                    .on_drag(self.app.clone(), move |_, _, _, cx| {
                        cx.new(|_| Held(icon.clone(), side))
                    })
                    // An app is a folder, but shows and drops as one thing.
                    .external_drag_payload(|app: &PathBuf, _, _| {
                        Some(ExternalDragPayload::Files(FileDragPaths::new([(
                            app.clone(),
                            false,
                        )])))
                    })
                    .child(picture(&self.icon, side)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(ui.words.drag.replace("{app}", &name)),
            )
            .child(
                controls::plain("leave", look, ui.words.leave.clone(), false)
                    .on_click(|_, _, cx| go(Event::Leave, cx)),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_stands_under_the_list_and_on_the_screen() {
        let rect = |x, y, w, h| Bounds::new(point(px(x), px(y)), size(px(w), px(h)));
        let screen = rect(0., 30., 1500., 900.);
        let guide = [px(400.), px(80.), px(10.)];
        // (name, System Settings' window, the guide)
        let table = [
            (
                "room below",
                rect(400., 100., 700., 600.),
                rect(550., 710., 400., 80.),
            ),
            (
                "none below",
                rect(400., 100., 700., 820.),
                rect(550., 840., 400., 80.),
            ),
            (
                "at the left edge",
                rect(-500., 100., 700., 600.),
                rect(10., 710., 400., 80.),
            ),
            (
                "at the right edge",
                rect(1300., 100., 700., 600.),
                rect(1090., 710., 400., 80.),
            ),
        ];
        for (name, beside, want) in table {
            assert_eq!(place(beside, screen, guide), want, "{name}");
        }
    }
}
