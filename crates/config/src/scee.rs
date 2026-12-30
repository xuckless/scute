//! OSC 7337, Scute's own sequence: "show this here". `scee` (the host helper) writes it; the app reads it.
//! `ESC ] 7337 ; key=value:key=value ST`, the field list OSC 7501 uses; text values are base64, so they never
//! hold `:`. Unknown keys are ignored, so later versions can add them. Also the pure half of the inlays: tables
//! (csv, tsv, json) parsed and sorted, a command's flags read and rewritten.

use crate::Command;
use base64::{Engine as _, engine::general_purpose::STANDARD as B64};
use std::collections::BTreeMap;
use std::path::Path;

/// What kind of thing is shown. Each kind is drawn by one inlay in the app; its wire name is the `inlay` a command
/// in `commands.json` names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Image,
    Film,
    Audio,
    Web,
    Pdf,
    Table,
    Plot,
    Files,
    Page,
    Diff,
}

/// Each kind's wire name. Add a kind as a row here and in `Kind`.
pub const KINDS: &[(Kind, &str)] = &[
    (Kind::Image, "image"),
    (Kind::Film, "film"),
    (Kind::Audio, "audio"),
    (Kind::Web, "web"),
    (Kind::Pdf, "pdf"),
    (Kind::Table, "table"),
    (Kind::Plot, "plot"),
    (Kind::Files, "files"),
    (Kind::Page, "page"),
    (Kind::Diff, "diff"),
];

impl Kind {
    pub fn name(self) -> &'static str {
        KINDS
            .iter()
            .find(|(k, _)| *k == self)
            .map_or("image", |(_, n)| n)
    }
    pub fn named(name: &str) -> Option<Kind> {
        KINDS.iter().find(|(_, n)| *n == name).map(|(k, _)| *k)
    }
}

/// A shown thing's width and height in cells, at least and at most: where the escape says them and where a drag
/// sets them. The sequence is untrusted, so a size outside this never reaches the layout.
pub const CELLS: std::ops::RangeInclusive<u16> = 1..=1000;

/// A size in cells as the escape writes it, kept inside `CELLS`; any whole number is taken, so `0` and `70000`
/// still show (at the nearest size) instead of dropping the whole thing.
fn cells(v: &str) -> Option<u16> {
    // Saturating fold: a digit string past u64 still clamps to the nearest size instead of
    // dropping the whole shown thing.
    let n = v
        .bytes()
        .try_fold(0u64, |a, b| {
            b.is_ascii_digit()
                .then(|| a.saturating_mul(10).saturating_add(u64::from(b - b'0')))
        })
        .filter(|_| !v.is_empty())?;
    let most = u64::from(*CELLS.end());
    Some(
        u16::try_from(n.min(most))
            .unwrap_or(*CELLS.end())
            .max(*CELLS.start()),
    )
}

/// Where a thing shows: in the text, over rows `scee` left blank for it, or in a split beside the terminal.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Opens {
    Line,
    Split,
}

/// Each place's name, on the wire (`in=`), in `scee --in` and in `ui.json` `inlay.opens`.
pub const OPENS: &[(Opens, &str)] = &[(Opens::Line, "line"), (Opens::Split, "split")];

impl Opens {
    pub fn name(self) -> &'static str {
        (OPENS.iter().find(|(o, _)| *o == self)).map_or("line", |(_, n)| n)
    }
    pub fn named(name: &str) -> Option<Opens> {
        OPENS.iter().find(|(_, n)| *n == name).map(|(o, _)| *o)
    }
}

/// One thing to show, and the command that asked for it (so moving it can rewrite that command).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Show {
    pub kind: Kind,
    /// A path on the host the program ran on, or a URL.
    pub src: String,
    pub opens: Opens,
    /// Size in cells; for `Opens::Line`, `scee` already printed `rows` blank lines for it to sit in.
    pub cols: u16,
    pub rows: u16,
    /// The command line, word by word.
    pub argv: Vec<String>,
}

impl Show {
    /// The OSC body (without `ESC ] 7337 ;` and the terminator).
    pub fn encode(&self) -> String {
        let argv = self.argv.join("\0");
        format!(
            "kind={}:src={}:in={}:cols={}:rows={}:argv={}",
            self.kind.name(),
            B64.encode(&self.src),
            self.opens.name(),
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
        Some(Show {
            kind: Kind::named(get("kind")?)?,
            src: text("src")?,
            // A `scee` from before there were splits says nothing, and left its rows blank.
            opens: get("in").and_then(Opens::named).unwrap_or(Opens::Line),
            cols: cells(get("cols")?)?,
            rows: cells(get("rows")?)?,
            argv: text("argv")
                .map(|a| {
                    if a.is_empty() {
                        Vec::new()
                    } else {
                        a.split('\0').map(str::to_owned).collect()
                    }
                })
                .unwrap_or_default(),
        })
    }

    /// The value of `--flag v` or `--flag=v` on the command line, the last one winning, as the shell would.
    pub fn flag(&self, flag: &str) -> Option<&str> {
        flag_in(&self.argv, flag)
    }

    /// The page `--page` names, counted from 1: anything that isn't a whole number from 1 up reads as the first.
    pub fn page(&self) -> u32 {
        self.flag("page")
            .and_then(|p| p.parse::<u32>().ok())
            .unwrap_or(1)
            .max(1)
    }

    /// The command with `--flag value` set (or removed with `None`): what moving the inlay writes back.
    pub fn rewrite(&self, flag: &str, value: Option<&str>) -> Vec<String> {
        let name = format!("--{flag}");
        let mut out = Vec::new();
        // Past `--` nothing is a flag: what is added goes before it.
        let end = self.argv.iter().position(|w| w == "--");
        let (flags, rest) = self.argv.split_at(end.unwrap_or(self.argv.len()));
        let mut words = flags.iter();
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
        out.extend_from_slice(rest);
        out
    }
}

/// The command that shows `src`: `--as` names its inlay, else a folder lists, else the ending decides, else a URL
/// is a page. Among commands with the same inlay the one with endings wins (it is the kind's own).
pub fn choose<'a>(
    commands: &'a BTreeMap<String, Command>,
    src: &str,
    is_dir: bool,
    as_kind: Option<&str>,
) -> Option<&'a Command> {
    let by_inlay = |name: &str| {
        let mut all = commands.values().filter(|c| c.inlay == name);
        let first = all.clone().next();
        all.find(|c| !c.ends.is_empty()).or(first)
    };
    let url = src.starts_with("http://") || src.starts_with("https://");
    // Only a URL has a query or a fragment: in a file's name `?` and `#` are letters.
    let name = match url {
        true => src.split(['?', '#']).next().unwrap_or(src),
        false => src,
    };
    let ext = Path::new(name)
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase());
    // A URL can only be shown as what the app fetches itself: pictures, films, songs, pages.
    let by_end = || {
        ext.as_ref()
            .and_then(|e| commands.values().find(|c| c.ends.contains(e)))
            .filter(|c| !url || ["image", "film", "audio", "web"].contains(&c.inlay.as_str()))
    };
    match (as_kind, is_dir) {
        (Some(k), _) => by_inlay(k),
        (None, true) => by_inlay("files"),
        _ => by_end().or_else(|| url.then(|| by_inlay("web")).flatten()),
    }
    .filter(|c| Kind::named(&c.inlay).is_some())
}

/// The command with its thing to show (the first word that is neither a flag nor a flag's value) replaced by `src`:
/// what following a link in a page writes back.
pub fn with_source(argv: &[String], src: &str) -> Vec<String> {
    let mut out = argv.to_vec();
    let mut i = 1;
    while i < out.len() {
        match out[i].strip_prefix("--") {
            // The word after `--` is the source, whatever it starts with.
            Some("") => {
                i += 1;
                break;
            }
            Some(flag) => i += if flag.contains('=') { 1 } else { 2 },
            None => break,
        }
    }
    match out.get_mut(i) {
        Some(word) => *word = src.to_owned(),
        None => out.push(src.to_owned()),
    }
    out
}

/// `--flag v` or `--flag=v` in `argv`, the last one winning.
pub fn flag_in<'a>(argv: &'a [String], flag: &str) -> Option<&'a str> {
    let name = format!("--{flag}");
    let mut found = None;
    let mut words = argv.iter();
    while let Some(w) = words.next() {
        if w == "--" {
            break;
        }
        if *w == name {
            found = words.next().map(String::as_str);
        } else if let Some(v) = w.strip_prefix(&name).and_then(|r| r.strip_prefix('=')) {
            found = Some(v);
        }
    }
    found
}

/// How a shell reads a quoted word.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dialect {
    Posix,
    /// Unlike POSIX, a backslash inside single quotes escapes a quote or itself.
    Fish,
    PowerShell,
    /// `%NAME%` is expanded even inside quotes, and nothing on a typed line escapes it.
    Cmd,
}

struct Quoting {
    dialect: Dialect,
    /// The programs that read this way; POSIX is every other one.
    programs: &'static [&'static str],
    /// What a bare word may hold besides letters and digits.
    bare: &'static str,
    quote: char,
    /// What each mark that would end the quoting is written as inside it.
    inside: &'static [(char, &'static str)],
}

/// One row per dialect, in `Dialect`'s order.
const QUOTING: [Quoting; 4] = [
    Quoting {
        dialect: Dialect::Posix,
        programs: &["sh", "bash", "zsh", "dash", "ksh", "nu"],
        bare: "-_./=:,+@%",
        quote: '\'',
        inside: &[('\'', r"'\''")],
    },
    Quoting {
        dialect: Dialect::Fish,
        programs: &["fish"],
        bare: "-_./=:,+@%",
        quote: '\'',
        inside: &[('\'', r"\'"), ('\\', r"\\")],
    },
    // PowerShell takes the curly single quotes for straight ones.
    Quoting {
        dialect: Dialect::PowerShell,
        programs: &["powershell", "pwsh"],
        bare: "-_./\\:+",
        quote: '\'',
        inside: &[
            ('\'', "''"),
            ('\u{2018}', "\u{2018}\u{2018}"),
            ('\u{2019}', "\u{2019}\u{2019}"),
            ('\u{201a}', "\u{201a}\u{201a}"),
            ('\u{201b}', "\u{201b}\u{201b}"),
        ],
    },
    Quoting {
        dialect: Dialect::Cmd,
        programs: &["cmd"],
        bare: "-_./\\:+@",
        quote: '"',
        inside: &[('"', "\"\"")],
    },
];

impl Dialect {
    /// The dialect of the shell named or at `program`; one we don't know is this system's usual.
    pub fn of(program: &str) -> Dialect {
        let file = program.rsplit(['/', '\\']).next().unwrap_or(program);
        let file = file.to_ascii_lowercase();
        let name = file.strip_suffix(".exe").unwrap_or(&file);
        match QUOTING.iter().find(|q| q.programs.contains(&name)) {
            Some(q) => q.dialect,
            None if cfg!(windows) => Dialect::PowerShell,
            None => Dialect::Posix,
        }
    }
}

/// A command line as one string `dialect`'s shell reads back as the same words: plain words bare, the rest quoted.
pub fn quote_for(dialect: Dialect, argv: &[String]) -> String {
    let q = &QUOTING[dialect as usize];
    let plain = |w: &str| {
        !w.is_empty()
            && w.chars()
                .all(|c| c.is_ascii_alphanumeric() || q.bare.contains(c))
    };
    argv.iter()
        .map(|w| match plain(w) {
            true => w.clone(),
            false => {
                let mut out = String::from(q.quote);
                for c in w.chars() {
                    match q.inside.iter().find(|(mark, _)| *mark == c) {
                        Some((_, written)) => out.push_str(written),
                        None => out.push(c),
                    }
                }
                out.push(q.quote);
                out
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// `quote_for` a POSIX shell, what `scee`'s hosts run.
pub fn quote(argv: &[String]) -> String {
    quote_for(Dialect::Posix, argv)
}

/// Seconds written as `90`, `1:30` or `1:02:03`. Only a finite time is one, and none is before the start.
pub fn seconds(s: &str) -> Option<f64> {
    s.split(':')
        .try_fold(0.0, |acc, part| {
            Some(acc * 60.0 + part.parse::<f64>().ok()?)
        })
        .filter(|t: &f64| t.is_finite())
        .map(|t| t.max(0.0))
}

/// Seconds as `m:ss`, or `h:mm:ss` from an hour on.
pub fn clock(s: f64) -> String {
    let t = s.max(0.0) as u64;
    match t >= 3600 {
        true => format!("{}:{:02}:{:02}", t / 3600, t / 60 % 60, t % 60),
        false => format!("{}:{:02}", t / 60, t % 60),
    }
}

/// Parse bounds: a ≤2 MB file can still name 50k columns × 20k rows, which resizing every row to the
/// header width turns into gigabytes. Tables are truncated to these caps at parse.
const MAX_COLS: usize = 128;
const MAX_ROWS: usize = 4096;

/// Pushes `c` onto the row's current field (a row always has one by construction).
fn push_char(row: &mut [String], c: char) {
    if let Some(f) = row.last_mut() {
        f.push(c);
    }
}

/// A table: a header row and the rows under it, every row as wide as the header.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Table {
    pub head: Vec<String>,
    pub rows: Vec<Vec<String>>,
    /// Set when the input had more than the parse caps keep: what it really held.
    pub cut: Option<Cut>,
}

/// The size of a table the caps cut short: say "first 4096 of N rows" from it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Cut {
    pub rows: usize,
    pub cols: usize,
}

impl Cut {
    /// `Some` only when `rows` or `cols` is past what a table keeps.
    fn of(rows: usize, cols: usize) -> Option<Cut> {
        (rows > MAX_ROWS || cols > MAX_COLS).then_some(Cut { rows, cols })
    }
}

impl Table {
    /// Text as a table: a JSON array of objects (or of arrays), else separated values, `\t` when the first line has
    /// a tab and `,` otherwise. Quoted fields (`"a, b"`, `""` for a quote) are read as one.
    pub fn parse(text: &str) -> Table {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        if let Ok(serde_json::Value::Array(items)) = serde_json::from_str(text) {
            return Table::from_json(&items);
        }
        let sep = match text.lines().next().is_some_and(|l| l.contains('\t')) {
            true => '\t',
            false => ',',
        };
        // One pass over the whole text, one state per field position: a quote is special only at a
        // field's start (and doubled inside a quoted field), so `5" pipe` keeps its quote and a
        // quoted field may span lines. Blank lines (nothing consumed) make no row.
        #[derive(Clone, Copy, PartialEq)]
        enum Csv {
            Start,
            Field,
            Quoted,
            Quote,
        }
        let mut parsed: Vec<Vec<String>> = Vec::new();
        let mut row = vec![String::new()];
        let mut state = Csv::Start;
        let mut touched = false;
        let mut chars = text.chars().peekable();
        while let Some(c) = chars.next() {
            match state {
                Csv::Start => match c {
                    '"' => {
                        state = Csv::Quoted;
                        touched = true;
                    }
                    c if c == sep => {
                        row.push(String::new());
                        touched = true;
                    }
                    '\n' | '\r' => {
                        if c == '\r' && chars.peek() == Some(&'\n') {
                            chars.next();
                        }
                        if touched {
                            parsed.push(std::mem::replace(&mut row, vec![String::new()]));
                            touched = false;
                        }
                    }
                    c => {
                        push_char(&mut row, c);
                        state = Csv::Field;
                        touched = true;
                    }
                },
                Csv::Field => match c {
                    c if c == sep => {
                        row.push(String::new());
                        state = Csv::Start;
                    }
                    '\n' | '\r' => {
                        if c == '\r' && chars.peek() == Some(&'\n') {
                            chars.next();
                        }
                        parsed.push(std::mem::replace(&mut row, vec![String::new()]));
                        touched = false;
                        state = Csv::Start;
                    }
                    c => push_char(&mut row, c),
                },
                Csv::Quoted => match c {
                    '"' => state = Csv::Quote,
                    c => push_char(&mut row, c),
                },
                Csv::Quote => match c {
                    '"' => {
                        push_char(&mut row, '"');
                        state = Csv::Quoted;
                    }
                    c if c == sep => {
                        row.push(String::new());
                        state = Csv::Start;
                    }
                    '\n' | '\r' => {
                        if c == '\r' && chars.peek() == Some(&'\n') {
                            chars.next();
                        }
                        parsed.push(std::mem::replace(&mut row, vec![String::new()]));
                        touched = false;
                        state = Csv::Start;
                    }
                    c => {
                        push_char(&mut row, c);
                        state = Csv::Field;
                    }
                },
            }
        }
        if touched {
            parsed.push(row);
        }
        let cut = Cut::of(
            parsed.len().saturating_sub(1),
            parsed.first().map_or(0, Vec::len),
        );
        let mut lines = parsed.into_iter();
        let mut head = lines.next().unwrap_or_default();
        head.truncate(MAX_COLS);
        let rows = lines
            .take(MAX_ROWS)
            .map(|mut r| {
                r.truncate(head.len());
                r.resize(head.len(), String::new());
                r
            })
            .collect();
        Table { head, rows, cut }
    }

    fn from_json(items: &[serde_json::Value]) -> Table {
        let cell = |v: &serde_json::Value| match v {
            serde_json::Value::String(s) => s.clone(),
            v => v.to_string(),
        };
        // Every column is counted (names only, bounded by the input) so the cut can say how many there were.
        let mut head: Vec<String> = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let mut widest = 0;
        for item in items {
            match item {
                serde_json::Value::Object(o) => {
                    for k in o.keys().filter(|k| seen.insert(k.as_str())) {
                        head.push(k.clone());
                    }
                }
                serde_json::Value::Array(a) => widest = widest.max(a.len()),
                _ => {}
            }
        }
        head.extend((head.len()..widest).map(|i| (i + 1).to_string()));
        let cut = Cut::of(items.len(), head.len());
        head.truncate(MAX_COLS);
        // An array of scalars has no keys to name its one column; name it "1" like arrays of arrays.
        if head.is_empty() && !items.is_empty() {
            head.push("1".to_string());
        }
        let width = head.len().max(1);
        let rows = items
            .iter()
            .take(MAX_ROWS)
            .map(|item| {
                let mut r: Vec<String> = match item {
                    serde_json::Value::Object(o) => head
                        .iter()
                        .map(|k| o.get(k).map(cell).unwrap_or_default())
                        .collect(),
                    serde_json::Value::Array(a) => a.iter().map(cell).collect(),
                    v => vec![cell(v)],
                };
                r.truncate(width);
                r.resize(width, String::new());
                r
            })
            .collect();
        Table { head, rows, cut }
    }

    /// Rows ordered by the column named `by` (a leading `-` reverses): as numbers where both cells read as one,
    /// else as text. A column that isn't there leaves the order alone.
    pub fn sort(&mut self, by: &str) {
        let (name, down) = by.strip_prefix('-').map_or((by, false), |n| (n, true));
        let Some(i) = self.head.iter().position(|h| h.eq_ignore_ascii_case(name)) else {
            return;
        };
        self.sort_at(i, down);
    }

    /// Rows ordered by column `i` (reversed when `down`): for duplicate headers, where the name
    /// cannot say which column was meant.
    pub fn sort_at(&mut self, i: usize, down: bool) {
        if i >= self.head.len() {
            return;
        }
        // One rule for the whole column, decided once: per-pair numeric/text mixing is intransitive
        // ("2" < "10" numerically, "10" < "1a" < "2" as text) and std sort may panic on it.
        let numeric_col = self.numeric_at(i);
        self.rows.sort_by(|a, b| {
            let sa = a.get(i).map_or("", String::as_str);
            let sb = b.get(i).map_or("", String::as_str);
            let order = match numeric_col {
                // A blank cell is missing, not zero: it goes last whichever way the column runs.
                true => match (sa.trim().is_empty(), sb.trim().is_empty()) {
                    (true, true) => return std::cmp::Ordering::Equal,
                    (true, false) => return std::cmp::Ordering::Greater,
                    (false, true) => return std::cmp::Ordering::Less,
                    (false, false) => sa
                        .trim()
                        .parse::<f64>()
                        .unwrap_or(0.0)
                        .total_cmp(&sb.trim().parse().unwrap_or(0.0)),
                },
                false => sa.to_lowercase().cmp(&sb.to_lowercase()),
            };
            match down {
                true => order.reverse(),
                false => order,
            }
        });
    }

    /// Whether column `i` is numbers: at least one filled cell, and every filled cell a finite number (a blank is
    /// missing, so it doesn't turn a numeric column into text).
    fn numeric_at(&self, i: usize) -> bool {
        let filled = || {
            self.rows
                .iter()
                .filter_map(|r| r.get(i))
                .map(|c| c.trim())
                .filter(|c| !c.is_empty())
        };
        filled().next().is_some() && filled().all(|c| c.parse::<f64>().is_ok_and(f64::is_finite))
    }

    /// The columns whose every filled cell is a number, by index: what a plot draws.
    pub fn numeric(&self) -> Vec<usize> {
        (0..self.head.len())
            .filter(|&i| self.numeric_at(i))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(s: &str) -> Vec<String> {
        s.split(' ').map(str::to_owned).collect()
    }

    #[test]
    fn every_kind_round_trips() {
        for (kind, name) in KINDS {
            let show = Show {
                kind: *kind,
                src: "/tmp/a b:c.png".into(),
                opens: Opens::Line,
                cols: 40,
                rows: 12,
                argv: words("scee a.png --cols 40"),
            };
            let body = show.encode();
            assert!(body.starts_with(&format!("kind={name}:")));
            let fields: Vec<(String, String)> = body
                .split(':')
                .filter_map(|f| f.split_once('='))
                .map(|(k, v)| (k.to_owned(), v.to_owned()))
                .collect();
            assert_eq!(Show::decode(&fields), Some(show));
        }
    }

    #[test]
    fn flags_read_and_rewrite() {
        let cases: &[(&str, &str, Option<&str>, Option<&str>, &str)] = &[
            // argv, flag, read, set to, gives
            (
                "scee a.png",
                "cols",
                None,
                Some("40"),
                "scee a.png --cols 40",
            ),
            (
                "scee a.png --cols 30",
                "cols",
                Some("30"),
                Some("40"),
                "scee a.png --cols 40",
            ),
            (
                "scee a.png --cols=30",
                "cols",
                Some("30"),
                Some("40"),
                "scee a.png --cols 40",
            ),
            (
                "scee f.mp4 --at 10 --cols 50",
                "at",
                Some("10"),
                Some("1:20"),
                "scee f.mp4 --cols 50 --at 1:20",
            ),
            (
                "scee d.csv --sort size",
                "sort",
                Some("size"),
                Some("-size"),
                "scee d.csv --sort -size",
            ),
            (
                "scee d.csv --sort size",
                "sort",
                Some("size"),
                None,
                "scee d.csv",
            ),
            (
                "scee d.csv --as plot --from 2",
                "to",
                None,
                Some("9"),
                "scee d.csv --as plot --from 2 --to 9",
            ),
            (
                "scee p.pdf --page 2 --page 3",
                "page",
                Some("3"),
                Some("4"),
                "scee p.pdf --page 4",
            ),
            (
                "scee p.jpg --light 10",
                "warmth",
                None,
                Some("-5"),
                "scee p.jpg --light 10 --warmth -5",
            ),
            (
                "scee p.jpg --colour 5",
                "colour",
                Some("5"),
                Some("0"),
                "scee p.jpg --colour 0",
            ),
            (
                "scee -- --cols",
                "cols",
                None,
                Some("20"),
                "scee --cols 20 -- --cols",
            ),
            (
                "scee s.mp3 --cols",
                "cols",
                None,
                Some("20"),
                "scee s.mp3 --cols 20",
            ),
        ];
        for (argv, flag, read, set, gives) in cases {
            let show = Show {
                kind: Kind::Image,
                src: String::new(),
                opens: Opens::Line,
                cols: 1,
                rows: 1,
                argv: words(argv),
            };
            assert_eq!(show.flag(flag), *read, "{argv} {flag}");
            assert_eq!(show.rewrite(flag, *set).join(" "), *gives, "{argv} {flag}");
        }
    }

    #[test]
    fn sources_replaced() {
        let cases: &[(&str, &str)] = &[
            ("scee page.html", "scee https://x.io/"),
            (
                "scee --rows 12 page.html --cols 70",
                "scee --rows 12 https://x.io/ --cols 70",
            ),
            ("scee --rows=12 page.html", "scee --rows=12 https://x.io/"),
            ("scee", "scee https://x.io/"),
            ("scee -- --page.html", "scee -- https://x.io/"),
            (
                "scee --cols 70 -- --page.html",
                "scee --cols 70 -- https://x.io/",
            ),
        ];
        for (argv, want) in cases {
            assert_eq!(
                with_source(&words(argv), "https://x.io/").join(" "),
                *want,
                "{argv}"
            );
        }
    }

    #[test]
    fn quoting_and_times() {
        let cases: &[(&[&str], &str)] = &[
            (&["scee", "a.png"], "scee a.png"),
            (&["scee", "my photo.png"], "scee 'my photo.png'"),
            (&["scee", "it's.png"], r"scee 'it'\''s.png'"),
            (&["scee", ""], "scee ''"),
            (&["scee", "https://x.io/a?b=1"], "scee 'https://x.io/a?b=1'"),
        ];
        for (argv, line) in cases {
            let argv: Vec<String> = argv.iter().map(|w| (*w).to_owned()).collect();
            assert_eq!(quote(&argv), *line);
        }
        // (the shell's program, the word, the line)
        let shells: &[(&str, &str, &str)] = &[
            ("/usr/bin/zsh", "it's here", r"'it'\''s here'"),
            ("bash", "a $b \\c", r"'a $b \c'"),
            ("fish", "it's $b\\", r"'it\'s $b\\'"),
            ("powershell.exe", "it's here", "'it''s here'"),
            (r"C:\tools\pwsh.exe", "a\u{2019};b", "'a\u{2019}\u{2019};b'"),
            ("pwsh", r"C:\Users\me", r"C:\Users\me"),
            ("cmd.exe", r"C:\My Files & more", r#""C:\My Files & more""#),
        ];
        for (shell, word, line) in shells {
            let got = quote_for(Dialect::of(shell), &[(*word).to_owned()]);
            assert_eq!(got, *line, "{shell} {word}");
        }
        let times: &[(&str, Option<f64>, &str)] = &[
            ("90", Some(90.0), "1:30"),
            ("1:20", Some(80.0), "1:20"),
            ("1:02:03", Some(3723.0), "1:02:03"),
            ("0:05", Some(5.0), "0:05"),
            ("x", None, ""),
            ("-5", Some(0.0), "0:00"),
            ("0", Some(0.0), "0:00"),
            ("nan", None, ""),
            ("inf", None, ""),
            ("-inf", None, ""),
            ("1:nan", None, ""),
            ("1e400", None, ""),
        ];
        for (text, secs, back) in times {
            assert_eq!(seconds(text), *secs, "{text}");
            if let Some(s) = secs {
                assert_eq!(clock(*s), *back);
            }
        }
    }

    #[test]
    fn sizes_and_pages_from_the_escape() {
        let sizes: &[(&str, &str, &str, Option<(u16, u16)>)] = &[
            // name, cols, rows, read as
            ("plain", "40", "12", Some((40, 12))),
            ("zero is the least", "0", "0", Some((1, 1))),
            ("u16 max is the most", "65535", "1", Some((1000, 1))),
            ("past u16 is the most", "70000", "5", Some((1000, 5))),
            ("the edge itself", "1000", "1001", Some((1000, 1000))),
            ("negative drops it", "-1", "5", None),
            ("nan drops it", "nan", "5", None),
            ("inf drops it", "40", "inf", None),
            ("empty drops it", "", "1", None),
        ];
        for (name, cols, rows, want) in sizes {
            let fields: Vec<(String, String)> = [
                ("kind", "image"),
                ("src", "YQ=="),
                ("cols", cols),
                ("rows", rows),
            ]
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
            let got = Show::decode(&fields).map(|s| (s.cols, s.rows));
            assert_eq!(got, *want, "{name}");
        }
        let pages: &[(&str, u32)] = &[
            ("scee p.pdf", 1),
            ("scee p.pdf --page 7", 7),
            ("scee p.pdf --page 0", 1),
            ("scee p.pdf --page -3", 1),
            ("scee p.pdf --page 4294967295", u32::MAX),
            ("scee p.pdf --page 4294967296", 1),
            ("scee p.pdf --page x", 1),
            ("scee p.pdf --page=2 --page 5", 5),
        ];
        for (argv, want) in pages {
            let show = Show {
                kind: Kind::Pdf,
                src: String::new(),
                opens: Opens::Line,
                cols: 1,
                rows: 1,
                argv: words(argv),
            };
            assert_eq!(show.page(), *want, "{argv}");
        }
    }

    #[test]
    fn tables_parse() {
        let cases: &[(&str, &[&str], &[&[&str]])] = &[
            ("a,b\n1,2\n3,4\n", &["a", "b"], &[&["1", "2"], &["3", "4"]]),
            ("a\tb\n1\t2", &["a", "b"], &[&["1", "2"]]),
            (
                "n,q\n\"x, y\",\"say \"\"hi\"\"\"\n",
                &["n", "q"],
                &[&["x, y", "say \"hi\""]],
            ),
            ("a,b,c\n1\n", &["a", "b", "c"], &[&["1", "", ""]]),
            ("a,b\n\n1,2\n\n", &["a", "b"], &[&["1", "2"]]),
            // A quote mid-field is a literal quote, not a mode switch.
            ("a,b\n5\" pipe,x\n", &["a", "b"], &[&["5\" pipe", "x"]]),
            // A quoted field may span lines.
            ("a,b\n\"x\ny\",z\n", &["a", "b"], &[&["x\ny", "z"]]),
            // CRLF rows.
            ("a,b\r\n1,2\r\n", &["a", "b"], &[&["1", "2"]]),
            (
                r#"[{"a":1,"b":"x"},{"b":"y","c":true}]"#,
                &["a", "b", "c"],
                &[&["1", "x", ""], &["", "y", "true"]],
            ),
            ("[[1,2],[3]]", &["1", "2"], &[&["1", "2"], &["3", ""]]),
            ("", &[], &[]),
        ];
        for (text, head, rows) in cases {
            let t = Table::parse(text);
            assert_eq!(t.head, *head, "{text}");
            let want: Vec<Vec<String>> = rows
                .iter()
                .map(|r| r.iter().map(|c| (*c).to_owned()).collect())
                .collect();
            assert_eq!(t.rows, want, "{text}");
        }
    }

    #[test]
    fn tables_sort() {
        let text = "name,size\nb,10\nA,9\nc,100\n";
        let cases: &[(&str, &[&str])] = &[
            ("name", &["A", "b", "c"]),
            ("-name", &["c", "b", "A"]),
            ("size", &["A", "b", "c"]),
            ("-size", &["c", "b", "A"]),
            ("SIZE", &["A", "b", "c"]),
            ("nope", &["b", "A", "c"]),
        ];
        for (by, order) in cases {
            let mut t = Table::parse(text);
            t.sort(by);
            let got: Vec<&str> = t.rows.iter().map(|r| r[0].as_str()).collect();
            assert_eq!(got, *order, "{by}");
        }
        assert_eq!(Table::parse(text).numeric(), vec![1]);
    }

    #[test]
    fn tables_say_what_was_cut_and_blanks_are_missing() {
        let wide_csv = (0..MAX_COLS + 2)
            .map(|i| i.to_string())
            .collect::<Vec<_>>()
            .join(",");
        let tall_json = format!("[{}]", vec!["{\"a\":1}"; MAX_ROWS + 3].join(","));
        let wide_json = format!(
            "[{{{}}}]",
            (0..MAX_COLS + 1)
                .map(|i| format!("\"k{i}\":1"))
                .collect::<Vec<_>>()
                .join(",")
        );
        let tall_csv = format!("a\n{}", "1\n".repeat(MAX_ROWS + 5));
        // (name, text, what the table says it was cut from)
        let rows: [(&str, &str, Option<Cut>); 6] = [
            ("fits", "a,b\n1,2\n", None),
            (
                "wide csv",
                &wide_csv,
                Some(Cut {
                    rows: 0,
                    cols: MAX_COLS + 2,
                }),
            ),
            (
                "tall csv",
                &tall_csv,
                Some(Cut {
                    rows: MAX_ROWS + 5,
                    cols: 1,
                }),
            ),
            (
                "tall json",
                &tall_json,
                Some(Cut {
                    rows: MAX_ROWS + 3,
                    cols: 1,
                }),
            ),
            (
                "wide json",
                &wide_json,
                Some(Cut {
                    rows: 1,
                    cols: MAX_COLS + 1,
                }),
            ),
            ("json fits", "[{\"a\":1}]", None),
        ];
        for (name, text, cut) in rows {
            assert_eq!(Table::parse(text).cut, cut, "{name}");
        }
        // (name, csv, numeric columns, first column after sorting by it)
        let rows: [(&str, &str, Vec<usize>, &str); 4] = [
            ("one blank stays numeric", "w,v\n,3\n,\n,1\n", vec![1], "1"),
            ("all blank is no numbers", "w,v\n,\n,\n", vec![], ""),
            ("text stays text", "w,v\n,x\n,\n,1\n", vec![], ""),
            (
                "a blank sorts last, not as zero",
                "w,v\n,\n,-3\n,2\n",
                vec![1],
                "-3",
            ),
        ];
        for (name, text, numeric, first) in rows {
            let mut t = Table::parse(text);
            assert_eq!(t.numeric(), numeric, "{name}");
            t.sort("v");
            assert_eq!(t.rows[0].last().map(String::as_str), Some(first), "{name}");
        }
    }

    #[test]
    fn tables_are_capped_and_ragged_rows_are_safe() {
        // A header wider than the cap truncates, and every row matches it.
        let wide = format!(
            "{}\n1,2\n",
            (0..1000)
                .map(|i| i.to_string())
                .collect::<Vec<_>>()
                .join(",")
        );
        let t = Table::parse(&wide);
        assert_eq!(t.head.len(), MAX_COLS);
        assert!(t.rows.iter().all(|r| r.len() == MAX_COLS));
        // More rows than the cap keeps the first MAX_ROWS.
        let tall = format!("a\n{}", "1\n".repeat(MAX_ROWS + 5));
        assert_eq!(Table::parse(&tall).rows.len(), MAX_ROWS);
        // Hand-built ragged rows: sort/numeric read missing cells as absent, never panic.
        let mut ragged = Table {
            head: words("a b c"),
            rows: vec![words("2"), words("10 5"), vec![]],
            ..Table::default()
        };
        ragged.sort("c");
        ragged.sort("-a");
        assert_eq!(ragged.numeric(), vec![0, 1], "a missing cell is blank");
        // Duplicate headers sort by index, not by first match of the name.
        let mut dup = Table::parse("a,a\n2,1\n1,2\n");
        dup.sort_at(1, false);
        let firsts: Vec<&str> = dup.rows.iter().map(|r| r[0].as_str()).collect();
        assert_eq!(firsts, vec!["2", "1"]);
        // Mixed numeric/text column sorts as one text column (no intransitive comparator).
        let mut mixed = Table::parse("v\n2\n10\n1a\n");
        mixed.sort("v");
        let got: Vec<&str> = mixed.rows.iter().map(|r| r[0].as_str()).collect();
        assert_eq!(got, vec!["10", "1a", "2"]);
        // inf/NaN parse as f64 but are not drawable numbers.
        let t = Table::parse("v\ninf\n1\n");
        assert_eq!(t.numeric(), Vec::<usize>::new());
        let t = Table::parse("v\nNaN\n1\n");
        assert_eq!(t.numeric(), Vec::<usize>::new());
        // A BOM does not shred a JSON array into CSV, and a scalar array names its one column.
        assert_eq!(Table::parse("\u{feff}[[1,2]]").head, words("1 2"));
        let t = Table::parse("[3,4]");
        assert_eq!(t.head, words("1"));
        assert_eq!(t.numeric(), vec![0]);
        // Cell sizes saturate instead of overflowing away.
        assert_eq!(cells("99999999999999999999999"), Some(1000));
        assert_eq!(cells("0"), Some(1));
        assert_eq!(cells("-5"), None);
        // Empty argv round-trips as empty, not as one empty word.
        let show = Show {
            kind: Kind::Image,
            src: "a.png".into(),
            opens: Opens::Line,
            cols: 10,
            rows: 5,
            argv: Vec::new(),
        };
        let body = show.encode();
        let fields: Vec<(String, String)> = body
            .split(':')
            .filter_map(|kv| {
                kv.split_once('=')
                    .map(|(k, v)| (k.to_owned(), v.to_owned()))
            })
            .collect();
        assert_eq!(Show::decode(&fields), Some(show));
    }
}
