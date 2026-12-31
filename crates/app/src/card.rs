//! The shell kit's quiet row at the foot of a pane, on the menu's frost and in its rows: on a host's first connect it
//! says what was found and offers Starship and Sheldon (Switch / Not now, remembered per host); it shows the files
//! "Set up agents" will change before it changes them; it says when the kit is being set up or couldn't be. Never
//! over a full-screen program, never without the `Offers` global (the twin and tests don't install it), never when
//! `shell.json` `offer` is off.

pub mod rex;

use crate::controls::{self, Dress};
use crate::live::{self, Live};
use crate::look::{Look, Screen, hsla};
use parallax::gpui::prelude::FluentBuilder as _;
use parallax::gpui::{
    AnyElement, AnyView, App, BorrowAppContext as _, CornerShape, Div, Global, InteractiveElement,
    IntoElement, ObjectFit, ParentElement, SharedString, Stateful, StatefulInteractiveElement,
    Styled, StyledImage as _, Task, div, img,
};
use parallax::icons::icon;
use scute_config::{AgentsRow, Roles, RowUi, ShellKit};
use scute_kit::dotfile::{self, Line, Startup};
use scute_kit::{self as kit, Answer};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// How long the design rests before the shells' files are written from it.
const PAINT_AFTER: Duration = Duration::from_millis(300);

/// What the row is doing; one for the whole app. Every change goes through `Card::next`.
#[derive(Clone, Debug, PartialEq)]
enum Card {
    /// Offers the kit where it hasn't been answered; the only state a job starts from.
    Quiet,
    /// A job runs off the main thread; every button that starts one is inert until it ends.
    Working(Job),
    /// The last job failed, and why; it stays until dismissed.
    Failed(String),
}

/// What the card runs.
#[derive(Clone, Debug, PartialEq)]
pub enum Job {
    /// Every recommendation, and the shell setup's files.
    Kit,
    /// The kit taken away: shells started from now on are as they were.
    RemoveKit,
    Agents,
    RemoveAgents,
    /// The skill that tells agents what Scute can do, by itself.
    Skill,
    RemoveSkill,
    /// One recommended tool, by its name in `shell.json` `tools`.
    Install(String),
    RemoveTool(String),
    /// `scee`'s line into a shell's startup file, and out again.
    AddLine(Startup),
    RemoveLine(Startup),
}

/// What happens to the card.
#[derive(Clone, Debug, PartialEq)]
enum Event {
    Start(Job),
    Finished(Result<(), String>),
    Dismiss,
}

/// What the card's change asks for, beside the new state.
#[derive(Debug, PartialEq)]
enum Step {
    Nothing,
    Run(Job),
    /// A job ended: what was found on each host may be different now.
    Forget,
}

impl Card {
    /// Every (state, event) is written out here; add behaviour as a state or a row, never as a check around a call.
    fn next(self, ev: Event) -> (Card, Step) {
        match (self, ev) {
            // A press always does what it says: trying again is how a failure is left, too.
            (Card::Quiet | Card::Failed(_), Event::Start(job)) => {
                (Card::Working(job.clone()), Step::Run(job))
            }
            // One job at a time.
            (c @ Card::Working(_), Event::Start(_)) => (c, Step::Nothing),
            (Card::Working(_), Event::Finished(Ok(()))) => (Card::Quiet, Step::Forget),
            (Card::Working(_), Event::Finished(Err(why))) => (Card::Failed(why), Step::Forget),
            // Only a running job finishes.
            (c @ (Card::Quiet | Card::Failed(_)), Event::Finished(_)) => (c, Step::Nothing),
            (Card::Failed(_) | Card::Quiet, Event::Dismiss) => (Card::Quiet, Step::Nothing),
            (c @ Card::Working(_), Event::Dismiss) => (c, Step::Nothing),
        }
    }
}

/// The card and, per host, what was found there (`None` once nothing is to be offered).
pub struct Offers {
    card: Card,
    found: HashMap<String, Option<SharedString>>,
    /// The shells' files, about to be written after a change of the design.
    _paint: Task<()>,
}
impl Global for Offers {}

/// Starts the card and keeps Starship's palette in step with the theme.
pub fn follow(cx: &mut App) {
    cx.set_global(Offers {
        card: Card::Quiet,
        found: HashMap::new(),
        _paint: Task::ready(()),
    });
    cx.observe_global::<Live>(repaint).detach();
    // The first shell reads what this writes, so it is there before any window is.
    if let Some((shell, roles, data)) = painted(cx) {
        paint(&shell, &roles, &data);
        if let Some(home) = scute_config::store::home_dir() {
            let renew = async move {
                if let Err(e) = kit::renew_agents(&home, &data) {
                    log::warn!("the agents' files: {e}");
                }
            };
            cx.background_executor().spawn(renew).detach();
        }
    }
    repaint(cx);
}

/// The design changed: the palette follows, and what each host was offered is worked out again.
/// A slider held changes it many times a second, so the files are written once it rests, off the window's thread.
fn repaint(cx: &mut App) {
    let Some((shell, roles, data)) = painted(cx) else {
        return;
    };
    let rest = cx.background_executor().timer(PAINT_AFTER);
    let task = cx.background_executor().spawn(async move {
        rest.await;
        paint(&shell, &roles, &data);
        if let Err(e) = kit::replugin(&shell, &data) {
            log::warn!("shell plugins: {e}");
        }
    });
    cx.update_global::<Offers, _>(|o, _| {
        o.found.clear();
        o._paint = task
    });
}

/// Tells the sessions which shell and server the design prefers, and says what the shells' files are written from.
fn painted(cx: &App) -> Option<(ShellKit, Roles, PathBuf)> {
    let design = live::design(cx);
    scute_session::prefer(scute_session::Prefer {
        shell: design.shell.command.clone(),
        server: design.ui.rex.server.clone(),
        places: kit::rex::source(&design.shell.rex).map_or_else(Vec::new, |s| s.places.clone()),
    });
    let roles = Look::new(design, Screen::PLAIN).roles;
    let data = kit::data_dir()?;
    Some((design.shell.clone(), roles, data))
}

fn paint(shell: &ShellKit, roles: &Roles, data: &Path) {
    if let Err(e) = kit::repaint(shell, roles, data) {
        log::warn!("starship palette: {e}");
    }
}

/// The one place the card changes: the new state, then what it asks for, then a redraw.
fn go(ev: Event, cx: &mut App) {
    if !cx.has_global::<Offers>() {
        return;
    }
    let step = cx.update_global::<Offers, _>(|o, _| {
        let (card, step) = std::mem::replace(&mut o.card, Card::Quiet).next(ev);
        o.card = card;
        if step == Step::Forget {
            o.found.clear();
        }
        step
    });
    if let Step::Run(job) = step {
        work(job, cx)
    }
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

/// Runs `job` off the main thread, then tells the card how it went. Called only by `go`, as the card enters
/// `Working`.
fn work(job: Job, cx: &mut App) {
    let design = live::design(cx);
    let (shell, roles) = (design.shell.clone(), Look::new(design, Screen::PLAIN).roles);
    let (home, data) = (scute_config::store::home_dir(), kit::data_dir());
    let task = cx.background_executor().spawn(async move {
        let Some(data) = data else {
            return Err("no data folder".to_owned());
        };
        // Only the agents' setup writes in the home folder.
        let home = || {
            home.clone()
                .ok_or_else(|| std::io::Error::other("no home folder"))
        };
        let tool = |name: &str| {
            shell
                .tools
                .iter()
                .find(|t| t.name == name)
                .ok_or_else(|| std::io::Error::other(format!("no tool named {name}")))
        };
        match &job {
            Job::Kit => match kit::state(&data) {
                kit::State::Off => kit::switch(&data, true),
                kit::State::On | kit::State::Missing => kit::install(&shell, &roles, &data),
            },
            Job::RemoveKit => kit::uninstall(&data),
            Job::Agents => home().and_then(|h| kit::setup_agents(&h, &data)),
            Job::RemoveAgents => home().and_then(|h| kit::remove_agents(&h, &data)),
            Job::Skill => home().and_then(|h| kit::skill::add_skill(&h, &data)),
            Job::RemoveSkill => home().and_then(|h| kit::skill::remove_skill(&h, &data)),
            Job::Install(name) => tool(name).and_then(|t| kit::install_tool(t, &data)),
            Job::RemoveTool(name) => tool(name).and_then(|t| kit::remove_tool(t, &data)),
            Job::AddLine(startup) => startup.add(),
            Job::RemoveLine(startup) => startup.remove(),
        }
        .map_err(|e| e.to_string())
    });
    cx.spawn(async move |cx| {
        let done = task.await;
        cx.update(|cx| go(Event::Finished(done), cx))
    })
    .detach();
}

/// Installs the kit (or turns an installed one back on). The click that calls this is the person's consent.
pub fn set_up(cx: &mut App) {
    run(Job::Kit, cx)
}

/// Removes the kit; shells started from now on are as they were.
pub fn remove(cx: &mut App) {
    run(Job::RemoveKit, cx)
}

/// Starts `job` when nothing else runs; the card says how it goes.
pub fn run(job: Job, cx: &mut App) {
    go(Event::Start(job), cx)
}

/// The row for this pane, if it has one. `full_screen` is a program holding the alternate screen.
pub fn row(
    host: &str,
    full_screen: bool,
    open: Box<dyn Fn(&mut App)>,
    look: &Look,
    cx: &mut App,
) -> Option<AnyElement> {
    if full_screen || !cx.has_global::<Offers>() {
        return None;
    }
    let words = live::design(cx).shell.card.clone();
    let r = &look.roles;
    let m = &look.ui.menu;
    let g = |n: f32| look.g(n);
    let size = look.text();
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
                    .flex_initial()
                    .min_w_0()
                    .truncate()
                    .text_color(hsla(r.ink))
                    .child(text),
            )
    };
    let button = |id: &'static str, label: String, main: bool, press: Box<dyn Fn(&mut App)>| {
        crate::controls::plain(id, look, label, main).on_click(move |_, _, cx| {
            cx.stop_propagation();
            press(cx)
        })
    };
    let card = cx.global::<Offers>().card.clone();
    let rows: Vec<AnyElement> = match card {
        Card::Working(_) => vec![line("package", words.working.into()).into_any_element()],
        Card::Failed(why) => vec![
            line("package", words.failed.replace("{why}", &why).into())
                .child(button(
                    "card-ok",
                    words.later,
                    false,
                    Box::new(|cx| go(Event::Dismiss, cx)),
                ))
                .into_any_element(),
        ],
        Card::Quiet if !live::design(cx).shell.offer => return None,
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
                            run(Job::Kit, cx)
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
            .max_w_full()
            .bottom(g(m.margin))
            .occlude()
            .p(g(m.pad))
            .flex()
            .flex_col()
            .rounded(g(m.corner))
            .corner_shape(squircle)
            .backdrop(look.milk(m.milk))
            .shadow(look.shadows().md)
            .text_size(size)
            .children(rows)
            .into_any_element(),
    )
}

/// The settings page Recommendations are on.
pub const RECOMMEND: &str = "shell";

/// Which of Recommendations' rows to draw.
#[derive(Clone, Copy, Debug)]
pub enum Cards<'a> {
    /// The tools named (`shell.json` `recommend`), with "Set up all" under them.
    Tools(&'a [String]),
    /// The agents' row alone (the welcome's agents step).
    Agents,
    /// The agents' skill, under their row.
    Skill,
    /// A row for each shell's startup file that `scee`'s line can go in.
    Lines,
}

/// A row up to its name: in the names' column on a page; in the welcome after its icon, and what the row says or offers
/// then stands at the card's far edge.
fn named(
    id: SharedString,
    look: &Look,
    (dress, ui): (Dress, &RowUi),
    glyph: AnyElement,
    text: SharedString,
) -> Stateful<Div> {
    let row = controls::line(id, look, ui);
    let name = div().text_color(hsla(look.roles.ink)).child(text.clone());
    match dress {
        Dress::Page => row.child(name.flex_none().w(look.g(ui.name))),
        Dress::Welcome => row
            .child(
                div()
                    .flex_none()
                    .size(look.g(4.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(glyph),
            )
            // A row with no name says something of the one above, from where its name starts.
            .when(!text.is_empty(), |d| {
                d.child(name.flex_1().min_w_0().truncate())
            }),
    }
}

/// Recommendations' rows, among the settings' own: each tool (or agents) with its name, state and its one button; then
/// "Set up all" under the tools, or how the job under way is going. Help shows on hover. On a page they are plain rows;
/// the welcome gives each its icon.
pub fn recommendations(
    look: &Look,
    (dress, ui): (Dress, &RowUi),
    tip: impl Fn(String, &mut App) -> AnyView + Clone + 'static,
    cards: Cards,
    cx: &mut App,
) -> Vec<AnyElement> {
    let Some(data) = kit::data_dir() else {
        return Vec::new();
    };
    let shell = live::design(cx).shell.clone();
    let words = &shell.card;
    let r = &look.roles;
    let card = cx
        .try_global::<Offers>()
        .map_or(Card::Quiet, |o| o.card.clone());
    // A job starts only from a quiet card: while one runs or a failure waits, the buttons that start one are inert.
    let ready = card == Card::Quiet;
    let button = |id: SharedString, label: String, main: bool, press: Box<dyn Fn(&mut App)>| {
        controls::pressed(id, look, (label, main), press)
            .when(!ready, |d| d.text_color(hsla(r.ink3)).cursor_default())
    };
    // The dismiss button stays live in every state: `Card::next` decides what a press does.
    let dismiss = |id: SharedString| {
        let press = Box::new(|cx: &mut App| go(Event::Dismiss, cx));
        controls::pressed(id, look, (words.later.clone(), false), press)
    };
    let line = |id: SharedString, glyph: AnyElement, text: SharedString| match dress {
        Dress::Page if text.is_empty() => controls::line(id, look, ui),
        Dress::Page | Dress::Welcome => named(id, look, (dress, ui), glyph, text),
    };
    let facts = facts(&shell, &data, cards);
    // Set up all has something to do while the kit is not on, or a row still offers to install.
    let left = kit::state(&data) != kit::State::On
        || (facts.iter()).any(|(.., act)| matches!(act, Some((_, true, _))));
    let rows = facts
        .into_iter()
        .map(|(id, glyph, name, help, state, act)| {
            let glyph = match glyph.strip_prefix("app:") {
                Some(app) => crate::programs::app_icon(app).map_or_else(
                    || div().into_any_element(),
                    |image| {
                        img(image)
                            .size_full()
                            .object_fit(ObjectFit::Contain)
                            .into_any_element()
                    },
                ),
                None => icon(SharedString::from(glyph))
                    .color(hsla(r.ink2))
                    .into_any_element(),
            };
            let tip = tip.clone();
            // In the welcome a row says how it is, or what to press: never both.
            let (state, act) = match (dress, act) {
                (Dress::Welcome, Some((label, true, job))) => (None, Some((label, true, job))),
                (Dress::Welcome, Some((_, false, _)) | None) => (Some(state), None),
                (Dress::Page, act) => (Some(state), act),
            };
            let press = act.map(|(label, main, job)| {
                button(
                    SharedString::from(format!("rec-act-{id}")),
                    label,
                    main,
                    Box::new(move |cx: &mut App| run(job.clone(), cx)),
                )
            });
            line(SharedString::from(format!("rec-{id}")), glyph, name.into())
                .tooltip(move |_, cx| tip(help.clone(), cx))
                .children(state.map(|s| {
                    div()
                        .flex_initial()
                        .min_w_0()
                        .truncate()
                        .text_color(hsla(r.ink3))
                        .child(s)
                }))
                .children(press)
                .into_any_element()
        });
    let foot: Vec<AnyElement> = match (card, cards) {
        (Card::Working(_), Cards::Tools(_) | Cards::Agents) => vec![
            line(
                "rec-working".into(),
                div().into_any_element(),
                words.working.clone().into(),
            )
            .into_any_element(),
        ],
        (Card::Failed(why), Cards::Tools(_) | Cards::Agents) => vec![
            line(
                "rec-failed".into(),
                div().into_any_element(),
                words.failed.replace("{why}", &why).into(),
            )
            .child(dismiss("rec-failed-dismiss".into()))
            .into_any_element(),
        ],
        (Card::Quiet, Cards::Tools(_)) if left => vec![
            line(
                "rec-all".into(),
                div().into_any_element(),
                match dress {
                    Dress::Page => "".into(),
                    Dress::Welcome => words.all.clone().into(),
                },
            )
            .child(button(
                "rec-all-button".into(),
                words.set_up_all.clone(),
                false,
                Box::new(|cx| run(Job::Kit, cx)),
            ))
            .into_any_element(),
        ],
        (Card::Quiet, Cards::Tools(_) | Cards::Agents | Cards::Skill | Cards::Lines) => Vec::new(),
        // A job's news is told once, under the tools.
        (Card::Working(_) | Card::Failed(_), Cards::Skill | Cards::Lines) => Vec::new(),
    };
    rows.chain(foot).collect()
}

/// A row as (id, icon, name, help, state, its button: words, whether it is the main one, the job it runs).
type Facts = (
    String,
    String,
    String,
    String,
    String,
    Option<(String, bool, Job)>,
);

/// What each of Recommendations' rows says now.
fn facts(shell: &ShellKit, data: &Path, cards: Cards) -> Vec<Facts> {
    let words = &shell.card;
    match cards {
        Cards::Tools(names) => names
            .iter()
            .filter_map(|name| {
                let rec = shell.recommend.iter().find(|r| r.tool == *name)?;
                let tool =
                    (shell.tools.iter()).find(|t| t.name == *name && kit::within_reach(t, data))?;
                let install = |state: String| {
                    let job = Job::Install(tool.name.clone());
                    (state, Some((words.install.clone(), true, job)))
                };
                let (state, act) = match kit::have(tool, data) {
                    kit::Have::Missing => install(words.missing.clone()),
                    kit::Have::Ours { version } if version != tool.version => {
                        install(words.update.replace("{version}", &tool.version))
                    }
                    kit::Have::Ours { version } => (
                        words.installed.replace("{version}", &version),
                        Some((
                            words.remove.clone(),
                            false,
                            Job::RemoveTool(tool.name.clone()),
                        )),
                    ),
                    kit::Have::Theirs { .. } => (words.theirs.clone(), None),
                };
                Some((
                    tool.name.clone(),
                    rec.icon.clone(),
                    rec.name.clone(),
                    rec.help.clone(),
                    state,
                    act,
                ))
            })
            .collect(),
        // Each is there while its file is: the status hook, the skill's real copy.
        Cards::Agents => vec![switched(
            ("agents", &shell.agents, data.join(kit::HOOK_FILE)),
            (&words.set_up, Job::Agents),
            (&words.remove, Job::RemoveAgents),
        )],
        Cards::Skill => vec![switched(
            ("skill", &shell.skill, data.join(kit::skill::SKILL_DIR)),
            (&words.add, Job::Skill),
            (&words.remove, Job::RemoveSkill),
        )],
        Cards::Lines => lines(shell),
    }
}

/// The row of something that is here while `file` is, and the button that adds or takes it away.
fn switched(
    (id, row, file): (&str, &AgentsRow, PathBuf),
    add: (&str, Job),
    remove: (&str, Job),
) -> Facts {
    let here = file.exists();
    let (state, (label, job)) = match here {
        true => (&row.on, remove),
        false => (&row.off, add),
    };
    (
        id.into(),
        row.icon.clone(),
        row.name.clone(),
        row.help.clone(),
        state.clone(),
        Some((label.to_owned(), !here, job)),
    )
}

/// A path as a person writes it, with `~` for their home.
fn short(path: &Path) -> String {
    let home = scute_config::store::home_dir();
    match home.and_then(|h| path.strip_prefix(h).ok().map(Path::to_path_buf)) {
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    }
}

/// The startup files' rows: what each has of `scee`'s line, and the one button that changes it.
fn lines(shell: &ShellKit) -> Vec<Facts> {
    let words = &shell.line;
    let env = |k: &str| std::env::var(k).ok();
    let scee = scute_config::store::program("scee").is_some();
    dotfile::startups(&env)
        .into_iter()
        .map(|startup| {
            let file = short(&startup.file);
            let say = |text: &str| {
                text.replace("{file}", &file)
                    .replace("{line}", startup.line)
            };
            let press = |label: &str, main, job| Some((label.to_owned(), main, job));
            let (state, act) = match startup.state() {
                Ok(Line::Absent) if scee => (
                    say(&words.adds),
                    press(&words.add, true, Job::AddLine(startup.clone())),
                ),
                Ok(Line::Absent) => (words.missing.clone(), None),
                Ok(Line::Ours) => (
                    say(&words.added),
                    press(&shell.card.remove, false, Job::RemoveLine(startup.clone())),
                ),
                Ok(Line::Theirs) => (say(&words.theirs), None),
                Err(_) => (say(&words.broken), None),
            };
            let id = startup.kit.id();
            let name = shell.names.get(id).cloned().unwrap_or_else(|| id.into());
            (
                format!("line-{id}"),
                "terminal".to_owned(),
                name,
                words.help.clone(),
                state,
                act,
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn card_life() {
        let (quiet, failed) = (Card::Quiet, Card::Failed("disk full".into()));
        let busy = |job: Job| Card::Working(job);
        let ok = Event::Finished(Ok(()));
        let err = Event::Finished(Err("no network".into()));
        let start = |job: Job| Event::Start(job);
        // One row per (state, event): (name, state, event, next state, step).
        let table = [
            (
                "quiet starts a job",
                quiet.clone(),
                start(Job::Kit),
                busy(Job::Kit),
                Step::Run(Job::Kit),
            ),
            (
                "quiet starts a tool",
                quiet.clone(),
                start(Job::Install("starship".into())),
                busy(Job::Install("starship".into())),
                Step::Run(Job::Install("starship".into())),
            ),
            (
                "working refuses a second job",
                busy(Job::Kit),
                start(Job::RemoveTool("sheldon".into())),
                busy(Job::Kit),
                Step::Nothing,
            ),
            (
                "working refuses the same job",
                busy(Job::Agents),
                start(Job::Agents),
                busy(Job::Agents),
                Step::Nothing,
            ),
            (
                "failed starts the next job",
                failed.clone(),
                start(Job::Kit),
                busy(Job::Kit),
                Step::Run(Job::Kit),
            ),
            (
                "working ends well",
                busy(Job::RemoveKit),
                ok.clone(),
                quiet.clone(),
                Step::Forget,
            ),
            (
                "working ends badly",
                busy(Job::Kit),
                err.clone(),
                Card::Failed("no network".into()),
                Step::Forget,
            ),
            (
                "quiet ignores a stray end",
                quiet.clone(),
                ok.clone(),
                quiet.clone(),
                Step::Nothing,
            ),
            (
                "quiet ignores a stray failure",
                quiet.clone(),
                err.clone(),
                quiet.clone(),
                Step::Nothing,
            ),
            (
                "failed ignores a stray end",
                failed.clone(),
                ok.clone(),
                failed.clone(),
                Step::Nothing,
            ),
            (
                "failed ignores a stray failure",
                failed.clone(),
                err.clone(),
                failed.clone(),
                Step::Nothing,
            ),
            (
                "failed is dismissed",
                failed.clone(),
                Event::Dismiss,
                quiet.clone(),
                Step::Nothing,
            ),
            (
                "quiet stays on dismiss",
                quiet.clone(),
                Event::Dismiss,
                quiet.clone(),
                Step::Nothing,
            ),
            (
                "working can't be dismissed",
                busy(Job::RemoveAgents),
                Event::Dismiss,
                busy(Job::RemoveAgents),
                Step::Nothing,
            ),
        ];
        for (name, state, ev, want, step) in table {
            assert_eq!(state.next(ev), (want, step), "{name}");
        }
    }
}
