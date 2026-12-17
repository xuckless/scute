//! Telling you what happened while you looked away: a desktop notification that brings its tab back (and takes a
//! reply where the desktop can), and an agent's numbered choices, read from what it said or from the screen.

use parallax::gpui::App;
use parallax_notifications::{Notification, show};

/// Shows a desktop notification; `id` comes back as the opened page when it's clicked or answered.
pub fn tell(id: String, title: &str, body: &str, reply: Option<&str>, cx: &mut App) {
    let n = Notification::new(id, title.to_owned()).body(body.to_owned());
    let n = match reply {
        Some(label) => n.reply(label.to_owned()),
        None => n,
    };
    let shown = show(n, cx);
    cx.spawn(async move |_| {
        if let Err(e) = shown.await {
            log::info!("notification: {e}");
        }
    })
    .detach();
}

/// An agent's numbered choices in `lines`: the last run of `1. Yes`, `2) No`... counting up from 1, each as (what to
/// type, what it says). A marker before the number (`❯`, `>`, a box edge) is left out.
pub fn choices<'a>(lines: impl IntoIterator<Item = &'a str>) -> Vec<(String, String)> {
    let mut runs: Vec<Vec<(String, String)>> = Vec::new();
    for line in lines {
        let rest = line.trim_start_matches(|c: char| !c.is_alphanumeric());
        let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
        let label = rest[digits.len()..].strip_prefix(['.', ')']).map(|l| {
            l.trim()
                .trim_end_matches(|c: char| !c.is_alphanumeric() && c != ')')
        });
        let n: Option<usize> = digits.parse().ok();
        match (n, label) {
            (Some(n), Some(label)) if !label.is_empty() => {
                let next = runs.last().map_or(1, |r| r.len() + 1);
                if n == 1 {
                    runs.push(Vec::new());
                } else if n != next {
                    continue;
                }
                if let Some(run) = runs.last_mut() {
                    run.push((digits, label.to_owned()));
                }
            }
            _ => {}
        }
    }
    runs.pop().filter(|r| r.len() > 1).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_choices() {
        let cases: &[(&[&str], &[&str])] = &[
            (
                &[
                    "Do you want to make this edit?",
                    "❯ 1. Yes",
                    "  2. Yes, and don't ask again",
                    "  3. No, and tell Claude what to do differently (esc)",
                ],
                &[
                    "Yes",
                    "Yes, and don't ask again",
                    "No, and tell Claude what to do differently (esc)",
                ],
            ),
            (&["│ 1) Allow │", "│ 2) Deny  │"], &["Allow", "Deny"]),
            (&["1. old", "2. old", "text", "1. A", "2. B"], &["A", "B"]),
            (&["1. alone"], &[]),
            (&["no choices here", "2024. a year"], &[]),
        ];
        for (lines, want) in cases {
            let got: Vec<String> = choices(lines.iter().copied())
                .into_iter()
                .map(|c| c.1)
                .collect();
            assert_eq!(got, *want, "{lines:?}");
        }
    }
}
