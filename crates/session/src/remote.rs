//! What a Rex pane can ask of its terminal's machine beyond bytes: files, the directory, processes, ports, program
//! status, the clipboard and colours; and the server's sessions. Every call runs on our runtime, so the app awaits
//! it from its own executor.

use crate::Error;
use crate::rex::{Block, Link, New, on_rex, shell, text, within};
use crate::{Change, Flavor, Killed, On, Pane, Tuning};
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::Path;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::protocol::CloseFrame;

/// Rex's error codes for something that is not there any more.
const GONE: [&str; 2] = ["not_found", "session_not_found"];

/// How a transfer's close reads: `what` failed, unless Rex closed it as done.
fn closed(what: &str, frame: Option<CloseFrame>) -> Result<(), Error> {
    match frame.map(|f| u16::from(f.code)) {
        Some(1000) | None => Ok(()),
        Some(code) => Err(Error::Protocol(format!("{what} ended with {code}"))),
    }
}

/// A pane's block on a Rex server.
#[derive(Clone)]
pub struct Remote {
    pub link: Link,
    pub at: Block,
}

/// One status record a program reported with OSC 7501 (`program_status`).
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Status {
    /// Empty for the root record; `build/test` for a child.
    pub id: String,
    /// `idle`, `working`, `done`, `blocked` or `error`; anything else reads as idle.
    pub state: String,
    /// What a blocked program waits for: `permission`, `question` or `auth`.
    pub kind: Option<String>,
    pub progress: Option<u8>,
    pub effective_app: Option<String>,
    pub title: Option<String>,
    pub msg: Option<String>,
    pub updated_at: String,
    /// The process in front when it reported.
    pub owner: Option<Owner>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Owner {
    pub pid: i64,
}

/// The command lines a `process` answer tells of, the best first: the process in front, then the ones that started
/// it, nearest first. Rex never gives arguments, so each process is told by what it calls itself (one that renames
/// itself does so as a whole line, `npm run dev`) with its script, then by the file it is.
pub fn command_lines(process: &Value) -> Vec<Vec<String>> {
    let ancestors = process["ancestors"].as_array().into_iter().flatten();
    std::iter::once(&process["foreground"])
        .chain(ancestors)
        .flat_map(|p| {
            let says = |key: &str| p[key].as_str().map(str::to_owned);
            // A login shell calls itself `-zsh`.
            let itself = says("argv0").or(says("name"));
            let itself = itself.map(|w| w.trim_start_matches('-').to_owned());
            let renamed = (itself.iter())
                .filter(|w| !w.contains('/'))
                .flat_map(|w| w.split_whitespace())
                .map(str::to_owned)
                .collect();
            [
                itself.iter().cloned().chain(says("script")).collect(),
                renamed,
                says("invoked_path").into_iter().collect(),
                says("path").into_iter().collect(),
            ]
        })
        .filter(|line: &Vec<String>| !line.is_empty())
        .collect()
}

/// Whether the process in front in a `process` answer is the one its block began with: the block's own, or the shell
/// `login` (macOS) started for it.
pub fn first(process: &Value) -> bool {
    let pid = |of: &str| process[of]["pid"].as_i64();
    pid("foreground") == pid("child")
        || (process["ancestors"].as_array()).is_some_and(|a| a.iter().all(|p| p["name"] == "login"))
}

/// A directory listing (`list_dir`).
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Listing {
    pub path: String,
    pub home: String,
    /// `ok`, `missing`, `not_dir` or `denied`.
    pub status: String,
    pub entries: Vec<Entry>,
    pub truncated: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Entry {
    pub name: String,
    pub symlink: bool,
    pub file: bool,
}

/// A session on the server, for the sessions menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionRow {
    pub id: String,
    pub label: String,
}

/// The terminal's default colours, as Rex's `set_theme` takes them (`RRGGBB` or `#RRGGBB`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Colours {
    pub foreground: String,
    pub background: String,
    pub cursor: String,
    /// `index=RRGGBB` changes to the 256-colour palette.
    pub palette: Vec<String>,
    /// `light`, `dark`, or empty to let the terminal decide.
    pub scheme: String,
}

impl Remote {
    async fn term(&self, method: &str, args: Value) -> Result<Value, Error> {
        self.link
            .block(&self.at, &self.at.method(method), args)
            .await
    }

    /// Has Rex keep a change made to this block's session.
    pub fn change(&self, change: &Change) {
        let (method, payload) = change.call(&self.at.session);
        self.link.tell(method, payload);
    }

    /// Has Rex `clear` its terminal's screen and history, or `reset` it: else they come back with the next attach.
    pub fn wipe(&self, method: &str) {
        let at = json!({"session_id": self.at.session, "block_id": self.at.block, "args": {}});
        self.link.tell(&self.at.method(method), at);
    }

    /// Splits this block in Rex with `new`, side by side (`across`) or one above the other, `after` it or
    /// before, and focuses it. An even run of splits stays even.
    pub async fn split(&self, across: bool, after: bool, new: &New) -> Result<(), Error> {
        let block = self.beside(across, after, new).await?;
        let (_, block, view) = (self.link)
            .with_view(&json!(self.at.session), &json!(block))
            .await?;
        for layout in (crate::wire::windows(&view).iter()).filter_map(|w| w.layout.as_ref()) {
            for border in layout.evened(&block, across, after) {
                self.change(&border)
            }
        }
        Ok(())
    }

    /// Splits this block and shows the `new` one, in the same session; `place` is what the pane calls it.
    pub fn split_pane(
        &self,
        across: bool,
        after: bool,
        new: &New,
        place: &str,
        (cols, rows): (u16, u16),
        tuning: &Tuning,
    ) -> Result<Pane, Error> {
        let block = crate::rex::runtime()?.block_on(self.beside(across, after, new))?;
        let mut pane = crate::rex::open(
            self.link.socket(),
            &self.at.session,
            &On::Block(block),
            cols,
            rows,
            tuning,
        )?;
        pane.place = place.to_owned();
        Ok(pane)
    }

    async fn beside(&self, across: bool, after: bool, new: &New) -> Result<String, Error> {
        let direction = if across { "horizontal" } else { "vertical" };
        let side = if after { "after" } else { "before" };
        let made = self
            .link
            .call(
                "session.new_split",
                json!({"session_id": self.at.session, "anchor_id": self.at.block, "direction": direction,
                    "side": side, "layout": new.layout(self.link.socket()), "focus": true}),
            )
            .await?;
        made["block_ids"][0]
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| Error::Protocol("the split has no block".into()))
    }

    /// What this server can make: a shell, and what its plugins add.
    pub async fn flavors(&self) -> Result<Vec<Flavor>, Error> {
        let made = self.link.call("block_creator.list", json!({})).await?;
        Ok(crate::wire::flavors(&made))
    }

    /// A new Rex window (our tab) with one shell in this block's session: the session, the shell's block, and the
    /// session's view with it.
    pub async fn new_window(&self, cwd: Option<&Path>) -> Result<(String, String, Value), Error> {
        let of = json!(self.at.session);
        let made = (self.link)
            .call(
                "session.new_window",
                json!({"session_id": of, "layout": shell(self.link.socket(), cwd)}),
            )
            .await?;
        self.link.with_view(&of, &made["block_ids"][0]).await
    }

    /// Moves this block, running on, to a new Rex window before the window `before` (or last), on show. Rex moves a
    /// block only beside another one, so the window opens with a shell that closes once the block stands there.
    pub async fn to_window(&self, before: Option<&str>) -> Result<(), Error> {
        let of = &self.at.session;
        let made = (self.link)
            .call(
                "session.new_window",
                json!({"session_id": of, "layout": shell(self.link.socket(), None), "focus": false}),
            )
            .await?;
        let held = json!({"session_id": of, "block_id": made["block_ids"][0]});
        let moved = (self.link)
            .call(
                "session.move_block",
                json!({"session_id": of, "block_id": self.at.block, "anchor_block_id": held["block_id"]}),
            )
            .await;
        // It goes whether the block came or not.
        let closed = self.link.call("block.close", held).await;
        moved?;
        closed?;
        if before.is_some() {
            let order = json!({"session_id": of, "window_id": made["window_id"], "before_window_id": before});
            self.link.call("session.move_window", order).await?;
        }
        self.link
            .call(
                "session.focus_block",
                json!({"session_id": of, "block_id": self.at.block}),
            )
            .await
            .map(drop)
    }

    /// Ends the block's shell and everything in it: killed outright on this machine, closed by Rex on another (its
    /// process ids mean nothing here). Says how it went: a block already gone is not a failure.
    pub async fn kill(&self) -> Killed {
        if crate::default_socket().is_some_and(|s| s == self.link.socket())
            && let Ok(p) = self.process().await
            && let Some(pid) = p["child"]["pid"]
                .as_i64()
                .and_then(|p| i32::try_from(p).ok())
            && let Ok(ours) = crate::rex::runtime()
        {
            let _ = ours
                .spawn_blocking(move || crate::kill::kill_tree(pid))
                .await;
        }
        // A block whose program is dead may have closed by itself already.
        let at = json!({"session_id": self.at.session, "block_id": self.at.block});
        let killed = match self.link.call("block.close", at).await {
            Ok(_) => Killed::Closed,
            Err(Error::Rex { code, .. }) if GONE.contains(&code.as_str()) => Killed::AlreadyGone,
            Err(e) => Killed::Failed(e.to_string()),
        };
        // Rex keeps a session whose last terminal closed: an empty one goes too.
        let of = json!({"session_id": self.at.session});
        if let Ok(view) = self.link.call("session.view", of.clone()).await
            && crate::rex::blocks(&view).is_empty()
            && let Err(e) = self.link.call("session.destroy", of).await
        {
            log::debug!("Rex: {e}");
        }
        killed
    }

    /// A file on the terminal's machine, whole, when it is no more than `most` bytes: a bigger one is refused before
    /// any of it is held, and one that turns out bigger than it said is dropped as it passes. A relative path is from
    /// the foreground program's directory.
    pub async fn download(&self, path: &str, most: u64) -> Result<Vec<u8>, Error> {
        let begun = self
            .term(
                "download_begin",
                json!({"ref": format!("download:{}", uuid::Uuid::new_v4()), "path": path}),
            )
            .await?;
        let too_big = move || Error::Protocol(format!("over {most} bytes: too big to fetch"));
        let said = begun["size"].as_u64().unwrap_or(0);
        if said > most {
            return Err(too_big());
        }
        let link = self.link.clone();
        on_rex(async move {
            let silence = link.silence();
            let mut ws = link.bytes(&begun).await?;
            // The claimed size is the server's word: reserve a megabyte, grow as bytes arrive.
            let mut got = Vec::with_capacity(usize::try_from(said.min(1 << 20)).unwrap_or(0));
            while let Some(msg) = within(silence, ws.next()).await? {
                match msg? {
                    Message::Binary(b) if (got.len() + b.len()) as u64 > most => {
                        return Err(too_big());
                    }
                    Message::Binary(b) => got.extend_from_slice(&b),
                    Message::Close(f) => {
                        closed("download", f)?;
                        break;
                    }
                    _ => {}
                }
            }
            Ok(got)
        })
        .await
    }

    /// Puts `bytes` on the terminal's machine as `name`; once it lands the terminal types its path, as a paste would.
    pub async fn upload(&self, name: &str, bytes: Vec<u8>) -> Result<(), Error> {
        let begun = self
            .term(
                "upload_begin",
                json!({"ref": format!("upload:{}", uuid::Uuid::new_v4()), "name": name, "size": bytes.len()}),
            )
            .await?;
        let link = self.link.clone();
        on_rex(async move {
            let silence = link.silence();
            let mut ws = link.bytes(&begun).await?;
            for chunk in bytes.chunks(64 * 1024) {
                within(silence, ws.send(Message::binary(chunk.to_vec()))).await??;
            }
            within(silence, ws.close(None)).await??;
            while let Some(msg) = within(silence, ws.next()).await? {
                if let Message::Close(f) = msg? {
                    closed("upload", f)?;
                }
            }
            Ok(())
        })
        .await
    }

    /// The directory a program last reported (OSC 7), as a path or `file://` URL.
    pub async fn pwd(&self) -> Result<Option<String>, Error> {
        Ok(self.term("pwd", json!({})).await?["pwd"]
            .as_str()
            .map(str::to_owned))
    }

    /// Every status record programs in the terminal reported, root first.
    pub async fn program_status(&self) -> Result<Vec<Status>, Error> {
        let v = self.term("program_status", json!({})).await?;
        serde_json::from_value(v["records"].clone()).map_err(|e| Error::Protocol(e.to_string()))
    }

    /// A directory on the terminal's machine; with `files`, its files too.
    pub async fn list_dir(&self, path: &str, files: bool) -> Result<Listing, Error> {
        let v = self
            .term("list_dir", json!({"path": path, "files": files}))
            .await?;
        serde_json::from_value(v).map_err(|e| Error::Protocol(e.to_string()))
    }

    /// The terminal's processes and how its program exited, as Rex reports them.
    pub async fn process(&self) -> Result<Value, Error> {
        self.term("process", json!({})).await
    }

    /// The TCP ports programs in the terminal listen on, as Rex reports them.
    pub async fn ports(&self) -> Result<Value, Error> {
        self.term("ports", json!({})).await
    }

    /// Gives the terminal our default colours, so programs that ask see ours. Nothing waits for it; a failure is logged.
    pub fn set_theme(&self, c: &Colours) {
        let args = json!({"foreground": c.foreground, "background": c.background, "cursor": c.cursor,
            "palette": c.palette, "scheme": c.scheme});
        let me = self.clone();
        let sent = crate::rex::runtime().map(|rt| {
            rt.spawn(async move {
                if let Err(e) = me.term("set_theme", args).await {
                    log::warn!("Rex theme: {e}");
                }
            })
        });
        if let Err(e) = sent {
            log::warn!("Rex theme: {e}");
        }
    }

    /// Text a program copied (OSC 52), whole: the newest copy, or the one with `id` from a `clipboard_written` event.
    pub async fn clipboard_read(&self, id: u64) -> Result<String, Error> {
        let mut out = String::new();
        let mut id = id;
        loop {
            let was = (id, out.len());
            let v = self
                .term(
                    "clipboard_read",
                    json!({"id": id, "offset": out.len(), "max_bytes": 983_040}),
                )
                .await?;
            out.push_str(v["data"].as_str().unwrap_or_default());
            id = v["id"].as_u64().unwrap_or(id);
            if v["eof"].as_bool().unwrap_or(true) {
                return Ok(out);
            }
            // A reply that advanced neither the copy id nor the offset would loop for ever.
            if (id, out.len()) == was || out.len() > 16 << 20 {
                return Err(Error::Protocol("clipboard_read made no progress".into()));
            }
        }
    }
}

impl Link {
    /// Every session on the server, in its order.
    pub async fn sessions(&self) -> Result<Vec<SessionRow>, Error> {
        let v = self.call("session.list", json!({})).await?;
        Ok(v["sessions"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|s| {
                Some(SessionRow {
                    id: text(s, "session_id").ok()?,
                    label: text(s, "label").unwrap_or_default(),
                })
            })
            .collect())
    }

    /// A new session with one shell, labelled `label`; its id.
    pub async fn create(&self, label: &str) -> Result<String, Error> {
        let v = self
            .call(
                "session.create",
                json!({"label": label, "initial_windows": [{"layout": shell(self.socket(), None)}]}),
            )
            .await?;
        text(&v, "session_id")
    }

    pub async fn rename(&self, session: &str, label: &str) -> Result<(), Error> {
        self.call(
            "session.set_label",
            json!({"session_id": session, "label": label}),
        )
        .await
        .map(drop)
    }

    /// Ends a session and every program in it.
    pub async fn end(&self, session: &str) -> Result<(), Error> {
        let of = json!({"session_id": session});
        let view = self.call("session.view", of.clone()).await?;
        let blocks = crate::rex::blocks(&view);
        let link = self.clone();
        let at = session.to_owned();
        // Every block gets its turn; the first failure is the one told.
        on_rex(async move {
            let mut failed = None;
            for block in blocks {
                let at = Block::of(&view, at.clone(), block);
                let killed = Remote {
                    link: link.clone(),
                    at,
                }
                .kill()
                .await;
                if let Killed::Failed(why) = killed {
                    failed = failed.or(Some(why));
                }
            }
            failed.map_or(Ok(()), |why| Err(Error::Protocol(why)))
        })
        .await?;
        // Its last block gone, Rex may have ended it already.
        match self.call("session.destroy", of).await {
            Err(Error::Rex { code, .. }) if code == "session_not_found" => Ok(()),
            done => done.map(drop),
        }
    }

    /// Tells Rex the actions we perform ourselves, `(name, title)`, so its CLI, keymap and `client.perform` can ask
    /// for them by name; they arrive as `client_perform_requested` notices.
    pub async fn declare(&self, actions: &[(&str, &str)]) -> Result<(), Error> {
        let actions: Vec<Value> = actions
            .iter()
            .map(|(name, title)| json!({"name": name, "kind": "client", "title": title}))
            .collect();
        let payload = json!({"actions": actions, "server_actions": "none"});
        // Kept before the call, so a connection that is down now declares it when it is back.
        self.declared(payload.clone());
        self.call("client.keymap", payload).await.map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_process_answer_tells_its_command_lines() {
        let process = json!({
            "foreground": {"name": "node", "argv0": "npm run dev", "path": "/opt/node/bin/node"},
            "ancestors": [
                {"name": "zsh", "argv0": "-zsh", "path": "/bin/zsh"},
                {"name": "node", "argv0": "node", "script": "/usr/bin/claude"},
                {"name": "login"},
            ],
        });
        let lines: Vec<String> = command_lines(&process)
            .iter()
            .map(|l| l.join("|"))
            .collect();
        let told = [
            "npm run dev",
            "npm|run|dev",
            "/opt/node/bin/node",
            "zsh",
            "zsh",
            "/bin/zsh",
            "node|/usr/bin/claude",
            "node",
            "login",
            "login",
        ];
        assert_eq!(lines, told);
        assert!(super::command_lines(&json!({})).is_empty());
    }

    #[test]
    fn a_process_answer_tells_a_prompt_from_a_program() {
        let answer = |front: i64, ancestors: Value| json!({"foreground": {"pid": front}, "child": {"pid": 1}, "ancestors": ancestors});
        let (login, zsh) = (json!({"name": "login"}), json!({"name": "zsh"}));
        for (what, process, want) in [
            (
                "a Mac's shell at its prompt",
                answer(2, json!([login])),
                true,
            ),
            (
                "a Mac's script, itself a shell",
                answer(3, json!([zsh, login])),
                false,
            ),
            (
                "a shell, or a block's own program",
                answer(1, json!(null)),
                true,
            ),
            ("a program from that shell", answer(2, json!([zsh])), false),
            (
                "one whose parents Rex can't tell",
                answer(2, json!(null)),
                false,
            ),
            ("nothing known", json!({}), true),
        ] {
            assert_eq!(first(&process), want, "{what}");
        }
    }
}
