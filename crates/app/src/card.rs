//! The shell kit's quiet row at the foot of a pane, on the menu's frost and in its rows: on a host's first connect it
//! says what was found and offers Starship and Sheldon (Switch / Not now, remembered per host); it shows the files
//! "Set up agents" will change before it changes them; it says when the kit is being set up or couldn't be. Never
//! over a full-screen program, never without the `Offers` global (the twin and tests don't install it), never when
//! `shell.json` `offer` is off.

use crate::live::{self, Live};
use crate::look::{Look, hsla};
use parallax::gpui::prelude::FluentBuilder as _;
use parallax::gpui::{
    AnyElement, AnyView, App, BorrowAppContext as _, CornerShape, EntityId, FontWeight, Global,
    InteractiveElement, IntoElement, ObjectFit, ParentElement, Role, SharedString,
    StatefulInteractiveElement, Styled, StyledImage as _, div, img, px,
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
    /// Lists what a job downloads and the files it changes, on one pane (or in Recommendations: `None`), and waits
    /// for Go ahead.
    Confirm {
        pane: Option<EntityId>,
        job: Job,
        plan: Vec<(String, PathBuf)>,
    },
    Working,
    Failed(String),
}

/// What a confirmed card runs.
#[derive(Clone, Copy)]
pub enum Job {
    /// Every recommendation, and the shell setup's files.
    Kit,
    Agents,
    RemoveAgents,
}

/// The card and, per host, what was found there (`None` once nothing is to be offered).
pub struct Offers {
    card: Card,
    found: HashMap<String, Option<SharedString>>,
}
impl Global for Offers {}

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
    if !cx.has_global::<Offers>() {
        return;
    }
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
    work(
        move || match kit::state(&data) {
            kit::State::Off => kit::switch(&data, true),
            _ => kit::install(&shell, &roles, &data),
        },
        cx,
    )
}

/// Runs a download or install off the main thread, with the card saying so, then says how it went.
fn work(job: impl FnOnce() -> std::io::Result<()> + Send + 'static, cx: &mut App) {
    set(Card::Working, cx);
    let job = cx.background_executor().spawn(async move { job() });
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

/// Shows on `pane` (or in Recommendations) what a job will download and change, and waits for Go ahead.
pub fn ask(pane: Option<EntityId>, job: Job, cx: &mut App) {
    let (Some(home), Some(data)) = (std::env::var_os("HOME"), kit::data_dir()) else {
        return;
    };
    let plan = match job {
        Job::Kit => kit::install_plan(&live::design(cx).shell, &data),
        Job::Agents | Job::RemoveAgents => kit::agents_plan(&PathBuf::from(home), &data),
    };
    set(Card::Confirm { pane, job, plan }, cx);
}

fn run(job: Job, cx: &mut App) {
    let (Some(home), Some(data)) = (std::env::var_os("HOME").map(PathBuf::from), kit::data_dir())
    else {
        return;
    };
    let done = match job {
        Job::Kit => return set_up(cx),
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
    open: Box<dyn Fn(&mut App)>,
    look: &Look,
    cx: &mut App,
) -> Option<AnyElement> {
    if full_screen || !cx.has_global::<Offers>() || !live::design(cx).shell.offer {
        return None;
    }
    let words = live::design(cx).shell.card.clone();
    let r = &look.roles;
    let m = &look.ui.menu;
    let g = |n: f32| look.g(n);
    let size = px(look.ui.kind.size);
    let wash = |a: f32| look.wash(a);
    let squircle = CornerShape::Continuous;
    let line = |glyph: &'static str, text: SharedString| {
        div()
            .h(g(m.row))
            .px(g(m.pad_x))
            .flex()
            .items_center()
            .gap(g(m.gap))
            .child(
                div()
                    .flex_none()
                    .size(g(m.icon))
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
            .h(g(m.row))
            .px(g(m.pad_x))
            .flex()
            .items_center()
            .rounded(g(m.radius))
            .corner_shape(squircle)
            .cursor_pointer()
            .hover(|d| d.bg(wash(m.hover)))
            .active(|d| d.bg(wash(m.press)))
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
        Card::Confirm { pane: on, .. } if on != Some(pane) => return None,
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
                        words.set_up,
                        true,
                        Box::new(move |cx| {
                            answer(&yes, Answer::Switched, cx);
                            ask(Some(pane), Job::Kit, cx)
                        }),
                    ))
                    .child(button("card-more", words.more, false, open))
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
            .left(g(m.margin))
            .right(g(m.margin))
            .bottom(g(m.margin))
            .occlude()
            .p(g(m.pad))
            .flex()
            .flex_col()
            .rounded(g(m.corner))
            .corner_shape(squircle)
            .backdrop(look.milk(m.milk))
            .text_size(size)
            .children(rows)
            .into_any_element(),
    )
}

/// The settings section Recommendations draws its rows in.
pub const RECOMMEND: &str = "shell/recommend";

/// Recommendations' rows: each tool with its icon, name, state and its one button; then "Set up all", or what it
/// will download and write while it waits for Go ahead. Help shows on hover.
pub fn recommendations(
    look: &Look,
    tip: impl Fn(String, &mut App) -> AnyView + Clone + 'static,
    cx: &mut App,
) -> Vec<AnyElement> {
    let Some(data) = kit::data_dir() else {
        return Vec::new();
    };
    let shell = live::design(cx).shell.clone();
    let words = &shell.card;
    let (r, m) = (&look.roles, &look.ui.menu);
    let g = |n: f32| look.g(n);
    let wash = |a: f32| look.wash(a);
    let button = |id: SharedString, label: String, main: bool, press: Box<dyn Fn(&mut App)>| {
        div()
            .id(id)
            .flex_none()
            .h(g(m.row))
            .px(g(m.pad_x))
            .flex()
            .items_center()
            .rounded(g(m.radius))
            .corner_shape(CornerShape::Continuous)
            .cursor_pointer()
            .hover(|d| d.bg(wash(m.hover)))
            .active(|d| d.bg(wash(m.press)))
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
    let line = |id: SharedString, glyph: AnyElement, text: SharedString| {
        div()
            .id(id)
            .h(g(m.row))
            .px(g(m.pad_x))
            .flex()
            .items_center()
            .gap(g(m.gap))
            .child(
                div()
                    .flex_none()
                    .size(g(m.icon))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(glyph),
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
    let rows = shell.recommend.iter().filter_map(|rec| {
        let tool = shell.tools.iter().find(|t| t.name == rec.tool)?.clone();
        let glyph = match rec.icon.strip_prefix("app:") {
            Some(app) => crate::programs::app_icon(app).map_or_else(
                || div().into_any_element(),
                |image| {
                    img(image)
                        .size_full()
                        .object_fit(ObjectFit::Contain)
                        .into_any_element()
                },
            ),
            None => icon(rec.icon.clone())
                .color(hsla(r.ink2))
                .into_any_element(),
        };
        let have = kit::have(&tool, &data);
        let (state, act) = match &have {
            kit::Have::Missing => (words.missing.clone(), Some((words.install.clone(), true))),
            kit::Have::Ours { version } if *version != tool.version => (
                words.update.replace("{version}", &tool.version),
                Some((words.install.clone(), true)),
            ),
            kit::Have::Ours { version } => (
                words.installed.replace("{version}", version),
                Some((words.remove.clone(), false)),
            ),
            kit::Have::Theirs { .. } => (words.theirs.clone(), None),
        };
        let (help, tip) = (rec.help.clone(), tip.clone());
        let press = act.map(|(label, install)| {
            let (tool, data) = (tool.clone(), data.clone());
            button(
                SharedString::from(format!("rec-act-{}", tool.name)),
                label,
                install,
                Box::new(move |cx: &mut App| {
                    let (tool, data) = (tool.clone(), data.clone());
                    work(
                        move || match install {
                            true => kit::install_tool(&tool, &data),
                            false => kit::remove_tool(&tool, &data),
                        },
                        cx,
                    )
                }),
            )
        });
        Some(
            line(
                SharedString::from(format!("rec-{}", tool.name)),
                glyph,
                rec.name.clone().into(),
            )
            .tooltip(move |_, cx| tip(help.clone(), cx))
            .child(div().flex_none().text_color(hsla(r.ink3)).child(state))
            .children(press)
            .into_any_element(),
        )
    });
    let card = cx.try_global::<Offers>().map_or(Card::Quiet, |o| o.card.clone());
    let foot: Vec<AnyElement> = match card {
        Card::Confirm {
            pane: None,
            job,
            plan,
        } => plan
            .into_iter()
            .map(|(what, path)| {
                line(
                    SharedString::from(format!("rec-plan-{what}")),
                    div().into_any_element(),
                    format!("{what}: {}", short(&path)).into(),
                )
                .into_any_element()
            })
            .chain([line("rec-go".into(), div().into_any_element(), "".into())
                .child(button(
                    "rec-go-button".into(),
                    words.go.clone(),
                    true,
                    Box::new(move |cx| run(job, cx)),
                ))
                .child(button(
                    "rec-cancel".into(),
                    words.cancel.clone(),
                    false,
                    Box::new(|cx| set(Card::Quiet, cx)),
                ))
                .into_any_element()])
            .collect(),
        Card::Working => vec![
            line(
                "rec-working".into(),
                div().into_any_element(),
                words.working.clone().into(),
            )
            .into_any_element(),
        ],
        Card::Failed(why) => vec![
            line(
                "rec-failed".into(),
                div().into_any_element(),
                words.failed.replace("{why}", &why).into(),
            )
            .into_any_element(),
        ],
        _ => vec![
            line("rec-all".into(), div().into_any_element(), "".into())
                .child(button(
                    "rec-all-button".into(),
                    words.set_up_all.clone(),
                    true,
                    Box::new(|cx| ask(None, Job::Kit, cx)),
                ))
                .into_any_element(),
        ],
    };
    rows.chain(foot).collect()
}
