//! OSC 7337, Seesaw's own sequence: "show this here". `see` (the host helper) writes it; the app reads it.
//! `ESC ] 7337 ; key=value:key=value ST`, the field list OSC 7501 uses; text values are base64, so they never
//! hold `:`. Unknown keys are ignored, so later versions can add them.

use base64::{Engine as _, engine::general_purpose::STANDARD as B64};

/// What kind of thing is shown. Each kind is drawn by one inlay in the app.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Image,
    Video,
    Web,
}

/// Each kind's wire name. Add a kind as a row here and in `Kind`.
const KINDS: &[(Kind, &str)] = &[
    (Kind::Image, "image"),
    (Kind::Video, "video"),
    (Kind::Web, "web"),
];

/// One thing to show, and the command that asked for it (so moving it can rewrite that command).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Show {
    pub kind: Kind,
    /// A path on the host the program ran on, or a URL.
    pub src: String,
    /// Size in cells; `see` already printed `rows` blank lines for it to sit in.
    pub cols: u16,
    pub rows: u16,
    /// The command line, word by word.
    pub argv: Vec<String>,
}

impl Show {
    /// The OSC body (without `ESC ] 7337 ;` and the terminator).
    pub fn encode(&self) -> String {
        let kind = KINDS
            .iter()
            .find(|(k, _)| *k == self.kind)
            .map_or("image", |(_, n)| n);
        let argv = self.argv.join("\0");
        format!(
            "kind={kind}:src={}:cols={}:rows={}:argv={}",
            B64.encode(&self.src),
            self.cols,
            self.rows,
            B64.encode(argv)
        )
    }

    pub fn decode(fields: &[(String, String)]) -> Option<Show> {
        let get = |k: &str| {
            fields
                .iter()
                .find(|(key, _)| key == k)
                .map(|(_, v)| v.as_str())
        };
        let text = |k: &str| {
            get(k)
                .and_then(|v| B64.decode(v).ok())
                .and_then(|b| String::from_utf8(b).ok())
        };
        let kind = KINDS.iter().find(|(_, n)| Some(*n) == get("kind"))?.0;
        Some(Show {
            kind,
            src: text("src")?,
            cols: get("cols")?.parse().ok()?,
            rows: get("rows")?.parse().ok()?,
            argv: text("argv")
                .map(|a| a.split('\0').map(str::to_owned).collect())
                .unwrap_or_default(),
        })
    }

    /// The command with `--flag value` set (or removed with `None`): what moving the inlay writes back.
    pub fn rewrite(&self, flag: &str, value: Option<&str>) -> Vec<String> {
        let name = format!("--{flag}");
        let mut out = Vec::new();
        let mut words = self.argv.iter();
        while let Some(w) = words.next() {
            if *w == name {
                words.next();
            } else if !w.starts_with(&format!("{name}=")) {
                out.push(w.clone());
            }
        }
        if let Some(v) = value {
            out.extend([name, v.to_owned()]);
        }
        out
    }
}
