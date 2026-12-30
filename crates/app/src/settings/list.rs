//! A page as a list: what stands down it is made only while it is on show, so a page of hundreds of rows costs what a
//! screenful does, and the keyboard's walk scrolls to what it reaches.

use super::Settings;
use parallax::gpui::{
    AnyElement, Context, InteractiveElement, IntoElement, ListState, MouseButton, ParentElement,
    SharedString, Styled, Window, div, list,
};
use std::rc::Rc;

/// What draws one thing, when it is on show.
pub(super) type Make = Rc<dyn Fn(&Settings, &mut Context<Settings>) -> AnyElement>;

pub(super) fn make(f: impl Fn(&Settings, &mut Context<Settings>) -> AnyElement + 'static) -> Make {
    Rc::new(f)
}

/// One thing down a page, known by its key: what keeps its place keeps its height and the keyboard.
pub(super) type Block = (SharedString, Make);

impl Settings {
    /// A card holding `rows`. A long one is a block a row, each wearing its part of the card, so only those on show are
    /// made; a short one is one block.
    pub(super) fn carded(&self, key: &str, rows: Vec<Block>) -> Vec<Block> {
        let last = rows.len().saturating_sub(1);
        if rows.len() <= self.look.ui.settings.page.long {
            let card = make(move |s, cx| {
                let rows = rows.iter().map(|(_, row)| row(s, cx)).collect();
                s.card_part(rows, [true, true]).into_any_element()
            });
            return vec![(SharedString::from(format!("card {key}")), card)];
        }
        (rows.into_iter().enumerate())
            .map(|(i, (key, row))| {
                let part = make(move |s, cx| {
                    let row = row(s, cx);
                    s.card_part(vec![row], [i == 0, i == last])
                        .into_any_element()
                });
                (key, part)
            })
            .collect()
    }

    /// The blocks as a list that scrolls. Where they differ from last time, the list learns it; the rest stays put.
    pub(super) fn lay(
        &mut self,
        blocks: Vec<Block>,
        cx: &mut Context<Self>,
    ) -> parallax::gpui::List {
        let same = |(a, b): &(&(SharedString, _), &Block)| a.0 == b.0;
        let front = self.shown.iter().zip(&blocks).take_while(same).count();
        let back = (self.shown[front..].iter().rev())
            .zip(blocks[front..].iter().rev())
            .take_while(same)
            .count();
        let old = front..self.shown.len() - back;
        let new: Vec<_> = (blocks[front..blocks.len() - back].iter())
            .map(|(key, _)| (key.clone(), cx.focus_handle()))
            .collect();
        if !old.is_empty() || !new.is_empty() {
            let handles = new.iter().map(|(_, handle)| Some(handle.clone()));
            self.list.splice_focusable(old.clone(), handles);
            self.shown.splice(old, new);
        }
        let render = cx.processor(move |s: &mut Settings, ix: usize, _: &mut Window, cx| {
            let ((key, block), (_, handle)) = match (blocks.get(ix), s.shown.get(ix)) {
                (Some(block), Some(shown)) => (block, shown.clone()),
                (None, _) | (_, None) => return div().into_any_element(),
            };
            // A handle of its own says which block the keyboard is in. A press on it is still the pane's.
            div()
                .id(key.clone())
                .track_focus(&handle)
                .w_full()
                .flex()
                .flex_col()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|s, _, window, cx| {
                        if !window.default_prevented() {
                            window.focus(&s.focus, cx);
                            window.prevent_default();
                        }
                    }),
                )
                .child(block(s, cx))
                .into_any_element()
        });
        list(self.list.clone(), render)
    }

    /// Scrolls what the keyboard is on into view.
    pub(super) fn reveal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let at = (self.shown.iter()).position(|(_, h)| h.contains_focused(window, cx));
        if let Some(at) = at {
            self.list.scroll_to_reveal_item(at);
            cx.notify()
        }
    }

    /// An empty list, scrolled to its top, that keeps `overdraw` px made beyond each edge for the keyboard to walk into.
    pub(super) fn empty_list(overdraw: parallax::gpui::Pixels) -> ListState {
        ListState::new(0, parallax::gpui::ListAlignment::Top, overdraw)
    }
}
