//! The command palette's pure parts: what is being typed (one enum for every field the window has), how a row ranks
//! against the query, and how a key edits the text. The panel itself is `menu::panel` with a `Row::Typed` on top.

use parallax::gpui::Keystroke;

/// Which list the palette shows: its commands, or the second step of one that asks for more, in the same panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Commands,
    /// The query becomes tab `.0`'s name.
    Rename(usize),
    /// Folders to go to; the query may be a path of its own.
    Folder,
}

/// What the keys are typing into, when not the terminal.
#[derive(Clone, Debug, PartialEq)]
pub enum Typing {
    /// The palette: its step, its query and the lit row.
    Palette {
        step: Step,
        query: String,
        lit: usize,
    },
    /// A tab's new name, typed in place.
    Rename { tab: usize, text: String },
    /// The activity menu's filter.
    Filter { query: String },
}

impl Typing {
    pub fn text(&mut self) -> &mut String {
        match self {
            Typing::Palette { query, .. } => query,
            Typing::Rename { text, .. } => text,
            Typing::Filter { query } => query,
        }
    }
}

/// Puts a typed character into `text`; true when the key was one (no Ctrl, Alt or Cmd held).
pub fn type_into(text: &mut String, k: &Keystroke) -> bool {
    let m = &k.modifiers;
    match k.key_char.as_deref() {
        Some(c) if !m.control && !m.platform && !m.alt && !c.chars().any(char::is_control) => {
            text.push_str(c);
            true
        }
        _ => false,
    }
}

/// How well `text` answers `query`: every query character in order, case ignored. Runs of matched characters and
/// matches at a word's start score higher, as does a short text; `None` when it doesn't match at all.
pub fn score(query: &str, text: &str) -> Option<i32> {
    let text: Vec<char> = text.chars().flat_map(char::to_lowercase).collect();
    let mut at = 0;
    let mut total = 0;
    let mut last: Option<usize> = None;
    for q in query.chars().flat_map(char::to_lowercase) {
        if q.is_whitespace() {
            continue;
        }
        let found = text[at..].iter().position(|c| *c == q)? + at;
        let start = found == 0 || !text[found - 1].is_alphanumeric();
        total += 1 + 4 * i32::from(start) + 5 * i32::from(last.is_some_and(|l| l + 1 == found));
        last = Some(found);
        at = found + 1;
    }
    Some(total * 16 - i32::try_from(text.len()).unwrap_or(i32::MAX).min(15))
}

/// `rows` ranked best first against `query` (all of them, in order, when it's empty), at most `most`.
pub fn rank<T>(query: &str, rows: Vec<(String, T)>, most: usize) -> Vec<(String, T)> {
    if query.trim().is_empty() {
        return rows.into_iter().take(most).collect();
    }
    let mut scored: Vec<(i32, usize, (String, T))> = rows
        .into_iter()
        .enumerate()
        .filter_map(|(i, row)| score(query, &row.0).map(|s| (s, i, row)))
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    scored.into_iter().take(most).map(|(.., row)| row).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scores() {
        let cases: &[(&str, &str, bool)] = &[
            ("", "New tab", true),
            ("nt", "New tab", true),
            ("NEW", "new tab", true),
            ("tn", "New tab", false),
            ("split r", "Split right", true),
            ("x", "New tab", false),
        ];
        for (q, t, hit) in cases {
            assert_eq!(score(q, t).is_some(), *hit, "{q} in {t}");
        }
    }

    #[test]
    fn ranks_word_starts_and_runs_first() {
        let rows = ["Next theme", "New tab", "Close tab", "Use walnut"]
            .map(|r| (r.to_owned(), ()))
            .to_vec();
        let order = |q: &str| -> Vec<String> {
            rank(q, rows.clone(), 9).into_iter().map(|r| r.0).collect()
        };
        assert_eq!(order("tab")[..2], ["New tab", "Close tab"]);
        assert_eq!(order("nt")[0], "New tab");
        assert_eq!(order("wal"), ["Use walnut"]);
        let split = ["Show a picture with light", "Split down"]
            .map(|r| (r.to_owned(), ()))
            .to_vec();
        assert_eq!(rank("spl", split, 1)[0].0, "Split down");
        assert_eq!(order("").len(), 4);
        assert_eq!(rank("", rows, 2).len(), 2);
    }
}
