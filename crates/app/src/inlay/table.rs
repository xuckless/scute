//! Tables (csv, tsv, json), folders (`scee .`) and plots (`--as plot`). A click on a column's name sorts by it,
//! again the other way, and the command gets `--sort`. A plot draws each number column as a line over the rows
//! `--from` to `--to`.

use super::{Do, tell};
use crate::look::{Look, hsla};
use crate::pane::TermPane;
use parallax::gpui::prelude::FluentBuilder as _;
use parallax::gpui::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, ParentElement, ScrollHandle,
    SharedString, StatefulInteractiveElement, Styled, WeakEntity, div, px, relative,
};
use parallax::icons::icon;
use parallax_charts::LineChart;
use scute_config::scee::{Kind, Show, Table};
use std::path::Path;
use std::time::UNIX_EPOCH;

/// Byte counts in the words people read them in: (at least, divide by, ending).
const SIZES: &[(f64, f64, &str)] = &[
    (1e12, 1e12, "TB"),
    (1e9, 1e9, "GB"),
    (1e6, 1e6, "MB"),
    (1e3, 1e3, "kB"),
    (0., 1., "B"),
];

/// A folder as a table: name, size (bytes, so it sorts as a number) and when it changed (as text that sorts).
/// Only the `cap` smallest names are kept while reading (a bounded heap), and only those are statted: a huge folder
/// costs a pass over its names, not a sort or a stat of each.
pub fn files(dir: &Path, sort: &str, cap: usize) -> Result<Table, String> {
    let entries = std::fs::read_dir(dir).map_err(|_| format!("Can't read {}", dir.display()))?;
    let cap = cap.max(1);
    let mut kept = std::collections::BinaryHeap::with_capacity(cap + 1);
    for e in entries.flatten() {
        kept.push((e.file_name().to_string_lossy().into_owned(), e.path()));
        if kept.len() > cap {
            kept.pop();
        }
    }
    let named = kept.into_sorted_vec();
    let rows = named
        .into_iter()
        .map(|(name, path)| {
            let meta = std::fs::metadata(&path).ok();
            let dir = meta.as_ref().is_some_and(|m| m.is_dir());
            let size = meta
                .as_ref()
                .filter(|_| !dir)
                .map_or(String::new(), |m| m.len().to_string());
            let changed = meta
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map_or(String::new(), |d| date(d.as_secs()));
            vec![if dir { format!("{name}/") } else { name }, size, changed]
        })
        .collect();
    let mut t = Table {
        head: ["name", "size", "changed"].map(str::to_owned).to_vec(),
        rows,
        ..Table::default()
    };
    t.sort(sort);
    Ok(t)
}

/// Seconds since 1970 as `2026-12-17 03:20` (UTC), by the civil-from-days rule.
fn date(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let (h, m) = (secs / 3600 % 24, secs / 60 % 60);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mo = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(mo <= 2);
    format!("{y}-{mo:02}-{d:02} {h:02}:{m:02}")
}

pub fn draw(
    t: &Table,
    show: &Show,
    id: u64,
    scroll: &ScrollHandle,
    look: &Look,
    pane: &WeakEntity<TermPane>,
) -> AnyElement {
    match show.kind {
        Kind::Plot => plot(t, show, look),
        // A table and a folder are grids; the other kinds never hold a table.
        Kind::Table
        | Kind::Files
        | Kind::Image
        | Kind::Film
        | Kind::Audio
        | Kind::Web
        | Kind::Pdf
        | Kind::Page
        | Kind::Diff => grid(t, show, id, scroll, look, pane),
    }
}

fn grid(
    t: &Table,
    show: &Show,
    id: u64,
    scroll: &ScrollHandle,
    look: &Look,
    pane: &WeakEntity<TermPane>,
) -> AnyElement {
    let r = &look.roles;
    let ui = &look.ui;
    let row_h = px(ui.kind.row);
    let col_w = relative(1. / t.head.len().max(1) as f32);
    let sort = show.flag("sort").unwrap_or_default();
    let files = show.kind == Kind::Files;
    let cell = |text: String, colour| {
        div()
            .w(col_w)
            .flex_none()
            .px(px(ui.inlay.gap))
            .truncate()
            .text_color(hsla(colour))
            .child(SharedString::from(text))
    };
    let head = t.head.iter().enumerate().map(|(i, name)| {
        let on = sort.trim_start_matches('-').eq_ignore_ascii_case(name);
        div()
            .id(("inlay-sort", id * 1000 + i as u64))
            .w(col_w)
            .flex_none()
            .h_full()
            .px(px(ui.inlay.gap))
            .flex()
            .items_center()
            .gap(px(ui.inlay.gap / 2.))
            .cursor_pointer()
            .hover(|d| d.bg(hsla(r.ink).opacity(ui.inlay.hover)))
            .on_click(tell(pane, id, Do::Sort(i)))
            .child(
                div()
                    .truncate()
                    .text_color(hsla(if on { r.ink } else { r.ink2 }))
                    .child(SharedString::from(name.clone())),
            )
            .when(on, |d| {
                d.child(
                    icon(if sort.starts_with('-') {
                        "chevron-down"
                    } else {
                        "chevron-right"
                    })
                    .morphs(SharedString::from(format!("sort {name}")))
                    .color(hsla(r.ink3)),
                )
            })
            .into_any_element()
    });
    // What was left out, by the parser's caps (`cut`) or by drawing at most `max_rows`, is said in the last row.
    let shown = t.rows.len().min(ui.inlay.max_rows);
    let total = t.cut.map_or(t.rows.len(), |c| c.rows.max(t.rows.len()));
    let cut = (shown < total).then(|| {
        let words = super::cut_words(&ui.inlay.cut, shown, total);
        div()
            .h(row_h)
            .flex_none()
            .flex()
            .items_center()
            .px(px(ui.inlay.gap))
            .text_color(hsla(r.ink3))
            .child(SharedString::from(words))
    });
    let rows = t.rows.iter().take(ui.inlay.max_rows).map(|row| {
        div()
            .h(row_h)
            .flex_none()
            .flex()
            .items_center()
            .children(row.iter().enumerate().map(|(i, c)| {
                let text = match (files, i) {
                    (true, 1) => c.parse::<f64>().map_or(String::new(), |b| {
                        SIZES.iter().find(|(at, ..)| b >= *at).map_or(
                            String::new(),
                            |(_, by, end)| match *by == 1. {
                                true => format!("{b} {end}"),
                                false => format!("{:.1} {end}", b / by),
                            },
                        )
                    }),
                    _ => c.clone(),
                };
                cell(text, if i == 0 { r.ink } else { r.ink2 })
            }))
    });
    div()
        .size_full()
        .flex()
        .flex_col()
        .text_size(px(ui.kind.size))
        .font_family(SharedString::from(ui.kind.text.clone()))
        .child(
            div()
                .h(row_h)
                .flex_none()
                .flex()
                .items_center()
                .font_weight(FontWeight::MEDIUM)
                .border_b_1()
                .border_color(hsla(r.line))
                .children(head),
        )
        .child(
            div()
                .id(("inlay-rows", id))
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(scroll)
                .children(rows)
                .children(cut),
        )
        .into_any_element()
}

fn plot(t: &Table, show: &Show, look: &Look) -> AnyElement {
    let r = &look.roles;
    let number = |flag: &str, or: usize| {
        show.flag(flag)
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(or)
    };
    let to = number("to", t.rows.len()).min(t.rows.len());
    let from = number("from", 0).min(to);
    let numeric = t.numeric();
    let label = (0..t.head.len())
        .find(|i| !numeric.contains(i))
        .unwrap_or(usize::MAX);
    let colours = [r.accent, r.green, r.magenta, r.cyan, r.yellow, r.red];
    // Sampled to a bounded count: a plot redraws per frame and must not re-read every row to do it.
    let step = ((to - from) / 400).max(1);
    let shown: Vec<usize> = (from..to).step_by(step).collect();
    let cell = |row: &Vec<String>, c: usize| {
        row.get(c)
            .and_then(|s| s.trim().parse::<f64>().ok())
            .filter(|v| v.is_finite())
    };
    // Every line on one scale, so they read against each other.
    let values = t
        .numeric()
        .into_iter()
        .flat_map(|c| shown.iter().filter_map(move |&i| cell(&t.rows[i], c)));
    let (lo, hi) = values.fold((f64::MAX, f64::MIN), |(lo, hi), v| (lo.min(v), hi.max(v)));
    let (lo, hi) = if lo <= hi { (lo.min(0.), hi) } else { (0., 1.) };
    let lines = t.numeric().into_iter().enumerate().map(|(n, c)| {
        let rows: Vec<(String, f64)> = shown
            .iter()
            .map(|&i| {
                (
                    t.rows[i]
                        .get(label)
                        .cloned()
                        .unwrap_or_else(|| (i + 1).to_string()),
                    cell(&t.rows[i], c).unwrap_or(0.),
                )
            })
            .collect();
        div().absolute().inset_0().child(
            LineChart::new(rows)
                .id(("inlay-plot", n))
                .x(|p: &(String, f64)| SharedString::from(p.0.clone()))
                .y(|p: &(String, f64)| p.1)
                .stroke(hsla(colours[n % colours.len()]))
                .linear()
                .y_domain(lo, hi)
                .grid(n == 0)
                .x_axis(n == 0)
                .name(SharedString::from(
                    t.head.get(c).cloned().unwrap_or_default(),
                )),
        )
    });
    div()
        .relative()
        .size_full()
        .p(px(look.ui.inlay.pad))
        .text_size(px(look.ui.kind.size - 1.))
        .child(div().relative().size_full().children(lines))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_lists_its_least_names_to_the_cap() {
        let dir = std::env::temp_dir().join(format!("scute-files-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        for name in ["e", "b", "d", "a", "c"] {
            std::fs::write(dir.join(name), name).unwrap();
        }
        // name, cap, the names listed
        let rows: &[(&str, usize, &[&str])] = &[
            ("all", 10, &["a", "b", "c", "d", "e", "sub/"]),
            ("cut", 3, &["a", "b", "c"]),
            ("one", 1, &["a"]),
            ("zero is one", 0, &["a"]),
        ];
        for (name, cap, want) in rows {
            let t = files(&dir, "name", *cap).unwrap();
            let got: Vec<&str> = t.rows.iter().map(|r| r[0].as_str()).collect();
            assert_eq!(&got, want, "{name}");
        }
        assert!(files(&dir.join("nope"), "name", 3).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
