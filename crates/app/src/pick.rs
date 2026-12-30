//! A choice from a list, on Parallax's own widgets: a select where the list is short, a combobox that is typed in to
//! find one where it is long. The value is the caller's: it goes in at each draw, and what is picked comes out.

use crate::look::Look;
use parallax::ext::text_selection::Selection;
use parallax::gpui::{
    App, AppContext as _, ElementId, Entity, Focusable as _, InteractiveElement as _, IntoElement,
    Keystroke, ParentElement as _, RenderOnce, SharedString, Styled, Subscription, Window, div,
};
use parallax::widgets::select_list::contains;
use parallax::widgets::text_field::TextField;
use parallax::widgets::{
    Combobox, ComboboxEvent, ComboboxState, Select, SelectEvent, SelectItem, SelectState,
};
use std::cell::RefCell;
use std::rc::Rc;

type Picked = Rc<dyn Fn(SharedString, &mut Window, &mut App)>;

/// Which list it is: by how many it holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Short,
    /// Found by typing.
    Long,
}

fn kind(count: usize, most: usize) -> Kind {
    match count > most {
        true => Kind::Long,
        false => Kind::Short,
    }
}

#[derive(IntoElement)]
pub struct Pick {
    id: SharedString,
    label: SharedString,
    now: SharedString,
    /// What each stands for, and its words.
    items: Vec<(SharedString, SharedString)>,
    look: Look,
    picked: Picked,
}

impl Pick {
    pub fn new(
        id: SharedString,
        look: &Look,
        (label, now): (SharedString, SharedString),
        items: Vec<(SharedString, SharedString)>,
        picked: impl Fn(SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            id,
            label,
            now,
            items,
            look: look.clone(),
            picked: Rc::new(picked),
        }
    }
}

/// A list's state with what listens to it.
struct Held<S> {
    state: Entity<S>,
    _subs: Vec<Subscription>,
}

/// What is chosen, in the words the field shows.
type Name = Rc<RefCell<SharedString>>;

fn open(state: &Entity<ComboboxState>, window: &mut Window, cx: &mut App) {
    let field = state.read(cx).field().clone();
    if !field.focus_handle(cx).is_focused(window) {
        return;
    }
    field.update(cx, |f, cx| {
        let extent = f.text().len();
        f.set_selection(Selection { base: 0, extent }, window, cx)
    });
    if !state.read(cx).is_open() {
        window.dispatch_keystroke(Keystroke::parse("down").unwrap_or_default(), cx);
    }
}

impl RenderOnce for Pick {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let ui = &self.look.ui.menu;
        let width = self.look.g(ui.field);
        let items: Vec<SelectItem> = (self.items.iter())
            .map(|(value, words)| SelectItem::new(words.clone()).value(value.clone()))
            .collect();
        let at = self.items.iter().position(|(value, _)| *value == self.now);
        let key = |tag: &str| ElementId::from(SharedString::from(format!("{tag} {}", self.id)));
        let picked = self.picked;
        match kind(items.len(), ui.most) {
            Kind::Short => {
                let given = items.clone();
                let held = window.use_keyed_state(key("select"), cx, move |window, cx| {
                    let state = cx.new(|cx| SelectState::new(given, at, cx));
                    let on = cx.subscribe_in(
                        &state,
                        window,
                        move |_, state, _: &SelectEvent, window, cx| {
                            if let Some(v) = state.read(cx).selected_value().cloned() {
                                picked(v, window, cx)
                            }
                        },
                    );
                    Held {
                        state,
                        _subs: vec![on],
                    }
                });
                let state = held.read(cx).state.clone();
                state.update(cx, |s, cx| {
                    if s.items() != items {
                        s.set_items(items, window, cx)
                    }
                    if s.selected_index() != at {
                        s.set_selected_index(at, cx)
                    }
                });
                Select::new(self.id, &state)
                    .label(self.label)
                    .w(width)
                    .into_any_element()
            }
            Kind::Long => {
                // What is chosen stands first: it is what the open list is on, however far down it belongs.
                let mut items = items;
                if let Some(at) = at {
                    items[..=at].rotate_right(1);
                }
                let first = at.map(|_| 0);
                let (given, field) = (
                    items.clone(),
                    SharedString::from(format!("{} field", self.id)),
                );
                let words = at.map_or(SharedString::default(), |at| self.items[at].1.clone());
                let name = window.use_keyed_state(key("name"), cx, |_, _| Name::default());
                let name = name.read(cx).clone();
                name.replace(words);
                let held = window.use_keyed_state(key("combobox"), cx, move |window, cx| {
                    let state = cx.new(|cx| {
                        ComboboxState::new(given, first, |cx| TextField::new(field, cx), window, cx)
                            // The name that is there is no search yet: all of them show.
                            .with_filter({
                                let now = name.clone();
                                move |item, typed| {
                                    typed == now.borrow().as_ref() || contains(item, typed)
                                }
                            })
                    });
                    let on = cx.subscribe_in(
                        &state,
                        window,
                        move |_, state, ev: &ComboboxEvent, window, cx| {
                            if let (ComboboxEvent::Change(_), Some(v)) =
                                (ev, state.read(cx).selected_value().cloned())
                            {
                                picked(v, window, cx)
                            }
                        },
                    );
                    Held {
                        state,
                        _subs: vec![on],
                    }
                });
                let state = held.read(cx).state.clone();
                state.update(cx, |s, cx| {
                    if s.items() != items {
                        s.set_items(items, window, cx)
                    }
                    if s.selected_index() != first && !s.is_open() {
                        s.set_selected_index(first, window, cx)
                    }
                });
                let pressed = state.clone();
                div()
                    // A press anywhere on it opens the list, with the name marked so typing starts a search. One on
                    // the open list, or its arrow, is Parallax's own.
                    .capture_any_mouse_down(move |_, window, cx| {
                        let shut = !pressed.read(cx).is_open();
                        let state = pressed.clone();
                        if shut {
                            window.on_next_frame(move |window, cx| open(&state, window, cx))
                        }
                    })
                    .child(Combobox::new(self.id, &state).label(self.label).w(width))
                    .into_any_element()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_list_is_found_by_typing() {
        // (how many, the most of a short one, the list)
        let table = [(0, 8, Kind::Short), (8, 8, Kind::Short), (9, 8, Kind::Long)];
        for (count, most, want) in table {
            assert_eq!(kind(count, most), want, "{count} of {most}");
        }
    }
}
