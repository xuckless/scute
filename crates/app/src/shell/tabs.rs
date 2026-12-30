//! What a window does with its tabs and splits beyond drawing them: the palette's rows, typing in place (the palette,
//! a tab's new name), closing with a question when a program runs, reopening, splits by direction and weight, agents
//! waiting for an answer, and the state kept for the next start.

use super::{
    ACTIONS, Axis, Drag, Known, Over, Pick, SESSION, Scute, Shut, Split, Spot, TYPING, Tab,
    session_of,
};
use crate::live;
use crate::look::{caps, pressed};
use crate::menu::{Place, Row};
use crate::notify::{choices, tell};
use crate::palette::{Step, rank, type_into};
use crate::pane::{Keys, Opening, PaneEvent, TermPane};
use crate::programs::glyph;
use crate::restore::{Mode, Saved, SavedTab, State, real};
use parallax::gpui::WindowBounds;
use parallax::gpui::{
    AnyElement, App, Context, Entity, EntityId, KeyDownEvent, MouseMoveEvent, SharedString, Window,
    WindowId,
};
use scute_config::StartIn;
use scute_config::scee::{Dialect, quote_for};
use scute_session::{On, default_socket};
use scute_vt::Progress;
use std::sync::Mutex;

/// What a tab shows of its pane, a word in `STATES`: the program's own state, else its progress (OSC 9;4), else a
/// bell or notice not seen yet.
pub(super) fn state_of(p: &TermPane) -> &str {
    // The link's trouble first, then what the program says of itself.
    match &p.life {
        crate::pane::Life::Reconnecting(_) => return "reconnecting",
        crate::pane::Life::Closed(_) => return "gone",
        crate::pane::Life::Running | crate::pane::Life::Exited(_) => {}
    }
    if !p.status.state.is_empty() {
        return &p.status.state;
    }
    match (&p.progress, p.unread) {
        (Some(Progress::Busy(_)), _) => "working",
        (Some(Progress::Failed(_)), _) => "error",
        (Some(Progress::Paused(_)), _) => "blocked",
        (_, true) => "rang",
        _ => "",
    }
}

/// What each open window last saved, oldest first: the one state file holds them all.
static WINDOWS: Mutex<Vec<(WindowId, State)>> = Mutex::new(Vec::new());

/// One state of every window: the oldest one's shape with each one's tabs after it, and the folders of them all,
/// `folders` first, `most` of them.
fn merged(windows: &[(WindowId, State)], folders: &[String], most: usize) -> State {
    let mut all = windows.first().map(|(_, s)| s.clone()).unwrap_or_default();
    all.tabs = (windows.iter()).flat_map(|(_, s)| s.tabs.clone()).collect();
    let mut seen = std::collections::HashSet::new();
    all.folders = (folders.iter())
        .chain(windows.iter().flat_map(|(_, s)| &s.folders))
        .filter(|f| seen.insert(*f))
        .take(most)
        .cloned()
        .collect();
    all
}

impl Scute {
    /// A menu of ours, picking into `pick`; a press outside closes it (and the palette).
    pub(super) fn menu_panel(
        &self,
        rows: Vec<Row<Pick>>,
        place: Place,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (pick, close) = (cx.entity().downgrade(), cx.entity().downgrade());
        crate::menu::panel(
            "menu",
            &self.look,
            rows,
            place,
            move |p, window, cx| {
                let _ = pick.update(cx, |s, cx| s.pick(p, window, cx));
            },
            move |window, cx| {
                let _ = close.update(cx, |s, cx| s.open(Over::None, window, cx));
            },
        )
    }

    /// Opens the palette at `step` with `query` typed, or moves it there in the same panel.
    pub(super) fn palette(
        &mut self,
        step: Step,
        query: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let lit = 0;
        self.open(Over::Palette { step, query, lit }, window, cx)
    }

    /// Asks the active pane's Rex what it can make, then offers it in the palette.
    pub(super) fn new_block(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pane = self.focused(window, cx);
        let Some(rex) = pane.and_then(|p| p.read(cx).remote().cloned()) else {
            return crate::toast::say(cx, "noRex");
        };
        cx.spawn_in(window, async move |this, cx| {
            let made = rex.flavors().await;
            let _ = this.update_in(cx, |s, window, cx| match made {
                Ok(flavors) => {
                    s.flavors = flavors;
                    s.palette(Step::Block, String::new(), window, cx)
                }
                Err(e) => log::warn!("Rex: {e}"),
            });
        })
        .detach();
    }

    /// The folders the palette offers: the shown panes', then the recent ones.
    pub(super) fn known_folders(&self, cx: &App) -> Vec<String> {
        let mut seen = std::collections::HashSet::new();
        (self.tabs.iter().flat_map(|t| t.root.panes()))
            .map(|p| Self::folder(&p, cx))
            .chain(self.folders.iter().cloned())
            .filter(|f| !f.is_empty() && seen.insert(f.clone()))
            .collect()
    }

    /// Changes the active pane's folder, typed as a command at its prompt.
    pub(super) fn cd(&mut self, folder: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.focused(window, cx) else {
            return;
        };
        let dialect = Dialect::of(&p.read(cx).program());
        // Without `/d`, cmd stays on the drive it is on.
        let drive = match dialect {
            Dialect::Cmd => "/d ",
            Dialect::Posix | Dialect::Fish | Dialect::PowerShell => "",
        };
        // A quoted `~` is no home to a shell, so the folder goes out in full.
        let mut folder = real(folder).display().to_string();
        // A name that begins with a dash reads as an option (a lone `-` is the folder before, left as it is).
        if folder.starts_with('-') && folder.len() > 1 {
            folder.insert_str(0, "./");
        }
        let to = format!("{drive}{}", quote_for(dialect, &[folder]));
        let line = self.look.ui.palette.cd.replace("{}", &to);
        p.update(cx, |p, cx| p.put(&line, cx));
    }

    /// Every row the palette can show at `step`, before ranking: (what it reads, (icon, keys, pick)).
    pub(super) fn palette_rows(
        &self,
        step: Step,
        cx: &App,
    ) -> Vec<(String, (SharedString, String, Pick))> {
        match step {
            Step::Commands => self.command_rows(cx),
            Step::Folder => (self.known_folders(cx).into_iter())
                .map(|f| (f.clone(), ("terminal".into(), String::new(), Pick::Cd(f))))
                .collect(),
            Step::Block => (self.flavors.iter())
                .map(|f| {
                    let pick = Pick::Block(f.flavor.clone());
                    (f.title.clone(), ("split-right".into(), String::new(), pick))
                })
                .collect(),
        }
    }

    fn command_rows(&self, cx: &App) -> Vec<(String, (SharedString, String, Pick))> {
        let design = live::design(cx);
        let p = &self.look.ui.palette;
        // `palette.first` in its order, then the ones run lately, then the rest as `ACTIONS` has them.
        let place = |name: &str| {
            let first = p.first.iter().position(|n| n == name);
            let recent = self.recent.iter().position(|n| *n == name);
            first
                .or(recent.map(|r| p.first.len() + r))
                .unwrap_or(usize::MAX)
        };
        let mut ordered: Vec<_> = ACTIONS
            .iter()
            .filter(|(n, ..)| *n != "palette" && !TYPING.iter().any(|(t, _)| t == n))
            .collect();
        ordered.sort_by_key(|(n, ..)| place(n));
        let actions = ordered.into_iter().map(|(name, label, glyph, _)| {
            let own = self.look.ui.actions.get(*name);
            (
                own.map_or(*label, |a| &a.label).to_owned(),
                (
                    if p.icons {
                        own.map_or(*glyph, |a| &a.icon).to_owned().into()
                    } else {
                        SharedString::default()
                    },
                    caps(&self.chords, name).join(" "),
                    Pick::Act(name),
                ),
            )
        });
        let tabs = self.tabs.iter().map(|t| {
            let name = self.tab_name(t, cx);
            let sign = if p.icons {
                glyph(&self.look.ui.programs, &t.focused.read(cx).program())
            } else {
                SharedString::default()
            };
            (name, (sign, String::new(), Pick::Tab(t.id)))
        });
        let themes = design.themes.iter().enumerate().map(|(i, t)| {
            (
                p.theme.replace("{}", &t.name),
                (SharedString::default(), String::new(), Pick::Theme(i)),
            )
        });
        let commands = design.commands.iter().enumerate().map(|(i, (name, c))| {
            (
                c.does.clone(),
                (SharedString::default(), name.clone(), Pick::Type(i)),
            )
        });
        let folders = self.folders.iter().map(|f| {
            (
                p.folder.replace("{}", f),
                ("terminal".into(), String::new(), Pick::Folder(f.clone())),
            )
        });
        actions
            .chain(tabs)
            .chain(themes)
            .chain(commands)
            .chain(folders)
            .collect()
    }

    /// The palette's rows for its query, the lit one marked.
    pub(super) fn palette_menu(
        &self,
        step: Step,
        query: &str,
        lit: usize,
        cx: &App,
    ) -> Vec<Row<Pick>> {
        let p = &self.look.ui.palette;
        // Every match is ranked; `palette.rows` of them show, scrolled so the lit one is in view.
        let ranked = rank(query, self.palette_rows(step, cx), usize::MAX);
        let lit = lit.min(ranked.len().saturating_sub(1));
        let from = (lit + 1).saturating_sub(p.rows);
        let hints = Row::Hints(
            [(&p.change, "paletteShortcut"), (&p.run, "paletteRun")]
                .into_iter()
                .map(|(words, key)| (words.clone().into(), caps(&self.chords, key).join(" ")))
                .collect(),
        );
        let placeholder = match step {
            Step::Commands => &p.placeholder,
            Step::Folder => &p.go,
            Step::Block => &p.block,
        };
        let field = Row::Typed {
            icon: "search".into(),
            text: SharedString::from(query.to_owned()),
            placeholder: placeholder.clone().into(),
            caret: parallax::gpui::px(p.caret),
        };
        std::iter::once(field)
            .chain(ranked.into_iter().enumerate().skip(from).take(p.rows).map(
                |(i, (label, (glyph, keys, pick)))| {
                    let more = matches!(pick, Pick::Act(n) if p.more.iter().any(|m| m == n));
                    let row = Row::Item {
                        icon: glyph,
                        label: label.into(),
                        keys,
                        on: false,
                        lit: i == lit,
                        pick,
                    };
                    match more {
                        true => Row::More(Box::new(row)),
                        false => row,
                    }
                },
            ))
            .chain([Row::Line, hints])
            .collect()
    }

    /// A key while something is being typed: the typing table's keys, else a character into the text. Every key
    /// stays here; none reaches the terminal.
    pub(super) fn typed(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = &ev.keystroke;
        let press = pressed(k);
        let hit = self.chords.iter().find_map(|(name, c)| {
            let same = *c == press;
            same.then(|| TYPING.iter().find(|(t, _)| t == name))
                .flatten()
        });
        // Every state, written out: who hears the key.
        match &mut self.over {
            Over::None => return,
            // Their fields have the keys, and hear Escape and Enter themselves, one layer at a time.
            Over::Rename { .. } | Over::Sessions { .. } | Over::Prompt { field: Some(_), .. } => {
                return;
            }
            // A menu alone keeps only its own Close key; the rest go on to the terminal.
            Over::Commands
            | Over::Tab(_)
            | Over::Confirm(..)
            | Over::Prompt { field: None, .. } => match hit {
                Some((name, run)) if *name == "menuClose" => run(self, window, cx),
                Some(_) | None => return,
            },
            // Typed through the window: the table's keys, else a character into the text.
            Over::Palette { .. } | Over::Activity { .. } => match hit {
                Some((_, run)) => run(self, window, cx),
                None => {
                    let typed = (self.over.text()).is_some_and(|text| type_into(text, k));
                    if let (true, Over::Palette { lit, .. }) = (typed, &mut self.over) {
                        *lit = 0;
                    }
                }
            },
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// Opens the shortcuts section at the palette's lit action, recording its new chord.
    pub(super) fn change_shortcut(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Over::Palette { step, query, lit } = &self.over else {
            return;
        };
        let lit = rank(query, self.palette_rows(*step, cx), usize::MAX)
            .into_iter()
            .nth(*lit);
        self.open(Over::None, window, cx);
        let (label, name) = match lit {
            Some((label, (.., Pick::Act(name)))) => (label, name),
            Some(_) | None => {
                return self.settings(
                    crate::settings::Open::Page(crate::settings::SHORTCUTS),
                    window,
                    cx,
                );
            }
        };
        if self.settings.is_none() {
            self.settings(
                crate::settings::Open::Page(crate::settings::SHORTCUTS),
                window,
                cx,
            )
        }
        if let Some((s, _)) = &self.settings {
            s.update(cx, |s, cx| s.record(name, &label, window, cx))
        }
    }

    /// The typing table's `paletteRun`: picks the lit row, goes to the first tab the filter shows, or names the tab.
    pub(super) fn run_typed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match &self.over {
            Over::Palette { step, query, lit } => {
                let (step, typed) = (*step, query.trim().to_owned());
                let rows = rank(query, self.palette_rows(step, cx), usize::MAX);
                let at = (*lit).min(rows.len().saturating_sub(1));
                match rows.into_iter().nth(at) {
                    Some((_, (.., pick))) => self.pick(pick, window, cx),
                    None => {
                        self.open(Over::None, window, cx);
                        // A folder typed in full that isn't known yet.
                        if step == Step::Folder && !typed.is_empty() {
                            self.cd(&typed, window, cx)
                        }
                    }
                }
            }
            Over::Activity { query } => {
                let first = (self.tabs.iter())
                    .position(|t| crate::palette::score(query, &self.tab_name(t, cx)).is_some());
                self.open(Over::None, window, cx);
                if let Some(i) = first {
                    self.select(i, window, cx)
                }
            }
            // Enter is their fields' or nothing's.
            Over::None
            | Over::Rename { .. }
            | Over::Sessions { .. }
            | Over::Commands
            | Over::Tab(_)
            | Over::Confirm(..)
            | Over::Prompt { .. } => {}
        }
    }

    /// The keys back to the active pane.
    pub(super) fn refocus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(t) = self.tabs.get(self.active) {
            let pane = t.focused.clone();
            self.focus_pane(pane, window, cx);
        }
    }

    /// Moves the palette's lit row by `by`, within its matches.
    pub(super) fn move_lit(&mut self, by: isize, cx: &App) {
        let Over::Palette { step, query, lit } = &self.over else {
            return;
        };
        let count = rank(query, self.palette_rows(*step, cx), usize::MAX).len();
        let next = lit.saturating_add_signed(by).min(count.saturating_sub(1));
        if let Over::Palette { lit, .. } = &mut self.over {
            *lit = next;
        }
    }

    /// A tab's name: the one given by hand, else its focused pane's.
    pub(super) fn tab_name(&self, t: &Tab, cx: &App) -> String {
        t.name
            .clone()
            .unwrap_or_else(|| t.focused.read(cx).names().0)
    }

    /// The tab the question before `shut` hangs under; `None` when it is about more than a tab, or the tab is gone.
    pub(super) fn asked_under(&self, shut: &Shut) -> Option<u64> {
        match shut {
            Shut::Tab(id) | Shut::Others(id) => self.at(*id).map(|_| *id),
            Shut::Pane(id) => (self.tabs.iter())
                .find(|t| t.root.panes().iter().any(|p| p.entity_id() == *id))
                .map(|t| t.id),
            Shut::Session(_) | Shut::Window | Shut::App => None,
        }
    }

    /// What runs that `shut` would end, by its tab's or session's name; `None` when nothing does. Scute quitting ends
    /// this machine's own programs only: Rex keeps its.
    pub(super) fn running(&self, shut: &Shut, cx: &App) -> Option<String> {
        let ends = |t: &Tab, p: &Entity<TermPane>| match shut {
            Shut::Pane(id) => p.entity_id() == *id,
            Shut::Tab(id) => t.id == *id,
            Shut::Others(id) => t.id != *id,
            Shut::Session(of) => p.read(cx).remote().is_some_and(|r| session_of(r) == *of),
            Shut::Window => true,
            Shut::App => p.read(cx).remote().is_none(),
        };
        // Rex can't bring an ended session back, and what runs in it may not be on show here: it always counts.
        let ending = matches!(shut, Shut::Session(_));
        let tab = (self.tabs.iter())
            .find(|t| (t.root.panes().iter()).any(|p| ends(t, p) && (ending || p.read(cx).busy())))
            .map(|t| self.tab_name(t, cx));
        match shut {
            Shut::Session((_, id)) => (self.rex.iter().flat_map(|(_, rows)| rows))
                .find(|x| x.id == *id)
                .map(|x| x.label.clone())
                .or(tab),
            Shut::Pane(_) | Shut::Tab(_) | Shut::Others(_) | Shut::Window | Shut::App => tab,
        }
    }

    /// Whether `shut` asks first: only with `tabs.confirmClose` on, and something running there.
    pub(super) fn asks(&self, shut: &Shut, cx: &App) -> bool {
        self.look.ui.tabs.confirm_close && self.running(shut, cx).is_some()
    }

    /// Closes what `shut` names; with `ask`, first asks in place when it would end a program.
    pub(super) fn shut(
        &mut self,
        shut: Shut,
        ask: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if ask && self.asks(&shut, cx) {
            let at = window.mouse_position();
            return self.open(Over::Confirm(shut, at), window, cx);
        }
        match shut {
            Shut::Pane(id) => self.end_pane(id, window, cx),
            Shut::Session((socket, id)) => {
                let listed = (self.rex.iter()).map(|(link, _)| link.clone());
                let shown = (self.tabs.iter().flat_map(|t| t.root.panes()))
                    .filter_map(|p| p.read(cx).remote().map(|r| r.link.clone()));
                let link = listed.chain(shown).find(|l| l.socket() == socket);
                if let Some(link) = link {
                    self.end_session(link, id, window, cx)
                }
            }
            Shut::App => cx.quit(),
            Shut::Tab(id) => {
                if let Some(i) = self.at(id) {
                    self.close_tab(i, window, cx)
                }
            }
            Shut::Others(id) => {
                // From the last down, so each place still names its tab when its turn comes.
                let others: Vec<usize> = (self.tabs.iter().enumerate())
                    .filter(|(_, t)| t.id != id)
                    .map(|(j, _)| j)
                    .rev()
                    .collect();
                for j in others {
                    self.close_tab(j, window, cx);
                }
            }
            Shut::Window => {
                self.leave(window, cx);
                self.tabs.clear();
                window.remove_window();
            }
        }
    }

    pub(super) fn duplicate(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(mut saved) =
            (self.tabs.iter().find(|t| t.id == id)).map(|t| self.saved_tab(t, cx))
        {
            saved.panes = saved.panes.anew();
            self.open_saved(&saved, window, cx);
        }
    }

    /// A pane's folder as shown (`~/src`).
    fn folder(p: &Entity<TermPane>, cx: &App) -> String {
        p.read(cx).whereabouts().1
    }

    /// Where a new tab or split starts (`tabs.startIn`): the active pane's folder, or home (`None`). The folder may
    /// be on another machine, so it is not looked for here; a local shell given one that isn't there starts at home.
    pub(super) fn here(&self, window: &Window, cx: &App) -> Option<std::path::PathBuf> {
        match self.look.ui.tabs.start_in {
            StartIn::Here => self
                .focused(window, cx)
                .map(|p| Self::folder(&p, cx))
                .filter(|f| !f.is_empty())
                .map(|f| real(&f)),
            StartIn::Home => None,
        }
    }

    pub(super) fn saved_tab(&self, t: &Tab, cx: &App) -> SavedTab {
        fn save(s: &Split, cx: &App) -> Saved {
            match s {
                Split::Pane(p) => {
                    // Still opening: kept as it was, or a crash meanwhile would lose the shell it is on.
                    if let Some(saved) = p.read(cx).opening() {
                        return saved.clone();
                    }
                    let dir = Scute::folder(p, cx);
                    // Another machine's sessions are reached only once asked for.
                    match p.read(cx).remote() {
                        Some(r) if default_socket().is_some_and(|s| s == r.link.socket()) => {
                            Saved::Shell(dir, r.at.session.clone(), r.at.block.clone())
                        }
                        _ => Saved::Pane(dir),
                    }
                }
                Split::Run(axis, kids) => {
                    let kids = kids.iter().map(|(w, k)| (*w, save(k, cx))).collect();
                    match axis {
                        Axis::Across => Saved::Across(kids),
                        Axis::Down => Saved::Down(kids),
                    }
                }
            }
        }
        SavedTab {
            name: t.name.clone(),
            panes: save(&t.root, cx),
        }
    }

    /// Opens a saved tab: its panes in their folders, split as they were.
    pub(super) fn open_saved(
        &mut self,
        saved: &SavedTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        fn build(
            s: &Saved,
            me: &mut Scute,
            window: &mut Window,
            cx: &mut Context<Scute>,
        ) -> Option<Split> {
            let (axis, kids) = match s {
                Saved::Pane(dir) | Saved::Shell(dir, ..) => {
                    let running = match s {
                        Saved::Shell(_, session, block) => {
                            me.on_rex(default_socket(), session, On::Block(block.clone()))
                        }
                        Saved::Pane(_) | Saved::Across(_) | Saved::Down(_) | Saved::Whole(..) => {
                            None
                        }
                    };
                    // Its shell gone (closed, or the computer restarted), a new one starts where it was.
                    let folder = Some(real(dir)).filter(|d| !d.as_os_str().is_empty());
                    let backends = running.into_iter().chain(me.new_shell(folder)).collect();
                    let opening = Opening::first(backends, SESSION, s.clone());
                    return Some(Split::Pane(me.show(opening, window, cx)));
                }
                Saved::Across(kids) => (Axis::Across, kids),
                Saved::Down(kids) => (Axis::Down, kids),
                Saved::Whole(_, panes) => return build(panes, me, window, cx),
            };
            let kids: Vec<(f32, Split)> = kids
                .iter()
                .filter_map(|(w, k)| build(k, me, window, cx).map(|k| (*w, k)))
                .collect();
            match kids.len() {
                0 => None,
                1 => kids.into_iter().next().map(|(_, k)| k),
                _ => Some(Split::Run(axis, kids)),
            }
        }
        let Some(root) = build(&saved.panes, self, window, cx) else {
            return;
        };
        let Some(focused) = root.panes().into_iter().next() else {
            return;
        };
        self.next_tab += 1;
        self.tabs.push(Tab {
            id: self.next_tab,
            root,
            focused,
            zoomed: false,
            name: saved.name.clone(),
            muted: false,
        });
        self.select(self.tabs.len() - 1, window, cx);
    }

    /// The window as it is, for the next start (`restore`), with the folders worked in lately.
    pub(super) fn save(&mut self, window: &Window, cx: &App) {
        let mut folders: Vec<String> = self
            .tabs
            .iter()
            .flat_map(|t| t.root.panes())
            .map(|p| Self::folder(&p, cx))
            .chain(self.folders.iter().cloned())
            .filter(|f| !f.is_empty())
            .collect();
        let mut seen = std::collections::HashSet::new();
        folders.retain(|f| seen.insert(f.clone()));
        folders.truncate(self.look.ui.palette.folders);
        self.folders = folders.clone();
        let (at, mode) = match window.window_bounds() {
            WindowBounds::Windowed(b) => (b, Mode::Windowed),
            WindowBounds::Maximized(b) => (b, Mode::Maximized),
            WindowBounds::Fullscreen(b) => (b, Mode::Fullscreen),
        };
        let size = at.size;
        let now = State {
            window: Some([size.width.into(), size.height.into()]),
            mode,
            seen: Some(crate::settings::meta().welcome.newest().to_owned()),
            rail: Some(self.rail_w.into()),
            tabs: (self.tabs.iter())
                .map(|t| {
                    let mut saved = self.saved_tab(t, cx);
                    if let Some(session) = self.whole(t, cx) {
                        saved.panes = Saved::Whole(session, saved.panes.into());
                    }
                    saved
                })
                .collect(),
            active: self.active,
            folders,
        };
        let id = window.window_handle().window_id();
        let mut windows = WINDOWS.lock().unwrap_or_else(|e| e.into_inner());
        match windows.iter_mut().find(|(w, _)| *w == id) {
            Some((_, was)) => *was = now.clone(),
            None => windows.push((id, now.clone())),
        }
        merged(&windows, &now.folders, self.look.ui.palette.folders).save();
    }

    /// `window` is closed for good, so its tabs are not kept; the last one's are, for the next start. Says whether
    /// they were let go.
    pub(super) fn forget(&self, window: &Window) -> bool {
        let id = window.window_handle().window_id();
        let mut windows = WINDOWS.lock().unwrap_or_else(|e| e.into_inner());
        let others = windows.len() > 1;
        if others {
            windows.retain(|(w, _)| *w != id);
            merged(&windows, &self.folders, self.look.ui.palette.folders).save();
        }
        others
    }

    /// The panes of the active tab and the path from its root to the focused one.
    fn focused_path(&self, window: &Window, cx: &App) -> Option<(Entity<TermPane>, Vec<usize>)> {
        let at = self.focused(window, cx)?;
        let path = self.tabs.get(self.active)?.root.path_to(at.entity_id())?;
        Some((at, path))
    }

    /// The nearest pane from the focused one in a direction (`dx`, `dy` of -1, 0 or 1), by where they are on screen.
    pub(super) fn focus_toward(
        &mut self,
        dx: f32,
        dy: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(at) = self.stop(window, cx) else {
            return;
        };
        let spots = self.spots.borrow();
        let centre = |(p, keys): &(Entity<TermPane>, Keys)| {
            let spot = match keys {
                Keys::Terminal => Spot::Pane(p.entity_id()),
                Keys::Panel => Spot::Panel(p.entity_id()),
            };
            (spots.get(&spot)).map(|[x, y, w, h]| (x + w / 2., y + h / 2.))
        };
        let Some((cx0, cy0)) = centre(&at) else {
            return;
        };
        let best = (self.stops(cx).into_iter())
            .filter(|s| *s != at)
            .filter_map(|p| {
                let (x, y) = centre(&p)?;
                let (ax, ay) = (x - cx0, y - cy0);
                let along = ax * dx + ay * dy;
                (along > 0.).then(|| (along + 2. * (ax * dy + ay * dx).abs(), p))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, p)| p);
        drop(spots);
        if let Some((pane, keys)) = best {
            self.give(pane, keys, window, cx);
        }
    }

    /// Moves the focused pane's edge toward `toward` (+1 right or down, -1 left or up) along `axis` by `splits.step`.
    pub(super) fn grow_pane(
        &mut self,
        axis: Axis,
        toward: isize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((_, mut path)) = self.focused_path(window, cx) else {
            return;
        };
        let (step, least) = (self.look.ui.splits.step, self.look.ui.splits.least);
        let Some(t) = self.tabs.get_mut(self.active) else {
            return;
        };
        while let Some(i) = path.pop() {
            let Some((along, kids)) = t.root.run_at(&path) else {
                continue;
            };
            let Some(j) = i.checked_add_signed(toward).filter(|j| *j < kids.len()) else {
                continue;
            };
            if along != axis {
                continue;
            }
            let total: f32 = kids.iter().map(|(w, _)| *w).sum();
            let moved = (step * total).min(kids[j].0 - least * total).max(0.);
            kids[j].0 -= moved;
            kids[i].0 += moved;
            break;
        }
        self.keep_sizes(cx);
        cx.notify();
    }

    /// The gap after child `i` of the run at `path` follows the pointer.
    pub(super) fn drag_gap(
        &mut self,
        path: &[usize],
        i: usize,
        ev: &MouseMoveEvent,
        cx: &mut Context<Self>,
    ) {
        let least = self.look.ui.splits.least;
        let Some([x, y, w, h]) = self.spots.borrow().get(&Spot::Run(path.to_vec())).copied() else {
            return;
        };
        let Some(t) = self.tabs.get_mut(self.active) else {
            return;
        };
        let Some((axis, kids)) = t.root.run_at(path) else {
            return;
        };
        let (at, from, length) = match axis {
            Axis::Across => (f32::from(ev.position.x), x, w),
            Axis::Down => (f32::from(ev.position.y), y, h),
        };
        if i + 1 >= kids.len() || length <= 0. {
            return;
        }
        let total: f32 = kids.iter().map(|(w, _)| *w).sum();
        let before: f32 = kids[..i].iter().map(|(w, _)| *w).sum();
        let pair = kids[i].0 + kids[i + 1].0;
        let Some(want) = gap_share((at - from) / length * total - before, pair, least * total)
        else {
            return;
        };
        kids[i].0 = want;
        kids[i + 1].0 = pair - want;
        cx.notify();
    }

    /// The gap between `pane` and its `Aside` follows the pointer.
    pub(super) fn drag_aside(
        &mut self,
        pane: EntityId,
        ev: &MouseMoveEvent,
        cx: &mut Context<Self>,
    ) {
        let least = self.look.ui.splits.least;
        let spot = self.spots.borrow().get(&Spot::Aside(pane)).copied();
        let tab = self.tabs.get(self.active);
        let found = tab.and_then(|t| (t.root.panes().into_iter()).find(|p| p.entity_id() == pane));
        let (Some([x, y, w, h]), Some(pane)) = (spot, found) else {
            return;
        };
        pane.update(cx, |p, cx| {
            let Some(aside) = &mut p.aside else {
                return;
            };
            let want = match aside.axis {
                Axis::Across => (f32::from(ev.position.x) - x) / w,
                Axis::Down => (f32::from(ev.position.y) - y) / h,
            };
            if let Some(share) = gap_share(want, 1., least) {
                aside.share = share;
                cx.notify()
            }
        });
    }

    pub(super) fn equalize(&mut self, cx: &mut Context<Self>) {
        if let Some(t) = self.tabs.get_mut(self.active) {
            t.root.equalize();
        }
        self.keep_sizes(cx);
        cx.notify();
    }

    /// Trades the focused pane's place with the next one's.
    pub(super) fn swap(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(at) = self.focused(window, cx) else {
            return;
        };
        if let Some(t) = self.tabs.get_mut(self.active) {
            let panes = t.root.panes();
            let i = panes.iter().position(|p| *p == at).unwrap_or(0);
            if let Some(next) = panes.get((i + 1) % panes.len().max(1)).cloned()
                && next != at
            {
                t.root.swap(&at, &next);
                self.keep_swap(&at, &next, cx);
            }
        }
        cx.notify();
    }

    /// How long ago tab `i`'s state changed, short ("now", "46m", "2h", "3d" as `activity.ago` words it).
    pub(super) fn ago(&self, i: usize) -> String {
        let since = (self.tabs.get(i))
            .and_then(|t| self.known.get(&t.focused.entity_id()))
            .map_or(0, |k| k.since.elapsed().as_secs());
        let a = &self.look.ui.activity;
        // (seconds in the unit, its word), largest first; under a minute is `now`.
        let units = [(86_400, &a.days), (3_600, &a.hours), (60, &a.minutes)];
        units
            .into_iter()
            .find(|(n, _)| since >= *n)
            .map_or(a.now.clone(), |(n, w)| {
                w.replace("{}", &(since / n).to_string())
            })
    }

    /// An agent's choices in tab `i`: from what it said about itself, else from the screen's last rows.
    pub(super) fn choices(&self, i: usize, cx: &App) -> Vec<(String, String)> {
        let Some(t) = self.tabs.get(i) else {
            return Vec::new();
        };
        let p = t.focused.read(cx);
        let said = choices(p.status.message.lines());
        if !said.is_empty() {
            return said;
        }
        let rows = p.last_lines(self.look.ui.notify.choice_rows);
        choices(rows.iter().map(String::as_str))
    }

    /// Jumps to the next tab whose agent waits for you.
    pub(super) fn answer_next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let n = self.tabs.len();
        let next = (1..=n).map(|k| (self.active + k) % n.max(1)).find(|i| {
            (self.tabs.get(*i)).is_some_and(|t| state_of(t.focused.read(cx)) == "blocked")
        });
        if let Some(i) = next {
            self.select(i, window, cx);
            let query = String::new();
            self.open(Over::Activity { query }, window, cx)
        }
    }

    /// Whether the pane is in the tab that shows.
    pub(super) fn on_show(&self, pane: &Entity<TermPane>) -> bool {
        (self.tabs.get(self.active)).is_some_and(|t| t.root.panes().contains(pane))
    }

    /// A pane has news. The chrome draws again only when what it says of the pane changed, or it lists what every tab
    /// does. An agent now waiting tells you, when you can't see it.
    pub(super) fn hear(
        &mut self,
        pane: &Entity<TermPane>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(self.over, Over::Activity { .. }) {
            cx.notify();
        }
        let p = pane.read(cx);
        let was = self.known.get(&pane.entity_id());
        let state = state_of(p).to_owned();
        let now = Known {
            // When it last changed, for the activity menu's "46m".
            since: (was.filter(|k| k.state == state))
                .map_or_else(std::time::Instant::now, |k| k.since),
            state,
            message: p.status.message.clone(),
            name: p.names().0,
            program: p.program(),
        };
        if was == Some(&now) {
            return;
        }
        cx.notify();
        let waits = now.state == "blocked" && was.is_none_or(|k| k.state != "blocked");
        let (name, message) = (now.name.clone(), now.message.clone());
        self.known.insert(pane.entity_id(), now);
        let shown = window.is_window_active() && self.on_show(pane);
        let n = &self.look.ui.notify;
        let muted = (self.tabs.iter()).any(|t| t.muted && t.root.panes().contains(pane));
        if !muted && waits && !shown && n.desktop {
            let body = if message.is_empty() { name } else { message };
            let reply = n.reply.clone();
            tell(
                format!("tab-{}", pane.entity_id().as_u64()),
                &n.waiting,
                &body,
                Some(&reply),
                cx,
            );
            if n.attention {
                window.request_attention();
            }
        }
    }

    /// What a pane's program said: a bell, a notice, progress, a command that finished. Each tells you only when
    /// you can't see the pane (the window isn't in front or the tab isn't shown).
    pub(super) fn told(
        &mut self,
        pane: &Entity<TermPane>,
        news: &PaneEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(news, PaneEvent::Ended) {
            return self.drop_pane(pane, window, cx);
        }
        let shown = window.is_window_active() && self.on_show(pane);
        let muted = (self.tabs.iter()).any(|t| t.muted && t.root.panes().contains(pane));
        if muted {
            return cx.notify();
        }
        let n = self.look.ui.notify.clone();
        let id = format!("tab-{}", pane.entity_id().as_u64());
        let name = pane.read(cx).names().0;
        match news {
            PaneEvent::Bell if !shown && n.attention => window.request_attention(),
            PaneEvent::Notify { title, body } if !shown && n.desktop => {
                let title = if title.is_empty() { &name } else { title };
                tell(id, title, body, Some(&n.reply), cx)
            }
            PaneEvent::Finished(took)
                if !shown
                    && n.desktop
                    && n.finished_after > 0.
                    && took.as_secs_f32() >= n.finished_after =>
            {
                let body = n.finished.replace("{}", &took.as_secs().to_string());
                tell(id, &name, &body, None, cx)
            }
            // The rest reach here only to be left alone (the guarded rows above declined, or the
            // variant is window business, routed in `wire`, never told).
            PaneEvent::Bell
            | PaneEvent::Notify { .. }
            | PaneEvent::Finished(_)
            | PaneEvent::Progress(_)
            | PaneEvent::Run(_)
            | PaneEvent::Action(_)
            | PaneEvent::Opened
            | PaneEvent::Output
            | PaneEvent::Ended => {}
        }
        cx.notify()
    }

    /// A notification of ours was clicked or answered: show its tab, type the answer.
    pub(super) fn opened(
        &mut self,
        page: &str,
        reply: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let found = self.tabs.iter().enumerate().find_map(|(i, t)| {
            t.root
                .panes()
                .into_iter()
                .find(|p| format!("tab-{}", p.entity_id().as_u64()) == page)
                .map(|p| (i, p))
        });
        let Some((i, pane)) = found else {
            return;
        };
        window.activate_window();
        self.select(i, window, cx);
        self.focus_pane(pane.clone(), window, cx);
        if let Some(text) = reply {
            pane.update(cx, |p, cx| p.put(&format!("{text}\r"), cx));
        }
    }

    /// Opens the drag state for the rail or a gap.
    pub(super) fn start_drag(&mut self, drag: Drag, window: &mut Window, cx: &mut Context<Self>) {
        window.prevent_default();
        self.drag = Some(drag);
        cx.notify();
    }

    /// A tab dragged over tab `to` takes its place.
    pub(super) fn reorder(
        &mut self,
        from: usize,
        to: usize,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if from == to || from >= self.tabs.len() || to >= self.tabs.len() {
            return;
        }
        let tab = self.tabs.remove(from);
        self.tabs.insert(to, tab);
        self.active = match self.active {
            a if a == from => to,
            a if from < a && a <= to => a - 1,
            a if to <= a && a < from => a + 1,
            a => a,
        };
        self.keep_order(to, cx);
        self.save(window, cx);
        cx.notify();
    }

    /// The active pane, running on, in a tab of its own right after this one, on show: what a browser's "Open in New
    /// Tab" is to a link. A tab's only pane is there already.
    pub(super) fn pane_to_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (i, Some(pane)) = (self.active, self.focused(window, cx)) else {
            return;
        };
        if self.tabs[i].root.panes().len() == 1 {
            return;
        }
        if let Some(r) = self.followed_remote(window, cx) {
            let before = self.window_after(i, cx);
            let told = async move { r.to_window(before.as_deref()).await };
            return Self::tell_rex(told, cx);
        }
        let t = &mut self.tabs[i];
        t.root.remove(pane.entity_id());
        t.zoomed = false;
        if let Some(next) = t.root.panes().into_iter().next() {
            t.focused = next;
        }
        self.next_tab += 1;
        let tab = Tab {
            id: self.next_tab,
            root: Split::Pane(pane.clone()),
            focused: pane,
            zoomed: false,
            name: None,
            muted: self.tabs[i].muted,
        };
        self.tabs.insert(i + 1, tab);
        self.select(i + 1, window, cx);
        self.save(window, cx);
    }

    /// Tab `i` in a window of its own, its panes and sessions as they are; the last tab stays. A tab of a session
    /// opened whole takes the session's other tabs with it: one window follows a session.
    pub(super) fn move_to_window(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let session = |t: &Tab, cx: &App| {
            (t.root.panes().first()).and_then(|p| p.read(cx).remote().map(session_of))
        };
        let Some(tab) = self.tabs.get(i) else {
            return;
        };
        let (show, whole) = (
            tab.id,
            session(tab, cx).filter(|s| self.followed.contains_key(s)),
        );
        let goes: Vec<bool> = (self.tabs.iter())
            .map(|t| t.id == show || (whole.is_some() && session(t, cx) == whole))
            .collect();
        if goes.iter().all(|g| *g) {
            return;
        }
        // The tab on show stays on show: its place is one less for each that left before it.
        let on = self.active - goes[..self.active].iter().filter(|g| **g).count();
        let mut goes = goes.into_iter();
        let (tabs, stay): (Vec<Tab>, Vec<Tab>) = std::mem::take(&mut self.tabs)
            .into_iter()
            .partition(|_| goes.next() == Some(true));
        self.tabs = stay;
        self.forget_tabs();
        let followed = whole.and_then(|s| self.followed.remove_entry(&s));
        self.select(on.min(self.tabs.len() - 1), window, cx);
        let moved = super::Moved {
            tabs,
            followed: followed.into_iter().collect(),
            show,
        };
        super::window_for(State::beside(), Some(moved), cx);
    }

    /// Opens a new tab on the Rex block `at`, or a new session in `folder`.
    pub(super) fn tab_in(
        &mut self,
        at: Option<(std::path::PathBuf, String, Option<String>)>,
        folder: Option<std::path::PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pane = self.open_pane(at, folder, window, cx);
        self.next_tab += 1;
        self.tabs.push(Tab {
            id: self.next_tab,
            root: Split::Pane(pane.clone()),
            focused: pane,
            zoomed: false,
            name: None,
            muted: false,
        });
        self.select(self.tabs.len() - 1, window, cx);
    }

    pub(super) fn type_command(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let name = live::design(cx).commands.keys().nth(i).cloned();
        if let (Some(name), Some(p)) = (name, self.focused(window, cx)) {
            p.update(cx, |p, cx| p.put(&format!("{name} "), cx));
        }
    }

    pub(super) fn use_theme(&mut self, i: usize, cx: &mut Context<Self>) {
        let name = live::design(cx).themes.get(i).map(|t| t.name.clone());
        if let Some(name) = name
            && let Err(e) = live::set(cx, "ui/theme", name.into())
        {
            log::warn!("theme: {e}");
        }
    }
}

/// The weight a gap's first side takes when dragged to `want` within a `pair` of weights, each side keeping `least`.
/// A pair too small for two least shares (or a share that is no number) cannot move: `clamp` would panic.
fn gap_share(want: f32, pair: f32, least: f32) -> Option<f32> {
    (least.is_finite() && want.is_finite() && pair > 2. * least)
        .then(|| want.clamp(least, pair - least))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gap_drags_stay_inside_the_pair() {
        for (name, want, pair, least, got) in [
            ("inside", 0.4, 1., 0.1, Some(0.4)),
            ("past the start", -3., 1., 0.1, Some(0.1)),
            ("past the end", 9., 1., 0.1, Some(0.9)),
            ("a tiny pair", 0.01, 0.15, 0.1, None),
            ("just too small", 0.1, 0.2, 0.1, None),
            ("a zero pair", 0., 0., 0.1, None),
            ("no least", 0.5, 1., f32::NAN, None),
            ("no pointer", f32::NAN, 1., 0.1, None),
        ] {
            assert_eq!(gap_share(want, pair, least), got, "{name}");
        }
    }
}
