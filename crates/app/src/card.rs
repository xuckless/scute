//! The shell kit's quiet row at the foot of a pane, on the menu's frost and in its rows: on a host's first connect it
//! says what was found and offers Starship and Sheldon (Switch / Not now, remembered per host); it shows the files
//! "Set up agents" will change before it changes them; it says when the kit is being set up or couldn't be. Never
//! over a full-screen program, never without the `Offers` global (the twin and tests don't install it), never when
//! `shell.json` `offer` is off.

use crate::live::{self, Live};
use crate::look::{Look, hsla};
use parallax::gpui::prelude::FluentBuilder as _;
use parallax::gpui::{
    AnyElement, App, BorrowAppContext as _, CornerShape, EntityId, FontWeight, Global,
    InteractiveElement, IntoElement, ParentElement, Pixels, Role, SharedString,
    StatefulInteractiveElement, Styled, div, px,
};
use parallax::icons::icon;
use seesaw_kit::{self as kit, Answer};
use std::collections::HashMap;
use std::path::PathBuf;

/// What the row is doing; one for the whole app.
#[derive(Clone)]
enum Card {
    /// Offers the kit where it hasn't been answered.
    Quiet,
    /// Lists the files a job will change, on one pane, and waits for Go ahead.
    Confirm {
        pane: EntityId,
        job: Job,
        plan: Vec<(String, PathBuf)>,
    },
    Working,
    Failed(String),
}

/// What a confirmed card runs.
#[derive(Clone, Copy)]
pub enum Job {
    Agents,
    RemoveAgents,
}

/// The card and, per host, what was found there (`None` once nothing is to be offered).
pub struct Offers {
    card: Card,
    found: HashMap<String, Option<SharedString>>,
}
impl Global for Offers {}

const GRID: f32 = 4.;
const fn g(n: f32) -> Pixels {
    px(GRID * n)
}

/// Starts the card and keeps Starship's palette in step with the theme.
pub fn follow(cx: &mut App) {
    cx.set_global(Offers {
        card: Card::Quiet,
        found: HashMap::new(),
    });
    cx.observe_global::<Live>(repaint).detach();
    repaint(cx);
}

fn repaint(cx: &mut App) {
    let design = live::design(cx);
    let roles = Look::new(design, 1.).roles;
    if let Some(data) = kit::data_dir()
        && let Err(e) = kit::repaint(&design.shell, &roles, &data)
    {
        log::warn!("starship palette: {e}");
    }
}

fn set(card: Card, cx: &mut App) {
    cx.update_global::<Offers, _>(|o, _| o.card = card);
    cx.refresh_windows();
}

/// The offer for `host`, worked out once: what this machine has, unless the host has answered or the kit is on.
/// Every pane is on this machine (a local shell, or the local Rex server); a remote host would need
/// `kit::probe_script` run over its session first.
fn offer(host: &str, cx: &mut App) -> Option<SharedString> {
    let known = cx.global::<Offers>().found.get(host).cloned();
    if let Some(line) = known {
        return line;
    }
    let answered = kit::state_dir().is_none_or(|s| kit::answer(&s, host).is_some());
    let on = kit::data_dir().is_none_or(|d| kit::state(&d) == kit::State::On);
    let env = |k: &str| std::env::var(k).ok();
    let found = kit::detect(&env, &|p| p.exists());
    let line = (!answered && !on).then(|| kit::found_line(&live::design(cx).shell, &found).into());
    cx.update_global::<Offers, _>(|o, _| o.found.insert(host.into(), line.clone()));
    line
}

/// Answers the offer for `host` and stops offering it.
fn answer(host: &str, answer: Answer, cx: &mut App) {
    if let Some(state) = kit::state_dir()
        && let Err(e) = kit::remember(&state, host, answer)
    {
        log::warn!("kit answer not kept: {e}");
    }
    cx.update_global::<Offers, _>(|o, _| o.found.insert(host.into(), None));
    cx.refresh_windows();
}

/// Installs the kit (or turns an installed one back on). The click that calls this is the person's consent.
pub fn set_up(cx: &mut App) {
    let design = live::design(cx);
    let (shell, roles) = (design.shell.clone(), Look::new(design, 1.).roles);
    let Some(data) = kit::data_dir() else { return };
    set(Card::Working, cx);
    let job = cx.background_executor().spawn(async move {
        match kit::state(&data) {
            kit::State::Off => kit::switch(&data, true),
            _ => kit::install(&shell, &roles, &data),
        }
    });
    cx.spawn(async move |cx| {
        let done = job.await;
        cx.update(|cx| match done {
            Ok(()) => set(Card::Quiet, cx),
            Err(e) => set(Card::Failed(e.to_string()), cx),
        })
    })
    .detach();
}

/// Removes the kit; shells started from now on are as they were.
pub fn remove(cx: &mut App) {
    if let Some(data) = kit::data_dir()
        && let Err(e) = kit::uninstall(&data)
    {
        set(Card::Failed(e.to_string()), cx);
    }
}

/// Shows on `pane` what an agent job will change, and waits for Go ahead.
pub fn ask(pane: EntityId, job: Job, cx: &mut App) {
    let (Some(home), Some(data)) = (std::env::var_os("HOME"), kit::data_dir()) else {
        return;
    };
    let plan = kit::agents_plan(&PathBuf::from(home), &data);
    set(Card::Confirm { pane, job, plan }, cx);
}

fn run(job: Job, cx: &mut App) {
    let (Some(home), Some(data)) = (std::env::var_os("HOME").map(PathBuf::from), kit::data_dir())
    else {
        return;
    };
    let done = match job {
        Job::Agents => kit::setup_agents(&home, &data),
        Job::RemoveAgents => kit::remove_agents(&home, &data),
    };
    match done {
        Ok(()) => set(Card::Quiet, cx),
        Err(e) => set(Card::Failed(e.to_string()), cx),
    }
}

/// `~` for the home folder, so a path reads short.
fn short(path: &std::path::Path) -> String {
    let home = std::env::var("HOME").unwrap_or_default();
    let p = path.display().to_string();
    match p.strip_prefix(&home) {
        Some(rest) if !home.is_empty() => format!("~{rest}"),
        _ => p,
    }
}

/// The row for this pane, if it has one. `full_screen` is a program holding the alternate screen.
pub fn row(
    pane: EntityId,
    host: &str,
    full_screen: bool,
    look: &Look,
    cx: &mut App,
) -> Option<AnyElement> {
    if full_screen || !cx.has_global::<Offers>() || !live::design(cx).shell.offer {
        return None;
    }
    let words = live::design(cx).shell.card.clone();
    let r = &look.roles;
    let size = px(look.ui.kind.size);
    let wash = |a: f32| hsla(r.ink).opacity(if look.light { a * 1.6 } else { a });
    let squircle = CornerShape::Continuous;
    let line = |glyph: &'static str, text: SharedString| {
        div()
            .h(g(7.))
            .px(g(2.))
            .flex()
            .items_center()
            .gap(g(2.))
            .child(
                div()
                    .flex_none()
                    .size(g(4.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(!glyph.is_empty(), |d| {
                        d.child(icon(glyph).color(hsla(r.ink2)))
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(hsla(r.ink))
                    .child(text),
            )
    };
    let button = |id: &'static str, label: String, main: bool, press: Box<dyn Fn(&mut App)>| {
        div()
            .id(id)
            .flex_none()
            .h(g(7.))
            .px(g(2.))
            .flex()
            .items_center()
            .rounded(g(2.))
            .corner_shape(squircle)
            .cursor_pointer()
            .hover(|d| d.bg(wash(0.08)))
            .active(|d| d.bg(wash(0.14)))
            .role(Role::Button)
            .aria_label(SharedString::from(label.clone()))
            .text_color(hsla(if main { r.accent } else { r.ink2 }))
            .when(main, |d| d.font_weight(FontWeight::MEDIUM))
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                press(cx)
            })
            .child(label)
    };
    let card = cx.global::<Offers>().card.clone();
    let rows: Vec<AnyElement> = match card {
        Card::Confirm { pane: on, .. } if on != pane => return None,
        Card::Confirm { job, plan, .. } => plan
            .into_iter()
            .map(|(what, path)| {
                line("", format!("{what}: {}", short(&path)).into()).into_any_element()
            })
            .chain([line("", "".into())
                .child(button(
                    "card-go",
                    words.go,
                    true,
                    Box::new(move |cx| run(job, cx)),
                ))
                .child(button(
                    "card-cancel",
                    words.cancel,
                    false,
                    Box::new(|cx| set(Card::Quiet, cx)),
                ))
                .into_any_element()])
            .collect(),
        Card::Working => vec![line("package", words.working.into()).into_any_element()],
        Card::Failed(why) => vec![
            line("package", words.failed.replace("{why}", &why).into())
                .child(button(
                    "card-ok",
                    words.later,
                    false,
                    Box::new(|cx| set(Card::Quiet, cx)),
                ))
                .into_any_element(),
        ],
        Card::Quiet => {
            let found = offer(host, cx)?;
            let (yes, no) = (host.to_string(), host.to_string());
            vec![
                line("terminal", format!("{found}. {}", words.pitch).into())
                    .child(button(
                        "card-switch",
                        words.switch,
                        true,
                        Box::new(move |cx| {
                            answer(&yes, Answer::Switched, cx);
                            set_up(cx)
                        }),
                    ))
                    .child(button(
                        "card-later",
                        words.later,
                        false,
                        Box::new(move |cx| answer(&no, Answer::Later, cx)),
                    ))
                    .into_any_element(),
            ]
        }
    };
    Some(
        div()
            .absolute()
            .left(g(2.))
            .right(g(2.))
            .bottom(g(2.))
            .occlude()
            .p(g(1.))
            .flex()
            .flex_col()
            .rounded(g(3.))
            .corner_shape(squircle)
            .backdrop(look.milk(0.72))
            .text_size(size)
            .children(rows)
            .into_any_element(),
    )
}
