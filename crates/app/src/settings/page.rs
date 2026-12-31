//! The pane as drawn: the welcome, or the rail beside a page. A page is data (`data/settings.json` `rail`): its cards,
//! then every other row its roots hold in its Advanced fold.

use super::list::{Block, make};
use super::mode::{Event, Mode};
use super::rail::{Rail, rail};
use super::row::{Tip, tool};
use super::values::{Known, Walked};
use super::view::{Go, Open, View};
use super::{SHORTCUTS, Settings, SettingsEvent, toggle};
use crate::card::Cards;
use crate::controls::{self, Act, Dress, act, reach};
use crate::live;
use crate::look::{Look, Screen, hsla, keycaps, room};
use parallax::gpui::prelude::FluentBuilder as _;
use parallax::gpui::{
    AnyElement, AnyView, App, AppContext as _, Context, CornerShape, Div, FontWeight,
    InteractiveElement, IntoElement, MouseButton, MouseMoveEvent, ParentElement, Render, Role,
    SharedString, Stateful, StatefulInteractiveElement, Styled, StyledTransform as _, Window, div,
    px,
};
use parallax::icons::icon;
use parallax::prelude::ActiveTheme as _;
use parallax_style::transition::{Props, TransitionExt as _};
use scute_config::walk::{Item, Kind, Page, Part, Spot, under, words};
use serde_json::Value;
use std::rc::Rc;

/// What the settings stand on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ground {
    Solid,
    /// What the terminal is about to be: its frost with its ground on that.
    Terminal,
    /// The welcome's panel alone, with the field around it.
    Field,
}

/// The settings a card's part draws itself, so they are not rows as well.
const DRAWN: &[&str] = &["themes", SHORTCUTS];

fn drawn(path: &str) -> bool {
    DRAWN.iter().any(|root| under(path, root))
}

/// A quiet heading over the rows below it, as the menus' heads.
pub(super) fn head(look: &Look, words: String) -> AnyElement {
    div()
        .flex_none()
        .h(look.g(8.))
        // Over its rows' names.
        .pl(look.g(look.ui.settings.row.pad))
        .pt(look.g(2.))
        .flex()
        .items_center()
        .text_size(look.small())
        .text_color(hsla(look.roles.ink3))
        .child(words)
        .into_any_element()
}

impl Render for Settings {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Sized for the screen the window is on now, laid out for the window's room and lie.
        let screen = Screen::of(window, cx);
        if self.look.screen != screen {
            self.relook(screen, cx);
        }
        self.room = room(
            window.viewport_size().map(f32::from),
            self.look.ui.grid,
            &self.look.ui.fit,
        );
        let shape = rail(self.room);
        let look = self.look.clone();
        let r = &look.roles;
        let ui = &look.ui;
        let walked = self.walked(cx);
        let tip = {
            let look = look.clone();
            move |help: String, cx: &mut App| -> AnyView {
                cx.new(|_| Tip(help.into(), look.clone())).into()
            }
        };
        let inside: Vec<AnyElement> = match &self.view {
            View::Welcome(id) => self.welcome(
                id,
                (shape, window.viewport_size().map(f32::from)),
                &walked,
                tip,
                cx,
            ),
            View::Page(_) | View::Search { .. } | View::Found { .. } => {
                self.pages(shape, &walked, tip, cx)
            }
        };
        div()
            .id("settings")
            .key_context(super::CONTEXT)
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .flex()
            // The welcome is one column; a page stands beside its rail, or under it.
            .map(|d| match (self.dress(), shape) {
                (Dress::Page, Rail::Named | Rail::Icons) => d.flex_row(),
                (Dress::Page, Rail::Top) | (Dress::Welcome, _) => d.flex_col(),
            })
            .rounded(px(ui.pane.radius))
            .corner_shape(CornerShape::Continuous)
            .map(|d| match self.ground() {
                Ground::Terminal => d.backdrop(look.milk(ui.pane.frost)).child(
                    div()
                        .absolute()
                        .inset_0()
                        .bg(hsla(r.ground).opacity(ui.pane.opacity)),
                ),
                Ground::Solid => d.bg(hsla(r.ground)),
                Ground::Field => d,
            })
            .when(self.ground() != Ground::Field, |d| {
                d.shadow(look.shadows().sm)
            })
            .overflow_hidden()
            .font_family(SharedString::from(ui.kind.text.clone()))
            .text_size(look.text())
            .text_color(hsla(r.ink))
            .role(Role::Dialog)
            .aria_label("Settings")
            .on_key_down(cx.listener(Self::key))
            .on_mouse_move(cx.listener(|s, ev: &MouseMoveEvent, _, cx| {
                s.go(
                    Event::Move {
                        x: f32::from(ev.position.x),
                        left: ev.pressed_button == Some(MouseButton::Left),
                    },
                    cx,
                )
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|s, _, _, cx| s.go(Event::Up, cx)),
            )
            .children(inside)
    }
}

/// The sliders whose work is behind the terminal's text, which the settings lie over.
const PREVIEWS: &[&str] = &["ui/pane/opacity", "ui/pane/frost"];

impl Settings {
    /// What the settings stand on now.
    pub fn ground(&self) -> Ground {
        match self.dress() {
            Dress::Welcome => Ground::Field,
            Dress::Page if self.previews() => Ground::Terminal,
            Dress::Page => Ground::Solid,
        }
    }

    /// Whether what stands under the rows is as see-through as the terminal: while one of `PREVIEWS` is held.
    pub(super) fn previews(&self) -> bool {
        self.look.ui.pane.opacity < 1.
            && matches!(&self.mode, Mode::Slide { path, .. } if PREVIEWS.contains(&path.as_str()))
    }
}

/// Whether a row only stands over others.
fn heading(known: &Known) -> bool {
    matches!(known.row.kind, Kind::Group | Kind::List)
}

/// The rows of a fold, in order, by their places in `rows`, with how far each steps in: a step for each heading over it. A
/// root's own heading is said only where there are several roots, and one with nothing under it is left out.
fn folded(rows: &[Known], page: &Page) -> Vec<(usize, usize)> {
    let held = |k: &Known| {
        !drawn(&k.row.path)
            && (k.place.as_ref()).is_some_and(|at| at.page == page.id && at.spot == Spot::Fold)
    };
    let held: Vec<(usize, &Known)> = rows.iter().enumerate().filter(|(_, k)| held(k)).collect();
    let inside =
        |k: &Known, over: &Known| k.row.path != over.row.path && under(&k.row.path, &over.row.path);
    let said = |k: &Known| {
        let only = page.roots.len() == 1 && page.roots[0] == k.row.path;
        // A list or a map may be empty and still take what is added to it.
        let takes = k.row.kind == Kind::List || k.row.meta.map;
        !heading(k) || !only && (takes || held.iter().any(|(_, o)| inside(o, k)))
    };
    let mut over: Vec<&Known> = Vec::new();
    (held.iter().copied())
        .filter(|(_, k)| said(k))
        .map(|(i, k)| {
            let steps = over.iter().filter(|o| inside(k, o)).count();
            if heading(k) {
                over.push(k)
            }
            (i, steps)
        })
        .collect()
}

/// The blocks of these rows, each with how far it steps in.
fn row_blocks(walked: &Rc<Walked>, rows: &[(usize, usize)]) -> Vec<Block> {
    (rows.iter())
        .map(|&(ix, depth)| {
            let walked = walked.clone();
            let key = SharedString::from(walked.rows[ix].row.path.clone());
            let row = make(move |s, cx| {
                let k = &walked.rows[ix];
                s.row(&k.row, &k.now, k.shipped.as_ref(), depth, k.parent, cx)
            });
            (key, row)
        })
        .collect()
}

impl Settings {
    /// The rail and the page: one page, a search, or what a chord is bound to.
    fn pages(
        &mut self,
        shape: Rail,
        walked: &Rc<Walked>,
        tip: impl Fn(String, &mut App) -> AnyView + Clone + 'static,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let look = self.look.clone();
        let ui = &look.ui.settings.page;
        let query = self.view.query().trim().to_lowercase();
        // What the view shows: a page, a search or what a chord is bound to.
        let page = match &self.view {
            View::Page(id) => self.meta.page(id),
            View::Search { .. } | View::Found { .. } => None,
            // Drawn in its own arm.
            View::Welcome(_) => None,
        }
        .cloned();
        let page = page.as_ref();
        let on = page.map(|p| self.meta.opener(&p.id).unwrap_or(p).id.clone());
        let rail = self.rail_column(shape, on.as_deref(), cx);
        let themed = page.is_some_and(|p| self.holds(&p.id, Part::Themes));
        // What stands over the page, then the page.
        let mut body: Vec<Block> = Vec::new();
        match shape {
            Rail::Named => {}
            // With no words in the rail, the search and the import go over the page.
            Rail::Icons | Rail::Top => {
                let finder = make(|s, _| {
                    let (look, ui) = (&s.look, &s.look.ui.settings);
                    div()
                        .flex_none()
                        .pb(look.g(ui.page.card_gap))
                        .child(s.finder().max_w(look.g(ui.page.card / 2.)))
                        .into_any_element()
                });
                body.push(("finder".into(), finder));
                if self.importing().is_some() {
                    let field = make(|s, _| {
                        let gap = s.look.g(s.look.ui.settings.page.card_gap);
                        let field = s.importing().map(|d| d.flex_none().pb(gap));
                        div().children(field).into_any_element()
                    });
                    body.push(("import".into(), field));
                }
                if self.note("import").is_some() {
                    let note = make(|s, _| div().children(s.note("import")).into_any_element());
                    body.push(("import note".into(), note));
                }
            }
        }
        let shown = page.cloned();
        let title = make(move |s, cx| s.title(shown.as_ref(), cx).into_any_element());
        let key = page.map_or("results", |p| p.id.as_str());
        body.push((SharedString::from(format!("title {key}")), title));
        let [top, right, bottom, left] = ui.pad;
        let column = div()
            .id("settings-page")
            .flex_1()
            .min_w_0()
            .min_h_0()
            .pr(look.g(right))
            .pl(look.g(left))
            .line_height(look.g(look.ui.settings.line))
            .flex()
            .flex_col();
        let column = match page.filter(|_| themed) {
            // The themes scroll by themselves, under what stands over them.
            Some(page) => {
                let over: Vec<_> = body.iter().map(|(_, block)| block(self, cx)).collect();
                column
                    .pt(look.g(top))
                    .pb(look.g(ui.card_gap))
                    .children(over)
                    .children(self.themes_body(page, walked, cx))
            }
            None => {
                body.extend(match page {
                    Some(page) => self.page(page, walked, tip, cx),
                    None => self.results(&query, walked, cx),
                });
                let list = self.lay(body, cx);
                column.child(list.pt(look.g(top)).pb(look.g(bottom)).flex_1())
            }
        };
        let beside = div()
            .relative()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .child(column)
            .children((!crate::chrome::BAR_CROSS).then(|| self.corner(cx)));
        vec![rail.into_any_element(), beside.into_any_element()]
    }

    /// The cross in the page's corner, where the bar has none (`chrome::BAR_CROSS`).
    fn corner(&self, cx: &mut Context<Self>) -> Div {
        let (look, me) = (&self.look, cx.entity().downgrade());
        let inset = look.g(look.ui.settings.rail.pad[0]);
        let label = self.meta.words.close.clone();
        let close = tool("close-settings".into(), look, "x", label, move |_, cx| {
            let _ = me.update(cx, |_, cx| cx.emit(SettingsEvent::Close));
        });
        div().absolute().top(inset).right(inset).child(close)
    }

    /// The field the settings are pasted in, while one is open.
    pub(super) fn importing(&self) -> Option<Div> {
        match &self.mode {
            Mode::Import(typing) => Some(div().child(typing.field.clone())),
            Mode::Idle
            | Mode::Edit { .. }
            | Mode::AddKey { .. }
            | Mode::Colour { .. }
            | Mode::Bezier(_)
            | Mode::Scrub { .. }
            | Mode::Record { .. }
            | Mode::Slide { .. }
            | Mode::Hold { .. }
            | Mode::FindKey
            | Mode::Reset => None,
        }
    }

    /// The page's name, the way back from a page of a page, and its reset while something on it differs.
    fn title(&self, page: Option<&Page>, cx: &mut Context<Self>) -> Div {
        let (look, ui, said) = (&self.look, &self.look.ui.settings.page, &self.meta.words);
        let finding = matches!(self.mode, Mode::FindKey);
        let title = match (&self.view, page) {
            _ if finding => said.finding.clone(),
            (View::Found { chord, .. }, _) => said.bound.replace("{}", &keycaps(chord).join(" ")),
            (View::Page(_) | View::Search { .. } | View::Welcome(_), Some(p)) => p.name.clone(),
            (View::Page(_) | View::Search { .. } | View::Welcome(_), None) => said.results.clone(),
        };
        let back = page.and_then(|p| self.meta.opener(&p.id)).map(|opener| {
            let (id, me) = (opener.id.clone(), cx.entity().downgrade());
            tool(
                "page-back".into(),
                look,
                "chevron-left",
                said.back.clone(),
                move |_, cx| {
                    let _ = me.update(cx, |s, cx| s.turn(Go::Show(id.clone()), cx));
                },
            )
        });
        // What the reset puts back: all of the page's own settings, and nothing of another's.
        let keys = |path: &str| -> Vec<String> {
            let (now, shipped) = live::value(cx, path);
            let of = |v: Option<&Value>| v.and_then(Value::as_object).cloned().unwrap_or_default();
            let (now, shipped) = (of(now), of(shipped));
            let added = now.keys().filter(|k| !shipped.contains_key(*k));
            shipped.keys().chain(added).cloned().collect()
        };
        let own = page
            .map(|p| self.meta.own(&p.id, &keys))
            .unwrap_or_default();
        let differs: Vec<String> = (own.into_iter())
            .filter(|path| {
                let (now, shipped) = live::value(cx, path);
                now != shipped
            })
            .collect();
        let reset = (!differs.is_empty()).then(|| {
            let me = cx.entity().downgrade();
            tool(
                "reset-page".into(),
                look,
                "reset",
                said.reset_page.clone(),
                move |_, cx| {
                    let _ = me.update(cx, |s, cx| differs.iter().for_each(|p| s.reset(p, cx)));
                },
            )
        });
        // The shortcuts are found by their keys too, and what a chord does leads on to the next.
        let find = match (&self.view, page) {
            (View::Found { .. }, _) => true,
            (View::Page(_), Some(p)) => self.holds(&p.id, Part::Shortcuts),
            (View::Page(_) | View::Search { .. } | View::Welcome(_), _) => false,
        };
        let find = find.then(|| {
            let me = cx.entity().downgrade();
            let label = (Some("keyboard"), said.find_key.clone());
            act("find-key", look, label, Act::Plain, move |_, window, cx| {
                let _ = me.update(cx, |s, cx| {
                    window.focus(&s.focus, cx);
                    s.go(Event::Open(Mode::FindKey), cx)
                });
            })
        });
        div()
            .flex_none()
            .h(look.g(ui.title_row))
            .mb(look.g(ui.title_gap))
            .flex()
            .items_center()
            .gap(look.g(look.ui.settings.button.gap))
            .children(back)
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(look.g(ui.title))
                    .line_height(look.g(ui.title_row))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title),
            )
            .children(reset)
            .children(find)
    }

    /// A card with `rows` on it.
    pub(super) fn card(&self, rows: Vec<AnyElement>) -> Div {
        self.card_part(rows, [true, true])
    }

    /// A card, or one of the blocks a long card is cut into: with the card's top, and with its bottom.
    pub(super) fn card_part(&self, rows: Vec<AnyElement>, [top, bottom]: [bool; 2]) -> Div {
        let (look, ui) = (&self.look, &self.look.ui.settings.page);
        let none = px(0.);
        div()
            .flex_none()
            .w_full()
            .max_w(look.g(ui.card))
            .mb(look.g(ui.card_gap))
            .p(look.g(ui.card_pad))
            .flex()
            .flex_col()
            .rounded(look.g(ui.card_radius))
            .corner_shape(CornerShape::Continuous)
            .bg(hsla(look.card()))
            .shadow(look.shadows().sm)
            .when(!top, |d| d.pt(none).rounded_tl(none).rounded_tr(none))
            .when(!bottom, |d| {
                d.pb(none).mb(none).rounded_bl(none).rounded_br(none)
            })
            .children(rows)
    }

    /// Cards under quiet heads.
    pub(super) fn grouped(&self, groups: Vec<(String, Vec<Block>)>) -> Vec<Block> {
        (groups.into_iter())
            .filter(|(_, rows)| !rows.is_empty())
            .flat_map(|(name, rows)| {
                let cards = self.carded(&name, rows);
                [self.head_block(name)].into_iter().chain(cards)
            })
            .collect()
    }

    fn head_block(&self, name: String) -> Block {
        let key = SharedString::from(format!("head {name}"));
        (key, make(move |s, _| head(&s.look, name.clone())))
    }

    /// One page: its cards, then its fold; with no cards, its rows outright.
    fn page(
        &self,
        page: &Page,
        walked: &Rc<Walked>,
        tip: impl Fn(String, &mut App) -> AnyView + Clone + 'static,
        cx: &mut Context<Self>,
    ) -> Vec<Block> {
        let rest = folded(&walked.rows, page);
        let mut out: Vec<Block> = Vec::new();
        for (i, card) in page.cards.iter().enumerate() {
            match card.as_slice() {
                [Item::Part(Part::Shortcuts)] => {
                    let groups = self.shortcuts("", cx);
                    out.extend(self.grouped(groups))
                }
                [Item::Part(Part::Choices)] => {
                    let groups = self.choice_cards();
                    out.extend(self.grouped(groups))
                }
                items => {
                    let (owner, walked, tip, items) =
                        (page.clone(), walked.clone(), tip.clone(), items.to_vec());
                    let whole = make(move |s, cx| {
                        let rows: Vec<AnyElement> = (items.iter())
                            .flat_map(|item| s.item(&owner, item, &walked, tip.clone(), cx))
                            .collect();
                        match rows.is_empty() {
                            true => div().into_any_element(),
                            false => s.card(rows).into_any_element(),
                        }
                    });
                    out.push((SharedString::from(format!("part {} {i}", page.id)), whole))
                }
            }
        }
        match page.cards.is_empty() {
            true => out.extend(self.carded(&page.id, row_blocks(walked, &rest))),
            false if rest.is_empty() => {}
            false => {
                let owner = page.id.clone();
                let more = make(move |s, cx| {
                    let gap = s.look.g(s.look.ui.settings.rail.gap * 2.);
                    s.more(&owner, cx).mb(gap).into_any_element()
                });
                out.push((SharedString::from(format!("more {}", page.id)), more));
                out.extend(self.fold(page, walked, &rest, cx));
            }
        }
        out
    }

    /// What one entry of a card draws.
    fn item(
        &self,
        page: &Page,
        item: &Item,
        walked: &Walked,
        tip: impl Fn(String, &mut App) -> AnyView + Clone + 'static,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let look = &self.look;
        let said = &self.meta.words;
        let part = match item {
            Item::Part(part) => part,
            Item::Row(base) => {
                return (walked.rows.iter())
                    .filter(|k| k.place.as_ref().is_some_and(|at| at.base == *base))
                    .map(|k| {
                        let depth = k.row.path.matches('/').count() - base.matches('/').count();
                        self.row(&k.row, &k.now, k.shipped.as_ref(), depth, k.parent, cx)
                    })
                    .collect();
            }
        };
        match part {
            // Cards of their own (`page`).
            Part::Themes | Part::Shortcuts | Part::Choices => Vec::new(),
            Part::Recommend => {
                let every: Vec<String> = (live::design(cx).shell.recommend.iter())
                    .map(|r| r.tool.clone())
                    .collect();
                let ui = (Dress::Page, &self.row_ui());
                crate::card::recommendations(look, ui, tip, Cards::Tools(&every), cx)
            }
            Part::Agents => {
                let ui = (Dress::Page, &self.row_ui());
                crate::card::recommendations(look, ui, tip, Cards::Agents, cx)
            }
            Part::Skill => {
                let ui = (Dress::Page, &self.row_ui());
                crate::card::recommendations(look, ui, tip, Cards::Skill, cx)
            }
            Part::Licences => vec![self.said(&said.licences, &said.open, |_, _, cx| {
                Settings::open_licences(cx)
            })],
            Part::Lines => {
                let ui = (Dress::Page, &self.row_ui());
                crate::card::recommendations(look, ui, tip, Cards::Lines, cx)
            }
            Part::Rex => {
                let ui = (Dress::Page, &self.row_ui());
                let server = self.rex_server(cx);
                crate::card::rex::rows(look, ui, tip, server, cx)
            }
            Part::NeedsRex => {
                crate::card::rex::look_first(cx);
                match crate::card::rex::needed("", cx) {
                    Some(_) => {
                        let ui = (Dress::Page, &self.row_ui());
                        crate::card::rex::rows(look, ui, tip, None, cx)
                    }
                    None => Vec::new(),
                }
            }
            Part::Pair => self.pair_rows(cx),
            Part::Sample => vec![self.sample().into_any_element()],
            Part::About => vec![crate::update::about(look, cx)],
            Part::Welcome => vec![self.said(
                &said.welcome,
                &said.again,
                cx.listener(|s, _, _, cx| s.open(Open::Welcome, cx)),
            )],
            Part::News => vec![self.said(
                &said.news,
                &said.again,
                cx.listener(|s, _, _, cx| s.open(Open::News(""), cx)),
            )],
            Part::Folder => vec![self.said(&said.folder, &said.open, |_, _, cx| {
                Settings::open_folder(cx)
            })],
            Part::Pages => (page.pages.iter()).map(|p| self.page_row(p, cx)).collect(),
        }
    }

    /// A row that is its name and a button.
    fn said(
        &self,
        name: &str,
        label: &str,
        press: impl Fn(&parallax::gpui::ClickEvent, &mut Window, &mut App) + 'static,
    ) -> AnyElement {
        let (look, ui) = (&self.look, self.row_ui());
        controls::line(SharedString::from(format!("said {name}")), look, &ui)
            .child(div().flex_none().w(look.g(ui.name)).child(name.to_owned()))
            .child(act(
                SharedString::from(format!("say {name}")),
                look,
                (None, label.to_owned()),
                Act::Plain,
                press,
            ))
            .into_any_element()
    }

    /// The row that opens a page of this page.
    fn page_row(&self, page: &Page, cx: &mut Context<Self>) -> AnyElement {
        let (look, ui, id) = (&self.look, self.row_ui(), page.id.clone());
        let row = controls::line(SharedString::from(format!("open {id}")), look, &ui);
        reach(row, look)
            .cursor_pointer()
            .role(Role::Button)
            .aria_label(SharedString::from(page.name.clone()))
            .on_click(cx.listener(move |s, _, _, cx| s.turn(Go::Show(id.clone()), cx)))
            .child(
                div()
                    .flex_none()
                    .w(look.g(ui.name))
                    .child(page.name.clone()),
            )
            .child(icon("chevron-right").color(hsla(look.roles.ink3)))
            .into_any_element()
    }

    /// A few lines of a terminal in the type as it is set.
    fn sample(&self) -> Div {
        let (look, ui) = (&self.look, &self.look.ui.settings);
        let kind = &look.ui.kind;
        super::themes::picture(
            look,
            &self.meta.pictures.sample,
            &look.roles,
            (look.px(kind.size), look.px(kind.row)),
        )
        .p(look.g(ui.page.card_gap))
        .rounded(look.g(ui.row.radius))
    }

    /// The row that opens the page's Advanced fold, and shuts it.
    fn more(&self, page: &str, cx: &mut Context<Self>) -> Stateful<Div> {
        let (look, ui) = (&self.look, &self.look.ui.settings);
        let open = self.unfolded.contains(page);
        let (id, name) = (page.to_owned(), self.meta.words.advanced.clone());
        reach(div().id(SharedString::from(format!("more {id}"))), look)
            .flex_none()
            .self_start()
            .h(look.g(ui.page.more))
            .px(look.g(ui.row.pad))
            .flex()
            .items_center()
            .gap(look.g(ui.well.gap))
            .rounded(look.g(ui.row.radius))
            .corner_shape(CornerShape::Continuous)
            .cursor_pointer()
            .hover(|d| d.bg(look.wash(ui.row.hover)))
            .text_color(hsla(look.roles.ink2))
            .role(Role::Button)
            .aria_label(SharedString::from(name.clone()))
            .aria_expanded(open)
            .on_click(cx.listener(move |s, _, _, cx| {
                s.go(Event::Done, cx);
                toggle(&mut s.unfolded, &id);
                cx.notify()
            }))
            .child(
                icon(if open {
                    "chevron-down"
                } else {
                    "chevron-right"
                })
                .morphs(SharedString::from(format!("turn {}", page)))
                .color(hsla(look.roles.ink2)),
            )
            .child(name)
    }

    /// The fold's card while it is open. A short one slides in as one; a long one is a block a row, only those on show
    /// made, so it is there at once.
    fn fold(
        &self,
        page: &Page,
        walked: &Rc<Walked>,
        rows: &[(usize, usize)],
        cx: &mut Context<Self>,
    ) -> Vec<Block> {
        if !self.unfolded.contains(&page.id) {
            return Vec::new();
        }
        let blocks = row_blocks(walked, rows);
        if blocks.len() > self.look.ui.settings.page.long {
            return self.carded(&page.id, blocks);
        }
        let id = SharedString::from(format!("fold {}", page.id));
        let (motion, key) = (cx.theme().motion.clone(), id.clone());
        let slide = self.look.g(-self.look.ui.settings.page.slide);
        let card = make(move |s, cx| {
            let rows = blocks.iter().map(|(_, row)| row(s, cx)).collect();
            s.card(rows)
                .id(id.clone())
                .transition(Props::OPACITY | Props::TRANSLATE, motion.open.clone())
                .starting_style(move |s| s.opacity(0.).translate_y(slide))
                .into_any_element()
        });
        vec![(key, card)]
    }

    /// The themes' page: its bar, its fold while open, and the themes scrolling under them.
    fn themes_body(
        &mut self,
        page: &Page,
        walked: &Rc<Walked>,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let rest = folded(&walked.rows, page);
        let more = (!rest.is_empty()).then(|| self.more(&page.id, cx));
        let fold = (self.fold(page, walked, &rest, cx).iter())
            .map(|(_, block)| block(self, cx))
            .collect();
        self.themes_page(walked, more, fold, cx)
    }

    /// The search's hits under their pages' heads, or the actions a chord is bound to.
    fn results(&self, query: &str, walked: &Rc<Walked>, cx: &mut Context<Self>) -> Vec<Block> {
        let searching = !query.is_empty();
        let hit = |k: &Known| {
            let key = words(k.row.path.rsplit('/').next().unwrap_or_default());
            !heading(k)
                && !drawn(&k.row.path)
                && [&k.row.name, &key]
                    .iter()
                    .any(|s| s.to_lowercase().contains(query))
        };
        let hits: Vec<usize> = match searching {
            true => (0..walked.rows.len())
                .filter(|&i| hit(&walked.rows[i]))
                .collect(),
            false => Vec::new(),
        };
        let mut out: Vec<Block> = Vec::new();
        for page in self.meta.pages() {
            let here = |i: &&usize| {
                let place = walked.rows[**i].place.as_ref();
                place.is_some_and(|at| at.page == page.id)
            };
            let rows: Vec<(usize, usize)> = hits.iter().filter(here).map(|&i| (i, 0)).collect();
            let themes = searching
                && page.id == self.page_of("themes")
                && (walked.themes.iter()).any(|t| t.name.to_lowercase().contains(query));
            let keys = match page.id == self.page_of(SHORTCUTS) {
                true => self.shortcuts(query, cx),
                false => Vec::new(),
            };
            if !rows.is_empty() || themes {
                out.push(self.head_block(page.name.clone()));
            }
            if !rows.is_empty() {
                out.extend(self.carded(&page.id, row_blocks(walked, &rows)))
            }
            if themes {
                let (walked, query) = (walked.clone(), query.to_owned());
                let cards = make(move |s, cx| {
                    let cards = s.themes_named(&query, &walked, cx);
                    div().children(cards).into_any_element()
                });
                out.push(("themes named".into(), cards));
            }
            out.extend(self.grouped(keys))
        }
        if out.is_empty() {
            let nothing = make(|s, _| {
                div()
                    .text_color(hsla(s.look.roles.ink3))
                    .child(s.meta.words.nothing.clone())
                    .into_any_element()
            });
            out.push(("nothing".into(), nothing));
        }
        out
    }

    /// Your choices, each a switch after its name; what it means shows on hover. One whose settings all have a row on a
    /// card is not said twice on a page; the welcome, which has no such cards, says them all.
    pub(super) fn choice_cards(&self) -> Vec<(String, Vec<Block>)> {
        let page = self.dress() == Dress::Page;
        let carded =
            |path: &String| page && self.meta.place(path).is_some_and(|p| p.spot == Spot::Card);
        (self.meta.choices.iter())
            .map(|group| {
                let left = (group.choices.iter()).filter(|c| !c.set.keys().all(carded));
                let rows = left.map(|c| {
                    let whole = c.clone();
                    let key = SharedString::from(format!("choice {}", c.name));
                    let id = key.clone();
                    let row = make(move |s, cx| {
                        let (look, ui, c) = (&s.look, s.row_ui(), &whole);
                        let (is, set) = (crate::choices::on(c, cx), c.clone());
                        let row = controls::line(id.clone(), look, &ui)
                            .child(
                                div()
                                    .map(|d| match s.dress() {
                                        Dress::Page => d.flex_shrink(1.).w(look.g(ui.name_long)),
                                        Dress::Welcome => d.flex_1().min_w_0(),
                                    })
                                    .py(look.g(ui.gap / 4.))
                                    .child(c.name.clone()),
                            )
                            .child(controls::toggle(
                                SharedString::from(format!("is {}", c.name)),
                                c.name.clone(),
                                is,
                                move |to, _, cx| crate::choices::turn(&set, to, cx),
                            ));
                        s.tipped(row, c.about.clone()).into_any_element()
                    });
                    (key, row)
                });
                (group.name.clone(), rows.collect::<Vec<_>>())
            })
            .filter(|(_, rows)| !rows.is_empty())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use scute_config::walk::{DEFAULT_SETTINGS, Settings as Meta};

    fn known(meta: &Meta, path: &str, value: Value) -> Vec<Known> {
        (meta.walk(path, &value).into_iter())
            .map(|row| Known {
                now: row.value.clone(),
                shipped: None,
                place: meta.place(&row.path),
                parent: None,
                row,
            })
            .collect()
    }

    #[test]
    fn what_a_fold_holds() {
        let meta = Meta::parse(DEFAULT_SETTINGS).unwrap();
        let ui: Value = serde_json::from_str(scute_config::DEFAULT_UI).unwrap();
        let rows = known(&meta, "ui", ui);
        let of = |page: &str| folded(&rows, meta.page(page).unwrap());
        // (page, a row of its fold, how far it steps in; none: not there)
        let table = [
            ("text", "ui/type", Some(0)),
            ("text", "ui/type/weight", Some(1)),
            ("text", "ui/type/size", None),
            ("general", "ui/tabs/keepClosed", Some(0)),
            ("rex", "ui/rex", None),
            ("shortcuts", "ui/keys", None),
            ("shortcuts", "ui/keys/copy", None),
        ];
        for (page, path, want) in table {
            let at = of(page)
                .iter()
                .find(|(i, _)| rows[*i].row.path == path)
                .map(|(_, d)| *d);
            assert_eq!(at, want, "{page} {path}");
        }
        // Every heading has something under it.
        for page in meta.pages() {
            for (i, _) in of(&page.id) {
                let k = &rows[i];
                let full = of(&page.id)
                    .iter()
                    .map(|(o, _)| &rows[*o])
                    .any(|o| under(&o.row.path, &k.row.path) && o.row.path != k.row.path);
                let open = k.row.kind != Kind::Group || k.row.meta.map;
                assert!(full || open, "{} is empty on {}", k.row.path, page.id);
            }
        }
    }
}
