//! What is open over the window and how it changes (`Scute::open`), the rows of each menu, and what a picked row
//! does.

use super::{
    ACTIONS, Ask, Axis, End, Held, Menu, Over, Pick, Reached, RexSession, Scute, Shut, Tab,
    state_of,
};
use crate::field::{Field, FieldEvent, Ground};
use crate::live;
use crate::look::caps;
use crate::menu::{Row, Tail};
use crate::programs::glyph;
use crate::settings::Open;
use parallax::gpui::{
    App, AppContext as _, Context, Pixels, Point, SharedString, Window, point, px,
};
use scute_config::Host;
use scute_session::{Link, SessionRow, reach, rex_installed, start_rex};
use std::path::PathBuf;

/// Rex's item pictures we draw with our own icons; the rest go without.
const PROMPT_ICONS: [&str; 5] = ["terminal", "globe", "branch", "code", "package"];

/// A plain row to pick: no icon, its words, its keys and whether it is the current choice.
fn row(label: &str, on: bool, keys: String, pick: Pick) -> Row<Pick> {
    Row::Item {
        icon: SharedString::default(),
        label: label.to_owned().into(),
        keys,
        on,
        lit: false,
        pick,
    }
}

impl Scute {
    /// The menu on show, as its rows and its hanging need it; a tab's menu whose tab is gone shows nothing.
    pub(super) fn menu(&self) -> Option<Menu> {
        match &self.over {
            Over::None | Over::Palette { .. } | Over::Rename { .. } => None,
            Over::Activity { .. } => Some(Menu::Activity),
            Over::Sessions { .. } => Some(Menu::Sessions),
            Over::Commands => Some(Menu::Commands),
            Over::Tab(id) => self.at(*id).map(|_| Menu::Tab(*id)),
            Over::Confirm(..) => Some(Menu::Confirm),
            Over::Prompt { .. } => Some(Menu::Prompt),
        }
    }

    /// The one way what is open over the window changes. What was open leaves properly: a Rex question not answered
    /// is answered "cancelled", a field goes with its state. The keys go to the new state's field when it has one,
    /// else back to the terminal (the palette and the filter are typed through the window, `typed`).
    pub(super) fn open(&mut self, over: Over, window: &mut Window, cx: &mut Context<Self>) {
        self.answer(serde_json::json!({ "cancelled": true }), cx);
        self.settings = None;
        self.over = over;
        match &self.over {
            Over::Sessions { field, .. }
            | Over::Rename { field, .. }
            | Over::Prompt {
                field: Some((field, _)),
                ..
            } => window.focus(&field.read(cx).focus.clone(), cx),
            Over::None
            | Over::Palette { .. }
            | Over::Activity { .. }
            | Over::Commands
            | Over::Tab(_)
            | Over::Confirm(..)
            | Over::Prompt { field: None, .. } => self.refocus(window, cx),
        }
        cx.notify()
    }

    /// Why the sessions menu's last try failed, shown in it while it is open.
    pub(super) fn fail(&mut self, why: Option<String>) {
        if let Over::Sessions { error, .. } = &mut self.over {
            *error = why;
        }
    }

    /// Names tab `id` in its place, its name picked whole so typing takes it over. Enter or a press anywhere else keeps
    /// what is typed; Escape leaves the name as it was.
    pub(super) fn rename(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(t) = self.tabs.iter().find(|t| t.id == id) {
            let (tab, was, look) = (t.id, self.tab_name(t, cx), self.look.clone());
            let field = cx.new(|cx| {
                let mut field = Field::new(&was, "", look, cx);
                field.ground = Ground::Bare;
                field.select_all(cx);
                field
            });
            let focus = field.read(cx).focus.clone();
            let _events = [
                cx.subscribe_in(&field, window, |s, _, ev, window, cx| match ev {
                    FieldEvent::Change => cx.notify(),
                    FieldEvent::Submit => s.take_name(window, cx),
                    FieldEvent::Cancel => s.open(Over::None, window, cx),
                }),
                cx.on_blur(&focus, window, Self::take_name),
            ];
            let over = Over::Rename {
                tab,
                was,
                field,
                _events,
            };
            self.open(over, window, cx)
        }
    }

    /// The tab being named takes what was typed, and none of its own when that is empty: its program names it then. A
    /// name left as it was changes nothing.
    pub(super) fn take_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Over::Rename {
            tab, was, field, ..
        } = &self.over
        else {
            return;
        };
        let text = field.read(cx).text().trim().to_owned();
        if let Some(i) = self.at(*tab).filter(|_| text != *was) {
            self.tabs[i].name = Some(text).filter(|n| !n.is_empty());
            self.keep_name(i, cx);
        }
        self.open(Over::None, window, cx)
    }

    pub(super) fn act(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        match ACTIONS.iter().find(|(n, ..)| *n == name) {
            Some((.., run)) => run(self, window, cx),
            None => log::warn!("no action is called {name}"),
        }
    }

    /// A menu's rows, from what's true now.
    pub(super) fn menu_rows(&self, menu: Menu, cx: &App) -> Vec<Row<Pick>> {
        match menu {
            Menu::Sessions => self.sessions_rows(cx),
            Menu::Activity => self.activity_rows(cx),
            Menu::Commands => (self.look.ui.menu.commands.iter())
                .filter_map(|name| self.action_row(name))
                .collect(),
            Menu::Tab(id) => self.tab_rows(id),
            Menu::Confirm => self.confirm_rows(cx),
            Menu::Prompt => self.prompt_rows(),
        }
    }

    /// The row of action `name`, in its words and icon (`ui.json` `actions`) with its keys.
    fn action_row(&self, name: &str) -> Option<Row<Pick>> {
        ACTIONS
            .iter()
            .find(|(n, ..)| *n == name)
            .map(|(name, label, glyph, _)| {
                let own = self.look.ui.actions.get(*name);
                (
                    name,
                    own.map_or(*label, |a| &a.label),
                    own.map_or(*glyph, |a| &a.icon),
                )
            })
            .map(|(name, label, glyph)| Row::Item {
                icon: glyph.to_owned().into(),
                label: label.to_owned().into(),
                keys: caps(&self.chords, name).join(" "),
                on: false,
                lit: false,
                pick: Pick::Act(name),
            })
    }

    /// The sessions menu: its field, why the last try failed, this server's sessions and each listed machine's, what
    /// to make, and where the tabs sit.
    fn sessions_rows(&self, cx: &App) -> Vec<Row<Pick>> {
        let m = &self.look.ui.menu;
        let on_rex = self
            .tabs
            .iter()
            .flat_map(|t| t.root.panes())
            .any(|p| p.read(cx).via() == "rex");
        let head = if on_rex { &m.on_rex } else { &m.on_computer };
        let w = &self.look.ui.rex.words;
        let open = &self.open_sessions(cx);
        let Over::Sessions {
            ask: asking,
            field: typed,
            error,
            ..
        } = &self.over
        else {
            return Vec::new();
        };
        let filter = match asking {
            Ask::Filter => typed.read(cx).text().to_lowercase(),
            Ask::AddHost | Ask::RenameSession(_) | Ask::RenameHost(_) => String::new(),
        };
        let shown = |label: &str| label.to_lowercase().contains(&filter);
        let field =
            matches!(asking, Ask::Filter | Ask::AddHost).then(|| Row::Field(typed.clone().into()));
        let error = error.clone().map(|e| Row::Head(e.into()));
        let listed = self.rex.as_ref().map(|(link, _)| link.socket());
        let sessions = (self.rows().iter().enumerate())
            .filter(|(_, x)| shown(&x.label))
            .map(|(i, x)| {
                let on = (open.iter()).any(|(s, id)| Some(s.as_path()) == listed && *id == x.id);
                self.session_row(i, x, on)
            });
        let hosts =
            (self.look.ui.rex.hosts.iter()).flat_map(|host| self.host_rows(host, &shown, open));
        // The ones of the ssh config that aren't listed yet.
        let listed_already = |name: &String| {
            let at = format!("ssh://{name}");
            self.look.ui.rex.hosts.iter().any(|h| h.endpoint == at)
        };
        let mut saved = (self.saved_hosts.iter())
            .filter(|n| shown(n) && !listed_already(n))
            .map(|n| row(n, false, String::new(), Pick::Saved(n.clone())))
            .peekable();
        let saved_head = (saved.peek()).map(|_| [Row::Line, Row::Head(w.saved.clone().into())]);
        // Without Rex here: start it when it is installed, else say sessions run here and offer it.
        let offer = |icon: &'static str, label: &str, pick| Row::Item {
            icon: icon.into(),
            label: label.to_owned().into(),
            keys: String::new(),
            on: false,
            lit: false,
            pick,
        };
        let missing = (!on_rex && self.server(cx).is_none()).then(|| match rex_installed() {
            true => vec![offer("play", &w.start, Pick::StartRex)],
            false => vec![
                Row::Head(w.missing.clone().into()),
                offer("package", &w.install, Pick::InstallRex),
            ],
        });
        field
            .into_iter()
            .chain(error)
            .chain([Row::Head(head.clone().into())])
            .chain(sessions)
            .chain((!self.look.ui.rex.hosts.is_empty()).then_some(Row::Line))
            .chain(hosts)
            .chain(saved_head.into_iter().flatten())
            .chain(saved)
            .chain([Row::Line])
            .chain(
                ["newSession", "addHost"]
                    .into_iter()
                    .filter_map(|n| self.action_row(n)),
            )
            .chain(missing.into_iter().flatten())
            .chain([Row::Line])
            .chain(m.sessions.iter().filter_map(|n| self.action_row(n)))
            .chain([Row::Line])
            .chain(m.places.iter().map(|place| {
                row(
                    &place.label,
                    self.side == place.side,
                    String::new(),
                    Pick::Place(place.side),
                )
            }))
            .collect()
    }

    /// Session `x` of this server's, the `i`th: its keys, its small menu and its cross; its name in a field while it
    /// is being renamed.
    fn session_row(&self, i: usize, x: &SessionRow, open: bool) -> Row<Pick> {
        let of_server = self.rex.as_ref().map(|(link, _)| link.socket().to_owned());
        if let Some(socket) = of_server.clone()
            && let Some(field) = self.renaming(&Ask::RenameSession((socket, x.id.clone())))
        {
            return field;
        }
        let w = &self.look.ui.rex.words;
        let keys = caps(&self.chords, &format!("session{}", i + 1)).join(" ");
        let of = Held::Session(x.id.clone());
        let kill = Pick::EndSession((of_server.unwrap_or_default(), x.id.clone()));
        let end = row(&w.end, false, String::new(), kill.clone());
        Row::With(
            Box::new(row(&x.label, open, keys, Pick::Session(x.id.clone()))),
            Tail {
                more: Some(Pick::Hold(of.clone())),
                open: self.small_menu(of, end),
                kill: Some((format!("{} {}", w.end, x.label).into(), kill)),
            },
        )
    }

    /// A machine from `ui.json` `rex.hosts`: its name (with its small menu), whether it is still being reached, the
    /// sessions it has that `shown` lets through, and a new one there.
    fn host_rows(
        &self,
        host: &Host,
        shown: &dyn Fn(&str) -> bool,
        open: &[RexSession],
    ) -> Vec<Row<Pick>> {
        let w = &self.look.ui.rex.words;
        let at = &host.endpoint;
        let (said, socket, theirs) = match self.host_sessions.get(at) {
            Some(Reached::Asking) => (Some(w.reaching.clone()), PathBuf::new(), Vec::new()),
            Some(Reached::Down(why)) => (Some(why.clone()), PathBuf::new(), Vec::new()),
            Some(Reached::Up(socket, rows)) => (None, socket.clone(), rows.clone()),
            None => (None, PathBuf::new(), Vec::new()),
        };
        let of = Held::Host(at.clone());
        let remove = row(
            &w.remove,
            false,
            String::new(),
            Pick::RemoveHost(at.clone()),
        );
        let renaming = self.renaming(&Ask::RenameHost(at.clone()));
        let named = renaming.unwrap_or_else(|| {
            Row::With(
                Box::new(row(
                    &host.label,
                    false,
                    String::new(),
                    Pick::Hold(of.clone()),
                )),
                Tail {
                    more: Some(Pick::Hold(of.clone())),
                    open: self.small_menu(of, remove),
                    kill: None,
                },
            )
        });
        std::iter::once(named)
            .chain(said.map(|s| Row::Head(s.into())))
            .chain(
                (theirs.into_iter())
                    .filter(|x| shown(&x.label))
                    .map(move |x| {
                        row(
                            &x.label,
                            open.iter().any(|(s, id)| *s == socket && *id == x.id),
                            String::new(),
                            Pick::Host(at.clone(), Some(x.id.clone())),
                        )
                    }),
            )
            .chain([row(
                &w.new_here,
                false,
                String::new(),
                Pick::Host(at.clone(), None),
            )])
            .collect()
    }

    /// The small menu of the sessions menu's row a chevron or a right click opened it from: rename, then `last`.
    fn small_menu(&self, of: Held, last: Row<Pick>) -> Option<(Vec<Row<Pick>>, Point<Pixels>)> {
        let Over::Sessions { held: holding, .. } = &self.over else {
            return None;
        };
        (holding.clone().filter(|(h, _)| *h == of)).map(|(_, at)| {
            let w = &self.look.ui.rex.words;
            let rename = row(&w.rename_row, false, String::new(), Pick::RenameHeld);
            (vec![rename, Row::Red(Box::new(last))], at)
        })
    }

    /// A name in the sessions menu is edited where it stands: the field, while the menu asks for `ask`.
    fn renaming(&self, ask: &Ask) -> Option<Row<Pick>> {
        let Over::Sessions {
            ask: asking,
            field: typed,
            ..
        } = &self.over
        else {
            return None;
        };
        (asking == ask).then(|| Row::Field(typed.clone().into()))
    }

    /// The activity menu: every tab under what its program is doing (idle last), a waiting agent's choices under its
    /// tab, then the filter.
    fn activity_rows(&self, cx: &App) -> Vec<Row<Pick>> {
        let m = &self.look.ui.menu;
        let programs = &self.look.ui.programs;
        let state_of = |t: &Tab| state_of(t.focused.read(cx)).to_owned();
        let Over::Activity { query } = &self.over else {
            return Vec::new();
        };
        let query = query.clone();
        let a = &self.look.ui.activity;
        let filter = Row::Typed {
            icon: "filter".into(),
            text: query.clone().into(),
            placeholder: a.filter.clone().into(),
            caret: px(self.look.ui.palette.caret),
        };
        let rows = programs
            .states
            .iter()
            .map(|s| (s.state.as_str(), s.label.as_str()))
            .chain([("", m.idle.as_str())])
            .flat_map(|(state, label)| {
                let tabs: Vec<Row<Pick>> = self
                    .tabs
                    .iter()
                    .enumerate()
                    .filter(|(_, t)| {
                        let s = state_of(t);
                        s == state || (state.is_empty() && programs.state(&s).is_none())
                    })
                    .filter(|(_, t)| crate::palette::score(&query, &self.tab_name(t, cx)).is_some())
                    .flat_map(|(i, t)| {
                        let (name, tid) = (self.tab_name(t, cx), t.id);
                        // A waiting agent's choices, under its tab: picking one answers it.
                        let answers = self.choices(i, cx).into_iter().enumerate().map(
                            move |(c, (keys, label))| Row::Item {
                                icon: "chevron-right".into(),
                                label: label.into(),
                                keys,
                                on: false,
                                lit: false,
                                pick: Pick::Answer(tid, c),
                            },
                        );
                        let blocked = state == "blocked" && self.look.ui.tabs.answer_here;
                        let close = format!("{} {name}", self.look.ui.rex.words.end);
                        std::iter::once(Row::With(
                            Box::new(Row::Item {
                                icon: glyph(programs, &t.focused.read(cx).program()),
                                label: name.into(),
                                keys: self.ago(i),
                                on: i == self.active,
                                lit: false,
                                pick: Pick::Tab(t.id),
                            }),
                            Tail {
                                more: None,
                                open: None,
                                kill: Some((close.into(), Pick::CloseHere(tid))),
                            },
                        ))
                        .chain(answers.filter(move |_| blocked))
                    })
                    .collect();
                let head = (!tabs.is_empty()).then(|| Row::Head(label.to_owned().into()));
                head.into_iter().chain(tabs)
            })
            .collect::<Vec<_>>();
        // The line parts the tabs from the filter; with no tab left it would stand alone.
        let line = (!rows.is_empty()).then_some(Row::Line);
        rows.into_iter().chain(line).chain([filter]).collect()
    }

    /// Tab `id`'s own menu: its rows wear their actions' words and icons, and act on this tab.
    fn tab_rows(&self, id: u64) -> Vec<Row<Pick>> {
        let on_tab = |name: &'static str, pick: Pick| {
            self.action_row(name).map(|row| match row {
                Row::Item {
                    icon, label, keys, ..
                } => Row::Item {
                    icon,
                    label,
                    keys,
                    on: false,
                    lit: false,
                    pick,
                },
                other => other,
            })
        };
        [
            on_tab("renameTab", Pick::Rename(id)),
            on_tab("duplicateTab", Pick::Duplicate(id)),
            Some(Row::Line),
            on_tab("closeTab", Pick::Shut(Shut::Tab(id), true)),
            on_tab("closeOthers", Pick::Shut(Shut::Others(id), true)),
        ]
        .into_iter()
        .flatten()
        .collect()
    }

    /// The question before `shut` closes a program that runs: what runs, close anyway, keep.
    fn confirm_rows(&self, cx: &App) -> Vec<Row<Pick>> {
        let Over::Confirm(shut, _) = &self.over else {
            return Vec::new();
        };
        let t = &self.look.ui.tabs;
        let running = self.running(shut, cx);
        vec![
            Row::Head(t.ask.replace("{}", &running.unwrap_or_default()).into()),
            Row::Item {
                icon: "x".into(),
                label: t.close_anyway.clone().into(),
                keys: String::new(),
                on: false,
                lit: false,
                pick: Pick::Shut(shut.clone(), false),
            },
            row(&t.keep, false, String::new(), Pick::Keep),
        ]
    }

    /// Rex's question: its title, the field a text answer is typed in, and its items.
    fn prompt_rows(&self) -> Vec<Row<Pick>> {
        let Over::Prompt {
            asks: p,
            field: typed,
            ..
        } = &self.over
        else {
            return Vec::new();
        };
        let text = |v: &serde_json::Value| v.as_str().unwrap_or_default().to_owned();
        let items = p["items"].as_array().cloned().unwrap_or_default();
        let rows = items.into_iter().enumerate().map(|(i, it)| Row::Item {
            icon: PROMPT_ICONS
                .into_iter()
                .find(|n| it["icon"] == *n)
                .unwrap_or("")
                .into(),
            label: text(&it["title"]).into(),
            keys: text(&it["detail"]),
            on: false,
            lit: false,
            pick: Pick::Reply(i),
        });
        let field = typed.as_ref().map(|(f, _)| Row::Field(f.clone().into()));
        [Row::Head(text(&p["title"]).into())]
            .into_iter()
            .chain(field)
            .chain(rows)
            .collect()
    }

    /// Answers Rex's question on show, if one is: `{"ids": [...]}`, or `{"cancelled": true}` when it is closed.
    pub(super) fn answer(&mut self, result: serde_json::Value, cx: &mut Context<Self>) {
        match std::mem::replace(&mut self.over, Over::None) {
            Over::Prompt { link, call, .. } => cx
                .background_executor()
                .spawn(async move {
                    if let Err(e) = link.reply(&call, Ok(result)).await {
                        log::warn!("Rex prompt: {e}");
                    }
                })
                .detach(),
            other @ (Over::None
            | Over::Palette { .. }
            | Over::Rename { .. }
            | Over::Activity { .. }
            | Over::Sessions { .. }
            | Over::Commands
            | Over::Tab(_)
            | Over::Confirm(..)) => self.over = other,
        }
    }

    /// A row picked: what a menu does to its own rows leaves it open; anything else shuts it first.
    pub(super) fn pick(&mut self, pick: Pick, window: &mut Window, cx: &mut Context<Self>) {
        // An action run from the palette comes up first next time, after `palette.first`.
        if let (Over::Palette { .. }, Pick::Act(name)) = (&self.over, &pick) {
            self.recent.retain(|n| n != name);
            self.recent.insert(0, name);
        }
        // The small menu shuts with any pick; what it was about is kept for the pick that needs it.
        let held = match &mut self.over {
            Over::Sessions { held, .. } => held.take().map(|(h, _)| h),
            Over::None
            | Over::Palette { .. }
            | Over::Rename { .. }
            | Over::Activity { .. }
            | Over::Commands
            | Over::Tab(_)
            | Over::Confirm(..)
            | Over::Prompt { .. } => None,
        };
        // What a menu does to its own rows leaves it open, for the next one.
        match pick {
            // The same press in the same place shuts the small menu again.
            Pick::Hold(h) => {
                let g = self.look.ui.grid * self.look.ui.menu.end;
                let beside = point(px(g * 0.75), px(-g * 0.5));
                if let Over::Sessions { held: holding, .. } = &mut self.over {
                    *holding =
                        (held.as_ref() != Some(&h)).then(|| (h, window.mouse_position() + beside));
                }
                return cx.notify();
            }
            Pick::EndSession(of) => return self.shut(Shut::Session(of), true, window, cx),
            Pick::CloseHere(id) => {
                self.shut(Shut::Tab(id), true, window, cx);
                return cx.notify();
            }
            Pick::Saved(name) => return self.go_to_saved(name, window, cx),
            Pick::RemoveHost(at) => {
                let mut hosts = self.look.ui.rex.hosts.clone();
                if let Some(i) = hosts.iter().position(|h| h.endpoint == at) {
                    hosts.remove(i);
                    let v = serde_json::to_value(hosts).unwrap_or_default();
                    let failed = live::set(cx, "ui/rex/hosts", v).err();
                    self.host_sessions.clear();
                    self.ask(Ask::Filter, "", window, cx);
                    self.fail(failed);
                }
                return;
            }
            // An answer to Rex's question goes before the menu shuts, which would answer "cancelled".
            Pick::Reply(i) => {
                let id = match &self.over {
                    Over::Prompt { asks, .. } => asks["items"][i]["id"].clone(),
                    Over::None
                    | Over::Palette { .. }
                    | Over::Rename { .. }
                    | Over::Activity { .. }
                    | Over::Sessions { .. }
                    | Over::Commands
                    | Over::Tab(_)
                    | Over::Confirm(..) => return,
                };
                self.answer(serde_json::json!({ "ids": [id] }), cx);
            }
            Pick::Act(_)
            | Pick::Place(_)
            | Pick::Tab(_)
            | Pick::Keep
            | Pick::Theme(_)
            | Pick::Type(_)
            | Pick::Folder(_)
            | Pick::Rename(_)
            | Pick::Duplicate(_)
            | Pick::Shut(..)
            | Pick::Answer(..)
            | Pick::Cd(_)
            | Pick::Block(_)
            | Pick::Session(_)
            | Pick::Host(..)
            | Pick::StartRex
            | Pick::InstallRex
            | Pick::RenameHeld => {}
        }
        self.open(Over::None, window, cx);
        self.picked(pick, held, window, cx)
    }

    /// What a pick does once its menu has shut; `held` is what the small menu was about.
    fn picked(
        &mut self,
        pick: Pick,
        held: Option<Held>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match pick {
            Pick::Hold(_)
            | Pick::EndSession(_)
            | Pick::CloseHere(_)
            | Pick::RemoveHost(_)
            | Pick::Saved(_)
            | Pick::Reply(_) => {}
            Pick::RenameHeld => match held {
                Some(Held::Session(id)) => {
                    let row = (self.rex.iter())
                        .flat_map(|(link, rows)| rows.iter().map(move |x| (link, x)))
                        .find(|(_, x)| x.id == id)
                        .map(|(link, x)| (link.socket().to_owned(), x.label.clone()));
                    if let Some((socket, label)) = row {
                        self.ask(Ask::RenameSession((socket, id)), &label, window, cx)
                    }
                }
                Some(Held::Host(at)) => {
                    let hosts = &self.look.ui.rex.hosts;
                    let label = (hosts.iter().find(|h| h.endpoint == at)).map(|h| h.label.clone());
                    self.ask(Ask::RenameHost(at), &label.unwrap_or_default(), window, cx)
                }
                None => {}
            },
            Pick::Act(name) => self.act(name, window, cx),
            Pick::Place(side) => {
                (self.side, self.tabs_open) = (side, true);
                cx.notify()
            }
            Pick::Tab(id) => {
                if let Some(i) = self.tabs.iter().position(|t| t.id == id) {
                    self.select(i, window, cx)
                }
            }
            Pick::Keep => {}
            Pick::Theme(i) => self.use_theme(i, cx),
            Pick::Type(i) => self.type_command(i, window, cx),
            Pick::Folder(f) => self.tab_in(None, Some(crate::restore::real(&f)), window, cx),
            Pick::Rename(id) => self.rename(id, window, cx),
            Pick::Duplicate(id) => self.duplicate(id, window, cx),
            Pick::Cd(folder) => self.cd(&folder, window, cx),
            Pick::Block(flavor) => self.split(Axis::Across, End::After, Some(flavor), window, cx),
            Pick::Shut(shut, ask) => self.shut(shut, ask, window, cx),
            Pick::Answer(id, c) => {
                let Some(i) = self.at(id) else {
                    return;
                };
                if let Some((keys, _)) = self.choices(i, cx).into_iter().nth(c)
                    && let Some(t) = self.tabs.get(i)
                {
                    t.focused.update(cx, |p, cx| p.put(&keys, cx));
                }
                self.select(i, window, cx)
            }
            Pick::Session(id) => {
                if let Some((link, rows)) = &self.rex
                    && rows.iter().any(|s| s.id == id)
                {
                    self.open_session(link.clone(), id, window, cx)
                }
            }
            Pick::InstallRex => {
                crate::card::rex::install(cx);
                self.settings(Open::Page(crate::card::RECOMMEND), window, cx)
            }
            Pick::StartRex => {
                cx.spawn_in(window, async move |this, cx| {
                    let started = cx.background_executor().spawn(async { start_rex() }).await;
                    let _ = this.update_in(cx, |s, window, cx| match started {
                        Ok(()) => {
                            s.new_tab(s.server(cx).map(|k| (k, String::new(), None)), window, cx)
                        }
                        Err(e) => {
                            s.ask(Ask::Filter, "", window, cx);
                            s.fail(Some(e.to_string()))
                        }
                    });
                })
                .detach();
            }
            Pick::Host(at, which) => {
                let hosts = &self.look.ui.rex.hosts;
                let Some(host) = hosts.iter().find(|h| h.endpoint == at).cloned() else {
                    return;
                };
                let (tuning, wait) = (self.tuning(), self.look.ui.rex.reach_ms);
                cx.spawn_in(window, async move |this, cx| {
                    let found = cx
                        .background_executor()
                        .spawn(async move {
                            let socket = reach(&host.endpoint, wait)?;
                            Link::get(&socket, &tuning)
                        })
                        .await;
                    let _ = this.update_in(cx, |s, window, cx| match (found, which) {
                        (Ok(link), Some(id)) => s.open_session(link, id, window, cx),
                        (Ok(link), None) => {
                            let at = (link.socket().to_owned(), String::new(), None);
                            s.new_tab(Some(at), window, cx)
                        }
                        // Said where the machine was picked: the menu, open again.
                        (Err(e), _) => {
                            s.ask(Ask::Filter, "", window, cx);
                            s.fail(Some(e.to_string()))
                        }
                    });
                })
                .detach();
            }
        }
    }
}
