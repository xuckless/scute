//! The window and Rex: serving Rex our actions and its questions, sessions opened whole and followed, the sessions
//! menu's field, and the client's pacing.

use super::window::open_windows;
use super::{
    ACTIONS, Ask, Axis, Followed, Over, Pick, Reached, RexSession, Scute, Split, Tab, on_block,
    session_of,
};
use crate::field::{Field, FieldEvent};
use crate::live;
use crate::pane::{Reach, TermPane};
use parallax::gpui::{
    AnyWindowHandle, App, AppContext, AsyncApp, AsyncWindowContext, Context, Entity, EntityId,
    WeakEntity, Window,
};
use scute_session::{
    Layout, Link, SessionRow, Tuning, Window as RexWindow, blocks, default_socket, host_of, reach,
    saved_hosts, there, windows,
};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// A shell on `name` over ssh. When ssh itself fails (255) what it said stays, with `ended` under it, until Enter.
fn ssh_shell(name: String, ended: &str) -> Vec<String> {
    const STAY: &str = r#"ssh -- "$1"; [ $? = 255 ] && { printf '\n%s ' "$2"; read -r _; }"#;
    match cfg!(windows) {
        true => vec!["ssh".into(), "--".into(), name],
        false => ["sh", "-c", STAY, "sh", &name, ended]
            .map(str::to_owned)
            .to_vec(),
    }
}

/// The least and most a Rex split's first side may weigh, and what a number that is no share (NaN) becomes.
const SPLIT_SHARE: (f32, f32, f32) = (0.05, 0.95, 0.5);

/// A split ratio from server JSON as a share a layout can hold.
fn split_share(ratio: f32) -> f32 {
    let (least, most, none) = SPLIT_SHARE;
    match ratio.is_finite() {
        true => ratio.clamp(least, most),
        false => none,
    }
}

/// Counts the files Rex has asked to open, for a folder of each.
static OPENED: AtomicU64 = AtomicU64::new(0);

/// The window whose tabs show `block` of the server at `socket`.
fn holding(socket: &Path, block: &str, cx: &App) -> Option<(AnyWindowHandle, WeakEntity<Scute>)> {
    let found = open_windows(cx).into_iter().find(|(_, scute)| {
        (scute.read(cx).tabs.iter().flat_map(|t| t.root.panes())).any(|p| {
            (p.read(cx).remote()).is_some_and(|r| r.link.socket() == socket && r.at.block == block)
        })
    });
    found.map(|(window, scute)| (window, scute.downgrade()))
}

/// `client.url.open` (`p`, the notice's payload): a web page opens in the browser; a file on the machine of the
/// terminal that asked comes over through its block first.
async fn open_for_rex(
    this: &WeakEntity<Scute>,
    cx: &mut AsyncWindowContext,
    p: &serde_json::Value,
) -> Result<serde_json::Value, (&'static str, &'static str)> {
    let url = p["args"]["url"].as_str().unwrap_or_default().to_owned();
    let block = p["block_id"].as_str().unwrap_or_default().to_owned();
    let remote = this.update(cx, |s, cx| {
        (s.tabs.iter().flat_map(|t| t.root.panes()))
            .find_map(|p| p.read(cx).remote().filter(|r| r.at.block == block).cloned())
    });
    let local = match (url.strip_prefix("file://"), remote.ok().flatten()) {
        (Some(path), Some(remote)) => {
            let name = Path::new(path).file_name().map(|n| n.to_os_string());
            let to = std::env::temp_dir().join("scute-open");
            // As much as the cache may hold, as for a file shown in place.
            let most = this
                .update(cx, |s, _| s.look.ui.inlay.cache_bytes)
                .unwrap_or(0);
            match (remote.download(path, most).await, name) {
                (Ok(bytes), Some(name)) => {
                    // A folder of its own per call, so same-named files never meet; the file appears
                    // whole, by rename.
                    let n = OPENED.fetch_add(1, Ordering::Relaxed);
                    let dir = to.join(format!("{}-{n}", std::process::id()));
                    let (part, file) = (dir.join(".part"), dir.join(&name));
                    std::fs::create_dir_all(&dir)
                        .and_then(|_| std::fs::write(&part, bytes))
                        .and_then(|_| std::fs::rename(&part, &file))
                        .map(|_| crate::inlay::web::file_url(&file.to_string_lossy()))
                        .map_err(|e| e.to_string())
                }
                (Err(e), _) => Err(e.to_string()),
                (_, None) => Err(format!("{path} is not a file")),
            }
        }
        _ => Ok(url),
    };
    match local {
        Ok(url) => {
            let _ = this.update(cx, |_, cx| cx.open_url(&url));
            Ok(serde_json::Value::Null)
        }
        Err(e) => {
            log::warn!("rex open: {e}");
            Err(("internal", "Scute couldn't fetch the file"))
        }
    }
}

/// The Rex client's pacing as `ui.json` `rex` has it.
pub fn tuning(r: &scute_config::RexUi) -> Tuning {
    Tuning {
        backoff_ms: r.backoff_ms.clone(),
        attempts: r.attempts,
        resize_batch_ms: r.resize_batch_ms,
        ping_ms: r.ping_ms,
        silence_ms: r.silence_ms,
        connect_ms: r.connect_ms,
    }
}

impl Scute {
    /// Ends the session `id` on `link`'s server and everything in it; its tabs close as Rex says it is gone
    /// (`PaneEvent::Ended`).
    pub(super) fn end_session(
        &mut self,
        link: Link,
        id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((listed, rows)) = &mut self.rex
            && listed.socket() == link.socket()
        {
            rows.retain(|x| x.id != id);
        }
        // Ending what the last tab shows leaves a new session behind it, not a closed window.
        let of = (link.socket().to_owned(), id.clone());
        let on_it = |t: &Tab| {
            (t.root.panes().iter())
                .any(|p| p.read(cx).remote().is_some_and(|r| session_of(r) == of))
        };
        if self.tabs.iter().all(on_it) {
            let at = Some((link.socket().to_owned(), String::new(), None));
            self.tab_in(at, None, window, cx);
        }
        Self::tell_rex(
            async move {
                link.attach(&id).await?;
                link.end(&id).await
            },
            cx,
        );
        self.focus_asking(window, cx);
        cx.notify()
    }

    /// After a rename the sessions menu filters again, keeping the new name: Rex is still hearing of it.
    fn renamed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rows = self.rex.clone();
        self.ask(Ask::Filter, "", window, cx);
        self.rex = rows;
    }

    /// Lets Rex drive this window: our actions as `scute.<name>` for its CLI and keymap, and `client.url.open`
    /// (`rex open`, and `$BROWSER` in Rex terminals): a web page opens in the browser, a file on the terminal's
    /// machine comes over through its block first; and Rex's questions: a pick of one item shows as a menu, the
    /// rest get `not_supported`, so other apps keep showing them.
    pub(super) fn serve_rex(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        extra: Option<&Entity<TermPane>>,
    ) {
        const OPEN: &str = "client.url.open";
        // Every server this window shows a pane from, once each by socket: the pane being wired
        // counts too (it is not in a tab yet when `wire` calls this).
        let mut links: Vec<scute_session::Link> = Vec::new();
        let mut add = |link: &scute_session::Link| {
            if !links.iter().any(|l| l.socket() == link.socket()) {
                links.push(link.clone());
            }
        };
        if let Some(p) = extra
            && let Some(r) = p.read(cx).remote()
        {
            add(&r.link);
        }
        for pane in self.tabs.iter().flat_map(|t| t.root.panes()) {
            if let Some(r) = pane.read(cx).remote() {
                add(&r.link);
            }
        }
        for link in links {
            let socket = link.socket().to_owned();
            if self.served_rex.contains_key(&socket) {
                continue;
            }
            let gone = socket.clone();
            // Kept by the window, so a closed one leaves the queue of asks to another at once.
            let serving = cx.spawn_in(window, async move |this, cx| {
                let names: Vec<(String, &str)> = (ACTIONS.iter())
                    .map(|(n, l, ..)| (format!("scute.{n}"), *l))
                    .chain([(OPEN.to_owned(), "Open")])
                    .collect();
                let declared: Vec<(&str, &str)> =
                    names.iter().map(|(n, l)| (n.as_str(), *l)).collect();
                if let Err(e) = link.declare(&declared).await {
                    log::warn!("Rex actions: {e}");
                }
                let notices = link.notices();
                while let Ok(n) = notices.recv().await {
                    let p = &n.payload;
                    let call = p["call_id"].as_str().unwrap_or_default().to_owned();
                    let asked = p["action"].as_str().unwrap_or_default();
                    let ours = (asked.strip_prefix("scute."))
                        .and_then(|a| ACTIONS.iter().find(|(name, ..)| *name == a));
                    // What asks for an answer reaches one window: it goes on to the one showing its block.
                    let block = p["block_id"].as_str().unwrap_or_default();
                    let own = (cx.window_handle(), this.clone());
                    let app: &mut AsyncApp = cx;
                    let (at, there) = app
                        .update(|cx| holding(link.socket(), block, cx))
                        .unwrap_or(own);
                    let answer = match (n.name.as_str(), ours) {
                        ("client_perform_requested", Some((name, ..))) => {
                            let done = cx.update_window(at, |_, window, cx| {
                                there.update(cx, |s, cx| s.act(name, window, cx))
                            });
                            match done {
                                Ok(Ok(())) => Ok(serde_json::Value::Null),
                                Ok(Err(_)) | Err(_) => Err(("internal", "Scute's window is gone")),
                            }
                        }
                        ("client_perform_requested", None) if asked == OPEN => {
                            open_for_rex(&there, cx, p).await
                        }
                        ("client_perform_requested", None) => {
                            Err(("not_supported", "Scute has no such action"))
                        }
                        // A pick of one item shows as a menu, answered when picked or closed; a line of text in a field
                        // on the same menu, answered with Enter; the rest we can't show yet.
                        ("client_prompt_requested", _)
                            if (p["prompt"]["kind"] == "pick"
                                && p["prompt"]["multiple"] != true)
                                || p["prompt"]["kind"] == "input" =>
                        {
                            let (link, asks) = (link.clone(), p["prompt"].clone());
                            let _ = cx.update_window(at, |_, window, cx| {
                                there.update(cx, |s, cx| s.prompted(link, call, asks, window, cx))
                            });
                            continue;
                        }
                        ("session_view", _) => {
                            let session = n.session.clone().unwrap_or_default();
                            let _ = this.update_in(cx, |s, window, cx| {
                                s.follow(link.socket(), &session, p, window, cx)
                            });
                            continue;
                        }
                        ("client_prompt_ended", _) => {
                            let _ = this.update_in(cx, |s, window, cx| {
                                if matches!(&s.over, Over::Prompt { call: c, .. } if *c == call) {
                                    s.open(Over::None, window, cx)
                                }
                            });
                            continue;
                        }
                        ("client_prompt_requested", _) => {
                            Err(("not_supported", "Scute shows only pick prompts"))
                        }
                        _ => continue,
                    };
                    if let Err(e) = link.reply(&call, answer).await {
                        log::warn!("Rex reply: {e}");
                    }
                }
                // The queue ends only when the link is given up: the socket is let go, so a pane on the link
                // that replaces it serves that one.
                let _ = this.update(cx, |s, _| s.served_rex.remove(&gone));
            });
            self.served_rex.insert(socket, serving);
        }
    }

    /// Shows Rex's question `asks` (call `call` on `link`) as a menu, with a field when it asks for a line of text.
    fn prompted(
        &mut self,
        link: Link,
        call: String,
        asks: serde_json::Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let field = (asks["kind"] == "input").then(|| {
            let text = |k: &str| asks[k].as_str().unwrap_or_default().to_owned();
            let look = self.look.clone();
            let field = cx.new(|cx| Field::new(&text("value"), &text("placeholder"), look, cx));
            let events = cx.subscribe_in(&field, window, |s, field, ev, window, cx| {
                let answer = match ev {
                    FieldEvent::Submit => {
                        serde_json::json!({ "text": field.read(cx).text() })
                    }
                    FieldEvent::Cancel => {
                        serde_json::json!({ "cancelled": true })
                    }
                    FieldEvent::Change => return,
                };
                s.answer(answer, cx);
                s.open(Over::None, window, cx)
            });
            (field, events)
        });
        let over = Over::Prompt {
            link,
            call,
            asks,
            field,
        };
        self.open(over, window, cx)
    }

    /// A Rex session made elsewhere, whole: a tab for each of its windows, with its splits and blocks, the one Rex has
    /// active on show. One already in a tab is gone to; one that is gone says so in the sessions menu.
    pub(super) fn open_session(
        &mut self,
        link: Link,
        id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let socket = link.socket().to_owned();
        let shown = self.tabs.iter().position(|t| {
            (t.root.panes().iter()).any(|p| {
                (p.read(cx).remote())
                    .is_some_and(|r| r.link.socket() == socket && r.at.session == id)
            })
        });
        if let Some(i) = shown {
            return self.select(i, window, cx);
        }
        cx.spawn_in(window, async move |this, cx| {
            let view = link.attach(&id).await;
            let _ = this.update_in(cx, |s, window, cx| {
                let view = match view {
                    Ok(view) => view,
                    Err(e) => {
                        s.ask(Ask::Filter, "", window, cx);
                        return s.fail(Some(e.to_string()));
                    }
                };
                let wins = windows(&view);
                // Rex's active window, by its place among those that get a tab.
                let active = (wins.iter().filter(|w| w.layout.is_some()))
                    .position(|w| view["active_window_id"] == w.id.as_str())
                    .unwrap_or_default();
                let first = s.tabs.len();
                s.followed
                    .insert((socket.clone(), id.clone()), Followed::Shown(wins.clone()));
                let tabs = s.tabs_of(&socket, &id, wins, &mut HashMap::new(), window, cx);
                s.tabs.extend(tabs);
                match s.tabs.len() > first {
                    true => s.select((first + active).min(s.tabs.len() - 1), window, cx),
                    false => s.new_tab(Some((socket, id, None)), window, cx),
                }
            });
        })
        .detach();
    }

    /// A tab for each Rex window, with its splits; a block already shown in `keep` keeps its pane.
    fn tabs_of(
        &mut self,
        socket: &Path,
        id: &str,
        wins: Vec<RexWindow>,
        keep: &mut HashMap<String, Entity<TermPane>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Tab> {
        let mut tabs = Vec::new();
        for w in wins {
            let Some(root) =
                (w.layout.as_ref()).and_then(|l| self.grow(socket, id, l, keep, window, cx))
            else {
                continue;
            };
            let panes = root.panes();
            let focused = (panes.iter())
                .find(|p| {
                    let at = on_block(p, cx).map(|(_, block)| block);
                    at.is_some() && at == w.focused
                })
                .or(panes.first())
                .cloned();
            if let Some(focused) = focused {
                self.next_tab += 1;
                tabs.push(Tab {
                    id: self.next_tab,
                    root,
                    focused,
                    zoomed: w.zoomed.is_some(),
                    name: w.name,
                    muted: false,
                });
            }
        }
        tabs
    }

    /// Follows a Rex session opened whole when its windows or splits change elsewhere: its tabs are laid out again
    /// where they were, keeping the panes of blocks still there.
    pub(super) fn follow(
        &mut self,
        socket: &Path,
        session: &str,
        view: &serde_json::Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let wins = windows(view);
        let key = (socket.to_owned(), session.to_owned());
        let made = match self.followed.get(&key) {
            None => return,
            Some(Followed::Shown(was)) if *was == wins => return,
            Some(Followed::Shown(_)) => HashMap::new(),
            // Nothing in it to show: it is as good as gone.
            Some(Followed::Asked(_)) if wins.iter().all(|w| w.layout.is_none()) => return,
            Some(Followed::Asked(made)) => made.clone(),
        };
        self.followed.insert(key, Followed::Shown(wins.clone()));
        // A shell started in place of a block that is gone has no place in the session.
        let there = blocks(view);
        let stray = |p: &Entity<TermPane>| {
            (made.get(&p.entity_id())).is_some_and(|block| !there.contains(block))
        };
        let ours = |t: &Tab, cx: &App| {
            (t.root.panes().iter()).all(|p| {
                stray(p)
                    || on_block(p, cx).is_some_and(|(s, _)| s == session)
                        && (p.read(cx).remote()).is_none_or(|r| r.link.socket() == socket)
            })
        };
        let slots: Vec<usize> = (self.tabs.iter().enumerate())
            .filter(|(_, t)| ours(t, cx))
            .map(|(i, _)| i)
            .collect();
        if slots.is_empty() {
            return;
        }
        let shown = self.tabs.get(self.active).map(|t| t.focused.clone());
        let (mut old, rest): (Vec<Tab>, Vec<Tab>) = std::mem::take(&mut self.tabs)
            .into_iter()
            .partition(|t| ours(t, cx));
        self.tabs = rest;
        let strays: Vec<_> = (old.iter())
            .flat_map(|t| t.root.panes())
            .filter(stray)
            .collect();
        let mut keep: HashMap<String, Entity<TermPane>> = (old.iter())
            .flat_map(|t| t.root.panes())
            .filter_map(|p| Some((on_block(&p, cx)?.1, p.clone())))
            .collect();
        let mut tabs = self.tabs_of(socket, session, wins, &mut keep, window, cx);
        // A window that was here is the same tab laid out again: it keeps its number and its silence.
        for t in &mut tabs {
            let panes = t.root.panes();
            let was = (old.iter()).position(|o| o.root.panes().iter().any(|p| panes.contains(p)));
            if let Some(was) = was {
                let was = old.swap_remove(was);
                (t.id, t.muted) = (was.id, was.muted);
            }
        }
        // Each tab takes a place one of the session's had, so others stay between them; new ones follow the last.
        let mut after = 0;
        for (k, t) in tabs.into_iter().enumerate() {
            let at = slots.get(k).copied().unwrap_or(after).min(self.tabs.len());
            self.tabs.insert(at, t);
            after = at + 1;
        }
        // The tab on show stays on show wherever it now stands; only when it is gone does another take its place.
        let on = shown.and_then(|p| (self.tabs.iter()).position(|t| t.root.panes().contains(&p)));
        match on {
            Some(i) => self.active = i,
            None if self.tabs.is_empty() => {}
            None => self.select(self.active.min(self.tabs.len() - 1), window, cx),
        }
        // Rex says which pane has the focus: the keys go there with it, when they were in this tab.
        if let Some(t) = self.tabs.get(self.active)
            && (t.root.panes().iter()).any(|p| p.read(cx).has_focus(window, cx))
        {
            for p in t.root.panes().iter().filter(|p| **p != t.focused) {
                p.update(cx, |p, cx| p.reach(Reach::Elsewhere, cx));
            }
            window.focus(&t.focused.read(cx).hears(), cx)
        }
        self.end(&strays, cx);
        // A window closed elsewhere takes what was open about its tab.
        self.forget_tabs();
        self.quiet_unseen(cx);
        cx.notify();
    }

    /// After a restart: asks Rex how `session`, opened whole before, is now, and follows it from there; `made` are the
    /// panes opened for it meanwhile, by the block each was on. With the session gone they stay as any restored pane.
    pub(super) fn follow_again(
        &mut self,
        session: String,
        made: HashMap<EntityId, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(socket) = default_socket() else {
            return;
        };
        let (key, tuning) = ((socket.clone(), session.clone()), self.tuning());
        self.followed.insert(key.clone(), Followed::Asked(made));
        cx.spawn_in(window, async move |this, cx| {
            let view = cx
                .background_executor()
                .spawn(async move { Link::get(&socket, &tuning)?.attach(&session).await })
                .await;
            let _ = this.update_in(cx, |s, window, cx| {
                match view {
                    Ok(view) => s.follow(&key.0, &key.1, &view, window, cx),
                    Err(e) => log::info!("Rex: {e}"),
                }
                if matches!(s.followed.get(&key), Some(Followed::Asked(_))) {
                    s.followed.remove(&key);
                }
                s.save(window, cx)
            });
        })
        .detach();
    }

    /// Shows the tab of a block this window asked Rex for, laid out from the session's view that came with it.
    pub(super) fn go_to_block(
        &mut self,
        link: &Link,
        (session, block, view): (String, String, serde_json::Value),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.follow(link.socket(), &session, &view, window, cx);
        let on = |p: &Entity<TermPane>| p.read(cx).at() == Some((session.as_str(), block.as_str()));
        if let Some(i) = (self.tabs.iter()).position(|t| t.root.panes().iter().any(on)) {
            self.select(i, window, cx)
        }
    }

    /// A Rex layout as our splits, a pane on each block (the one in `keep` if shown already); runs along one axis
    /// merge, as ours do.
    fn grow(
        &mut self,
        socket: &Path,
        session: &str,
        layout: &Layout,
        keep: &mut HashMap<String, Entity<TermPane>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Split> {
        match layout {
            Layout::Block(b) => {
                if let Some(p) = keep.remove(b) {
                    return Some(Split::Pane(p));
                }
                let at = (socket.to_owned(), session.to_owned(), Some(b.clone()));
                Some(Split::Pane(self.open_pane(Some(at), None, window, cx)))
            }
            Layout::Split {
                across,
                ratio,
                before,
                after,
            } => {
                let axis = if *across { Axis::Across } else { Axis::Down };
                // The ratio is server JSON: keep it a share a layout can hold.
                let ratio = split_share(*ratio);
                // `before` weighs `ratio` and `after` the rest; a run along the same axis spreads its share over its
                // own weights.
                let mut kids: Vec<(f32, Split)> = [(ratio, before), (1. - ratio, after)]
                    .into_iter()
                    .filter_map(|(w, k)| {
                        Some((w, self.grow(socket, session, k, keep, window, cx)?))
                    })
                    .flat_map(|(w, k)| match k {
                        Split::Run(a, inner) if a == axis => {
                            let sum: f32 = inner.iter().map(|(x, _)| x).sum();
                            let n = inner.len().max(1) as f32;
                            inner
                                .into_iter()
                                .map(|(x, k)| {
                                    let share = if sum > 0. && sum.is_finite() {
                                        w * x / sum
                                    } else {
                                        w / n
                                    };
                                    (share, k)
                                })
                                .collect()
                        }
                        k => vec![(w, k)],
                    })
                    .collect();
                match kids.len() {
                    0 => None,
                    1 => kids.pop().map(|(_, k)| k),
                    _ => Some(Split::Run(axis, kids)),
                }
            }
        }
    }

    /// The Rex server acted on: the focused pane's, else another of this window's panes', else this machine's when
    /// it runs; `None` without Rex.
    pub(super) fn server(&self, cx: &App) -> Option<PathBuf> {
        (self
            .tabs
            .get(self.active)
            .map(|t| t.focused.clone())
            .into_iter())
        .chain(self.tabs.iter().flat_map(|t| t.root.panes()))
        .find_map(|p| p.read(cx).remote().map(|r| r.link.socket().to_owned()))
        .or_else(|| default_socket().filter(|s| there(s)))
    }

    /// Opens the sessions menu with its field doing `ask`, starting from `text`, and reads the sessions again: this
    /// server's and each listed machine's.
    pub(super) fn ask(
        &mut self,
        ask: Ask,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let w = &self.look.ui.rex.words;
        let hint = match ask {
            Ask::Filter => &w.filter,
            Ask::AddHost => &w.add_host,
            Ask::RenameSession(_) | Ask::RenameHost(_) => &w.rename,
        };
        let look = self.look.clone();
        let field = cx.new(|cx| Field::new(text, hint, look, cx));
        let events = cx.subscribe_in(&field, window, |s, field, ev, window, cx| match ev {
            FieldEvent::Change => cx.notify(),
            FieldEvent::Submit => {
                let text = field.read(cx).text().trim().to_owned();
                s.submit(text, window, cx)
            }
            // One layer at a time: the small menu, the name being edited, then the menu.
            FieldEvent::Cancel => {
                let (small, filtering) = match &mut s.over {
                    Over::Sessions { held, ask, .. } => {
                        (held.take().is_some(), *ask == Ask::Filter)
                    }
                    Over::None
                    | Over::Palette { .. }
                    | Over::Rename { .. }
                    | Over::Activity { .. }
                    | Over::Commands
                    | Over::Tab(_)
                    | Over::Confirm(..)
                    | Over::Prompt { .. } => (false, true),
                };
                match (small, filtering) {
                    (true, _) => cx.notify(),
                    (false, true) => s.open(Over::None, window, cx),
                    (false, false) => s.ask(Ask::Filter, "", window, cx),
                }
            }
        });
        let over = Over::Sessions {
            ask,
            field,
            _events: events,
            error: None,
            held: None,
        };
        self.open(over, window, cx);
        self.list_sessions(cx);
        cx.spawn(async move |this, cx| {
            let saved = cx.background_executor().spawn(async { saved_hosts() });
            let saved = saved.await;
            let _ = this.update(cx, |s, cx| {
                s.saved_hosts = saved;
                cx.notify()
            });
        })
        .detach();
        let (hosts, tuning) = (self.look.ui.rex.hosts.clone(), self.tuning());
        let wait = self.look.ui.rex.reach_ms;
        for host in hosts {
            self.host_sessions
                .entry(host.endpoint.clone())
                .or_insert(Reached::Asking);
            let tuning = tuning.clone();
            cx.spawn(async move |this, cx| {
                let endpoint = host.endpoint.clone();
                let read = cx
                    .background_executor()
                    .spawn(async move {
                        let socket = reach(&host.endpoint, wait)?;
                        let link = Link::get(&socket, &tuning)?;
                        Ok::<_, scute_session::Error>((socket, link.sessions().await?))
                    })
                    .await;
                let _ = this.update(cx, |s, cx| {
                    let answer = match read {
                        Ok((socket, rows)) => Reached::Up(socket, rows),
                        Err(e) => Reached::Down(e.to_string()),
                    };
                    s.host_sessions.insert(endpoint, answer);
                    cx.notify()
                });
            })
            .detach();
        }
        cx.notify()
    }

    /// Reads the sessions of the server this window uses (`server`), dropping the rows of any other.
    fn list_sessions(&mut self, cx: &mut Context<Self>) {
        let server = self.server(cx);
        if self.rex.as_ref().map(|(link, _)| link.socket()) != server.as_deref() {
            self.rex = None;
        }
        let Some(socket) = server else {
            return;
        };
        let tuning = self.tuning();
        cx.spawn(async move |this, cx| {
            // Connecting waits, so it is done off the window's thread.
            let link = cx
                .background_executor()
                .spawn(async move { Link::get(&socket, &tuning) })
                .await;
            let Ok(link) = link else {
                return;
            };
            let Ok(rows) = link.sessions().await else {
                return;
            };
            let _ = this.update(cx, |s, cx| {
                // A rename asked for before its row was read starts from the name once it is.
                if let Over::Sessions {
                    ask: Ask::RenameSession((socket, id)),
                    field,
                    ..
                } = &s.over
                    && socket == link.socket()
                    && field.read(cx).text().is_empty()
                    && let Some(x) = rows.iter().find(|x| x.id == *id)
                {
                    let (field, label) = (field.clone(), x.label.clone());
                    field.update(cx, |f, cx| f.set_text(&label, cx));
                }
                s.rex = Some((link, rows));
                cx.notify()
            });
        })
        .detach();
    }

    /// The link to the server at `socket`, from a pane of this window or the sessions list.
    fn link_to(&self, socket: &Path, cx: &App) -> Option<Link> {
        (self.tabs.iter().flat_map(|t| t.root.panes()))
            .filter_map(|p| p.read(cx).remote().map(|r| r.link.clone()))
            .chain(self.rex.iter().map(|(link, _)| link.clone()))
            .find(|link| link.socket() == socket)
    }

    /// The listed sessions of this window's server.
    pub(super) fn rows(&self) -> &[SessionRow] {
        self.rex.as_ref().map_or(&[], |(_, rows)| rows)
    }

    /// Enter in the sessions menu's field, by what it is asking.
    fn submit(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        let Over::Sessions { ask, error, .. } = &mut self.over else {
            return;
        };
        *error = None;
        let ask = ask.clone();
        let hosts = self.look.ui.rex.hosts.clone();
        let set_hosts = |hosts: Vec<scute_config::Host>, cx: &mut App| {
            let v = serde_json::to_value(hosts).unwrap_or_default();
            live::set(cx, "ui/rex/hosts", v)
        };
        match ask {
            Ask::Filter => {
                let hit = (self.rows().iter())
                    .find(|x| x.label.to_lowercase().contains(&text.to_lowercase()))
                    .map(|x| x.id.clone());
                self.open(Over::None, window, cx);
                match (hit, text.is_empty()) {
                    (Some(id), _) => self.pick(Pick::Session(id), window, cx),
                    (None, false) => {
                        let at = self.server(cx).map(|k| (k, text, None));
                        self.new_tab(at, window, cx)
                    }
                    (None, true) => {}
                }
            }
            Ask::AddHost => {
                let Some((endpoint, label)) = host_of(&text) else {
                    return;
                };
                let wait = self.look.ui.rex.reach_ms;
                let reaching = self.look.ui.rex.words.reaching.clone();
                self.fail(Some(format!("{reaching} {label}")));
                cx.spawn_in(window, async move |this, cx| {
                    let e = endpoint.clone();
                    let found = cx
                        .background_executor()
                        .spawn(async move { reach(&e, wait) })
                        .await;
                    let _ = this.update_in(cx, |s, window, cx| match found {
                        Ok(_) => s.list_host(label, endpoint, window, cx),
                        Err(e) => {
                            s.fail(Some(e.to_string()));
                            cx.notify()
                        }
                    });
                })
                .detach();
            }
            Ask::RenameSession((socket, id)) => {
                // An empty field renames nothing.
                if let Some(link) = self.link_to(&socket, cx).filter(|_| !text.is_empty()) {
                    if let Some((listed, rows)) = &mut self.rex
                        && listed.socket() == socket
                        && let Some(x) = rows.iter_mut().find(|x| x.id == id)
                    {
                        x.label = text.clone();
                    }
                    Self::tell_rex(async move { link.rename(&id, &text).await }, cx);
                }
                self.renamed(window, cx);
            }
            Ask::RenameHost(endpoint) => {
                let mut hosts = hosts;
                if let Some(host) = hosts.iter_mut().find(|h| h.endpoint == endpoint) {
                    host.label = text;
                }
                let failed = set_hosts(hosts, cx).err();
                self.ask(Ask::Filter, "", window, cx);
                self.fail(failed)
            }
        }
        cx.notify()
    }

    /// Lists a machine that answered, with its sessions, in the sessions menu from now on.
    fn list_host(
        &mut self,
        label: String,
        endpoint: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut hosts = self.look.ui.rex.hosts.clone();
        let mut failed = None;
        if !hosts.iter().any(|h| h.endpoint == endpoint) {
            hosts.push(scute_config::Host { label, endpoint });
            let v = serde_json::to_value(hosts).unwrap_or_default();
            failed = live::set(cx, "ui/rex/hosts", v).err();
        }
        self.ask(Ask::Filter, "", window, cx);
        self.fail(failed)
    }

    /// Goes to a machine of the person's ssh config: its Rex's sessions join the menu when it has one, else a shell
    /// there opens in a tab, where ssh itself asks for what it needs or says what is wrong.
    pub(super) fn go_to_saved(
        &mut self,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let rex = &self.look.ui.rex;
        let (wait, endpoint) = (rex.reach_ms, format!("ssh://{name}"));
        let reaching = format!("{} {name}", rex.words.reaching);
        self.fail(Some(reaching));
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let e = endpoint.clone();
            let found = cx
                .background_executor()
                .spawn(async move { reach(&e, wait) })
                .await;
            let _ = this.update_in(cx, |s, window, cx| {
                // The menu shut meanwhile: the person went on to something else.
                if !matches!(s.over, Over::Sessions { .. }) {
                    return;
                }
                match found {
                    Ok(_) => s.list_host(name, endpoint, window, cx),
                    Err(e) => {
                        log::info!("a shell over ssh, as {e}");
                        s.open(Over::None, window, cx);
                        s.launch = Some(crate::args::Launch {
                            folder: None,
                            command: ssh_shell(name, &s.look.ui.rex.words.ended),
                        });
                        s.new_tab(None, window, cx)
                    }
                }
            });
        })
        .detach();
    }

    /// Opens session `i` of this server's (`session1`..`session9`).
    pub(super) fn go_session(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.rows().get(i).map(|x| x.id.clone()) {
            self.pick(Pick::Session(id), window, cx)
        }
    }

    /// The Rex client's pacing, from `ui.json` `rex`.
    pub(super) fn tuning(&self) -> Tuning {
        tuning(&self.look.ui.rex)
    }

    /// The Rex sessions shown in this window's tabs.
    pub(super) fn open_sessions(&self, cx: &App) -> Vec<RexSession> {
        let panes = self.tabs.iter().flat_map(|t| t.root.panes());
        panes
            .filter_map(|p| p.read(cx).remote().map(session_of))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Server ratios of every kind come out a share a layout can hold.
    #[test]
    fn split_ratios_are_sanitised() {
        for (name, ratio, want) in [
            ("middle", 0.3, 0.3),
            ("nan", f32::NAN, 0.5),
            ("infinite", f32::INFINITY, 0.5),
            ("negative infinity", f32::NEG_INFINITY, 0.5),
            ("negative", -2., 0.05),
            ("zero", 0., 0.05),
            ("one", 1., 0.95),
            ("over one", 7., 0.95),
        ] {
            assert_eq!(split_share(ratio), want, "{name}");
        }
    }
}
