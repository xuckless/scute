//! The themes as cards, each a small terminal in its own colours. A press wears one; its pen, or a right click, opens its
//! colours over the cards. Only the cards on show are drawn.

use super::Settings;
use super::items::{add_theme, remove_theme};
use super::mode::{Event, Mode};
use super::row::on_hover;
use super::values::{Known, Walked, Worn};
use crate::controls::{Act, Dress, act, reach, segments};
use crate::live;
use crate::look::{Look, hsla};
use parallax::gpui::prelude::FluentBuilder as _;
use parallax::gpui::{
    AnyElement, Context, CornerShape, Div, InteractiveElement, IntoElement, KeyDownEvent,
    MouseButton, ParentElement, Pixels, Role, ScrollStrategy, SharedString, Stateful,
    StatefulInteractiveElement, Styled, StyledText, TextRun, canvas, div, uniform_list,
};
use parallax::icons::icon;
use scute_config::walk::{Kind, Picture, under};
use scute_config::{Rgb, Roles};
use serde_json::json;
use std::ops::Range;
use std::rc::Rc;

/// Which themes are shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Filter {
    All,
    Dark,
    Light,
}

const FILTERS: &[(Filter, &str)] = &[
    (Filter::All, "All"),
    (Filter::Dark, "Dark"),
    (Filter::Light, "Light"),
];

impl Filter {
    fn takes(self, theme: &Worn) -> bool {
        match self {
            Filter::All => true,
            Filter::Dark => !theme.light,
            Filter::Light => theme.light,
        }
    }
}

/// How many cards fit side by side in `width`, each at least `least` wide with `gap` between them.
fn columns(width: f32, least: f32, gap: f32) -> usize {
    (((width + gap) / (least + gap)) as usize).max(1)
}

/// The place in `shown` an arrow goes to from `at`, `cols` to a row.
fn beside(key: &str, at: usize, cols: usize, shown: usize) -> Option<usize> {
    let to = match key {
        "left" => at.checked_sub(1),
        "right" => Some(at + 1),
        "up" => at.checked_sub(cols),
        "down" => Some(at + cols),
        _ => None,
    };
    to.filter(|to| *to < shown)
}

/// A small terminal: its lines in the grid's own type, coloured by `roles`. (size of its text, height of its lines)
pub(super) fn picture(
    look: &Look,
    lines: &Picture,
    roles: &Roles,
    (size, line): (Pixels, Pixels),
) -> Div {
    let font = look.mono(false, false);
    div()
        .overflow_hidden()
        .whitespace_nowrap()
        .corner_shape(CornerShape::Continuous)
        .bg(hsla(roles.ground))
        .text_size(size)
        .line_height(line)
        .children(lines.iter().map(|pieces| {
            let runs = pieces.iter().map(|(ink, ground, words)| TextRun {
                len: words.len(),
                font: font.clone(),
                color: hsla(roles.named(ink)),
                background_color: (ground != "ground").then(|| hsla(roles.named(ground))),
                underline: None,
                strikethrough: None,
            });
            let words: String = pieces.iter().map(|(.., words)| words.as_str()).collect();
            div()
                .h(line)
                .child(StyledText::new(words).with_runs(runs.collect()))
        }))
}

impl Settings {
    /// The themes page under its title: what is shown and making one, the Advanced fold, a theme's colours when they
    /// are open, and the cards.
    pub(super) fn themes_page(
        &self,
        walked: &Rc<Walked>,
        more: Option<Stateful<Div>>,
        fold: Option<AnyElement>,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let (look, ui) = (&self.look, &self.look.ui.settings);
        let me = cx.entity().downgrade();
        let filters = (FILTERS.iter())
            .map(|(f, words)| (*f, (*words).to_owned(), *f == self.filter))
            .collect();
        let bar = div()
            .flex_none()
            .flex()
            .items_center()
            .gap(look.g(ui.page.card_gap))
            .mb(look.g(ui.page.card_gap))
            .child(segments(
                "themes shown".into(),
                look,
                self.meta.words.themes.clone(),
                filters,
                move |f, _, cx| {
                    let _ = me.update(cx, |s, cx| {
                        s.filter = f;
                        s.themes.scroll_to_item(0, ScrollStrategy::Top);
                        cx.notify()
                    });
                },
                cx,
            ))
            .child(
                act(
                    "theme-own",
                    look,
                    (Some("plus"), self.meta.words.own.clone()),
                    Act::Plain,
                    cx.listener(|s, _, _, cx| {
                        let worn = live::design(cx).ui.theme.clone();
                        add_theme(s, cx, &worn)
                    }),
                )
                .h(look.g(ui.number.height)),
            )
            .children(more.map(|d| d.h(look.g(ui.number.height))));
        let open = (self.dyeing.as_ref()).map(|path| self.dyes(path, walked, cx));
        let mut out = vec![bar.into_any_element()];
        out.extend(fold);
        out.extend(open);
        out.push(self.theme_list(walked, cx));
        out
    }

    /// Every theme the filter takes, as cards that scroll.
    pub(super) fn theme_list(&self, walked: &Rc<Walked>, cx: &mut Context<Self>) -> AnyElement {
        let (look, ui) = (&self.look, &self.look.ui.settings.themes);
        let shown: Rc<Vec<usize>> = Rc::new(
            (walked.themes.iter().enumerate())
                .filter(|(_, t)| self.filter.takes(t))
                .map(|(i, _)| i)
                .collect(),
        );
        let g = |n: f32| f32::from(look.g(n));
        let cols = columns(self.across.get(), g(ui.least), g(ui.gap));
        let (seen, me) = (self.across.clone(), cx.entity());
        // How wide the list is says how many cards go in a row: known once it is laid out, drawn again when it changes.
        let measure = canvas(
            move |b, window, _| {
                let width = f32::from(b.size.width);
                if seen.replace(width) != width {
                    window.on_next_frame(move |_, cx| me.update(cx, |_, cx| cx.notify()));
                }
            },
            |_, (), _, _| {},
        );
        let (all, keyed, keys) = (walked.clone(), walked.clone(), shown.clone());
        let list = uniform_list(
            "themes",
            shown.len().div_ceil(cols),
            cx.processor(move |s, rows: Range<usize>, _, cx| {
                rows.map(|row| {
                    let cards = shown.iter().skip(row * cols).take(cols).copied();
                    s.theme_row(&all, cards, cols, cx)
                })
                .collect::<Vec<_>>()
            }),
        );
        reach(div().id("theme-cards"), look)
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .max_w(look.g(ui.most))
            .rounded(look.g(ui.radius))
            .role(Role::ListBox)
            .aria_label(SharedString::from(self.meta.words.themes.clone()))
            // The arrows wear the one beside it, and bring it on show.
            .on_key_down(cx.listener(move |s, ev: &KeyDownEvent, _, cx| {
                let worn = &live::design(cx).ui.theme;
                let at = keys.iter().position(|i| keyed.themes[*i].name == *worn);
                let key = ev.keystroke.key.as_str();
                let to = match at {
                    Some(at) => beside(key, at, cols, keys.len()),
                    None => beside(key, 0, cols, keys.len()).map(|_| 0),
                };
                if let Some(to) = to {
                    cx.stop_propagation();
                    s.themes.scroll_to_item(to / cols, ScrollStrategy::Nearest);
                    s.apply("ui/theme", json!(keyed.themes[keys[to]].name), cx)
                }
            }))
            .child(measure.absolute().size_full())
            .child(list.track_scroll(&self.themes).size_full())
            .into_any_element()
    }

    /// One row of cards, `cols` wide though fewer are left.
    fn theme_row(
        &self,
        walked: &Walked,
        cards: impl Iterator<Item = usize>,
        cols: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (look, ui) = (&self.look, &self.look.ui.settings.themes);
        let gap = look.g(ui.gap);
        let mut row: Vec<AnyElement> = (cards)
            .map(|i| self.theme_card(i, &walked.themes[i], cx))
            .collect();
        row.resize_with(cols.max(row.len()), || {
            // As wide as a card, whose padding counts in what it takes of the row.
            div()
                .flex_1()
                .min_w_0()
                .p(look.g(ui.pad))
                .into_any_element()
        });
        div()
            .w_full()
            .pb(gap)
            .flex()
            .gap(gap)
            .children(row)
            .into_any_element()
    }

    fn theme_card(&self, i: usize, theme: &Worn, cx: &mut Context<Self>) -> AnyElement {
        let (look, all) = (&self.look, &self.look.ui.settings);
        let ui = &all.themes;
        let on = look.ui.theme == theme.name;
        let ink = if on {
            look.roles.accent
        } else {
            look.roles.ink
        };
        let path = format!("themes/{i}");
        let (wear, pen) = (theme.name.clone(), path.clone());
        let words = &self.meta.words;
        div()
            .id(SharedString::from(format!("theme {i}")))
            .group("row")
            .flex_1()
            .min_w_0()
            .p(look.g(ui.pad))
            .rounded(look.g(ui.radius))
            .corner_shape(CornerShape::Continuous)
            .cursor_pointer()
            .map(|d| match on {
                true => d.bg(look.act()),
                false => d.hover(|d| d.bg(look.wash(all.row.hover))),
            })
            .role(Role::ListBoxOption)
            .aria_label(SharedString::from(theme.name.clone()))
            .aria_selected(on)
            .on_click(cx.listener(move |s, _, _, cx| s.apply("ui/theme", json!(wear), cx)))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener({
                    let path = path.clone();
                    move |s, _, _, cx| match s.dress() {
                        Dress::Page => s.dye(&path, cx),
                        Dress::Welcome => {}
                    }
                }),
            )
            .child(
                picture(
                    look,
                    &self.meta.pictures.theme,
                    &theme.roles,
                    (look.g(ui.text), look.g(ui.line)),
                )
                .h(look.g(ui.picture))
                .rounded(look.g(ui.picture_radius))
                .py(look.g(ui.picture_pad[0]))
                .px(look.g(ui.picture_pad[1])),
            )
            .child(
                div()
                    .h(look.g(ui.name))
                    .px(look.g(ui.name_inset))
                    .flex()
                    .items_center()
                    .justify_between()
                    .text_color(hsla(ink))
                    .child(div().min_w_0().truncate().child(theme.name.clone()))
                    // Its colours are changed on their page; the welcome only wears one.
                    .children((self.dress() == Dress::Page).then(|| {
                        on_hover(div().id("pen"))
                            .flex_none()
                            .role(Role::Button)
                            .aria_label(SharedString::from(words.colours.clone()))
                            .on_click(cx.listener(move |s, _, _, cx| {
                                cx.stop_propagation();
                                s.dye(&pen, cx)
                            }))
                            .child(icon("pen").color(hsla(ink)))
                    })),
            )
            .into_any_element()
    }

    /// Opens the colours of the theme at `path` over the cards, or shuts them when they are open.
    pub(super) fn dye(&mut self, path: &str, cx: &mut Context<Self>) {
        self.go(Event::Done, cx);
        self.dyeing = (self.dyeing.as_deref() != Some(path)).then(|| path.to_owned());
        cx.notify()
    }

    /// A theme's own values: its colours side by side, whatever else it holds as rows, and what can be done with it.
    fn dyes(&self, path: &str, walked: &Walked, cx: &mut Context<Self>) -> AnyElement {
        let (look, ui, words) = (&self.look, &self.look.ui.settings, &self.meta.words);
        let held: Vec<&Known> = (walked.rows.iter())
            .filter(|k| k.row.path != path && under(&k.row.path, path))
            .collect();
        let (colours, rest): (Vec<&Known>, Vec<&Known>) =
            held.into_iter().partition(|k| k.row.kind == Kind::Colour);
        let rows: Vec<AnyElement> = (rest.into_iter())
            .map(|k| self.row(&k.row, &k.now, k.shipped.as_ref(), 0, k.parent, cx))
            .collect();
        let dyes: Vec<AnyElement> = colours.into_iter().map(|k| self.dye_well(k, cx)).collect();
        let picker = match &self.mode {
            Mode::Colour { path: p, .. } if under(p, path) => self.colour_picker(cx),
            Mode::Colour { .. }
            | Mode::Idle
            | Mode::Edit { .. }
            | Mode::AddKey { .. }
            | Mode::Import(_)
            | Mode::Bezier(_)
            | Mode::Scrub { .. }
            | Mode::Record { .. }
            | Mode::Slide { .. }
            | Mode::Hold { .. }
            | Mode::FindKey
            | Mode::Reset => None,
        };
        let (now, shipped) = live::value(cx, path);
        let name = now.and_then(|t| t["name"].as_str()).unwrap_or_default();
        // One that ships goes back; one the person made goes away.
        let undo: Option<(&String, fn(&mut Settings, &mut Context<Settings>, &str))> = match shipped
        {
            None => Some((&words.remove, remove_theme)),
            Some(s) if Some(s) != now => Some((&words.unchange, |s, cx, p| s.reset(p, cx))),
            Some(_) => None,
        };
        let (copy, shut, at) = (name.to_owned(), path.to_owned(), path.to_owned());
        let button =
            |id: &'static str, label: &String, kind, press: Press, cx: &mut Context<Self>| {
                act(
                    id,
                    look,
                    (None, label.clone()),
                    kind,
                    cx.listener(move |s, _, _, cx| press(s, cx)),
                )
            };
        let foot = div()
            .px(look.g(ui.row.pad))
            .py(look.g(ui.page.card_pad))
            .flex()
            .gap(look.g(ui.button.gap))
            .child(button(
                "dye-done",
                &words.done,
                Act::Plain,
                Box::new(move |s, cx| s.dye(&shut, cx)),
                cx,
            ))
            .child(button(
                "dye-copy",
                &words.duplicate,
                Act::Quiet,
                Box::new(move |s, cx| add_theme(s, cx, &copy)),
                cx,
            ))
            .children(undo.map(|(label, undo)| {
                button(
                    "dye-undo",
                    label,
                    Act::Quiet,
                    Box::new(move |s, cx| undo(s, cx, &at)),
                    cx,
                )
            }));
        self.card(rows)
            .child(
                div()
                    .px(look.g(ui.row.pad))
                    .py(look.g(ui.page.card_pad))
                    .flex()
                    .flex_wrap()
                    .gap(look.g(ui.button.gap))
                    .children(dyes),
            )
            .children(picker.map(|p| {
                div()
                    .px(look.g(ui.row.pad))
                    .py(look.g(ui.page.card_pad))
                    .flex()
                    .child(p)
            }))
            .child(foot)
            .into_any_element()
    }

    /// One of a theme's colours: a patch of it to press, over its name.
    fn dye_well(&self, known: &Known, cx: &mut Context<Self>) -> AnyElement {
        let (look, ui) = (&self.look, &self.look.ui.settings);
        let c = known.now.as_str().and_then(Rgb::parse);
        let c = c.unwrap_or(look.roles.ground);
        let path = known.row.path.clone();
        div()
            .w(look.g(ui.themes.colour))
            .flex()
            .flex_col()
            .gap(look.g(ui.rail.gap))
            .child(
                reach(div().id(SharedString::from(format!("dye {path}"))), look)
                    .h(look.g(ui.number.height))
                    .rounded(look.g(ui.number.radius))
                    .corner_shape(CornerShape::Continuous)
                    .bg(hsla(c))
                    .border(look.px(1.))
                    .border_color(look.wash(ui.row.hover))
                    .cursor_pointer()
                    .role(Role::Button)
                    .aria_label(SharedString::from(format!(
                        "{} {}",
                        known.row.name,
                        c.hex()
                    )))
                    .on_click(cx.listener(move |s, _, _, cx| s.pick_colour(&path, c, cx))),
            )
            .child(
                div()
                    .text_size(look.small())
                    .text_color(hsla(look.roles.ink2))
                    .child(known.row.name.clone()),
            )
            .children(self.note(&known.row.path))
            .into_any_element()
    }

    /// The themes whose name holds `query`, for the search.
    pub(super) fn themes_named(
        &self,
        query: &str,
        walked: &Walked,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let ui = &self.look.ui.settings.themes;
        let cards: Vec<Div> = (walked.themes.iter().enumerate())
            .filter(|(_, t)| t.name.to_lowercase().contains(query))
            .map(|(i, t)| {
                let card = self.theme_card(i, t, cx);
                div().w(self.look.g(ui.least)).flex().child(card)
            })
            .collect();
        (!cards.is_empty()).then(|| {
            div()
                .flex_none()
                .max_w(self.look.g(ui.most))
                .flex()
                .flex_wrap()
                .gap(self.look.g(ui.gap))
                .children(cards)
                .into_any_element()
        })
    }
}

/// What one of the buttons under a theme's colours does.
type Press = Box<dyn Fn(&mut Settings, &mut Context<Settings>)>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cards_side_by_side() {
        // (name, width, least, gap, columns)
        let table = [
            ("nothing measured yet", 0., 184., 8., 1),
            ("one", 200., 184., 8., 1),
            ("just two", 376., 184., 8., 2),
            ("almost two", 375., 184., 8., 1),
            ("five", 1000., 184., 8., 5),
        ];
        for (name, width, least, gap, want) in table {
            assert_eq!(columns(width, least, gap), want, "{name}");
        }
    }

    #[test]
    fn arrows_go_to_the_card_beside() {
        // (key, from, columns, themes, to)
        let table = [
            ("left", 0, 3, 7, None),
            ("left", 4, 3, 7, Some(3)),
            ("right", 6, 3, 7, None),
            ("right", 2, 3, 7, Some(3)),
            ("up", 2, 3, 7, None),
            ("up", 4, 3, 7, Some(1)),
            ("down", 3, 3, 7, Some(6)),
            ("down", 4, 3, 7, None),
            ("enter", 4, 3, 7, None),
        ];
        for (key, at, cols, shown, want) in table {
            assert_eq!(beside(key, at, cols, shown), want, "{key} from {at}");
        }
    }
}
