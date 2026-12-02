//! Type-name completion for any field a type is typed in, through the kit's
//! input list (`Input::new(&input).list(&types)`): rows appear under the field
//! while typing, scroll, follow the pointer and insert on click; Down opens
//! them, Up/Down choose, Enter inserts the chosen row (or submits the text
//! when none is chosen), Escape closes them.
//!
//! The list completes the word at the caret, where a type name goes, so a
//! pointer, array or parameter list around it is kept.
use gpui_kit::base::IndexPath;
use gpui_kit::component::{
    ActiveTheme,
    input::{InputState, Position},
    list::{ListDelegate, ListItem, ListState},
};
use gpui_kit::*;
use kirin_application::types::complete::{self, Completion, Vocabulary};
use kirin_domain::{data::DataLayout, types::TypeTable};
use std::rc::Rc;

/// The types a field offers: read when the user types, so edits made
/// meanwhile are offered.
pub type Source = Rc<dyn Fn(&App) -> TypeTable>;

pub struct TypeList {
    input: Entity<InputState>,
    vocabulary: Vocabulary,
    layout: DataLayout,
    source: Source,
    completion: Option<Completion>,
    selected: Option<usize>,
    /// Closed by Escape or an insertion since the last search.
    closed: bool,
}

/// The list for `input`; render the field as `Input::new(&input).list(&list)`.
pub fn list(
    input: &Entity<InputState>,
    vocabulary: Vocabulary,
    layout: DataLayout,
    source: Source,
    window: &mut Window,
    cx: &mut App,
) -> Entity<ListState<TypeList>> {
    let delegate = TypeList {
        input: input.clone(),
        vocabulary,
        layout,
        source,
        completion: None,
        selected: None,
        closed: true,
    };
    cx.new(|cx| ListState::new(delegate, window, cx))
}

impl TypeList {
    /// Rows are on offer: Up and Down belong to the list, not to whatever
    /// holds the field.
    pub fn showing(&self) -> bool {
        !self.closed
            && self
                .completion
                .as_ref()
                .is_some_and(|c| !c.items.is_empty())
    }
}

impl ListDelegate for TypeList {
    type Item = ListItem;

    fn perform_search(
        &mut self,
        _: &str,
        _: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> Task<()> {
        let state = self.input.read(cx);
        let text = state.value().to_string();
        let cursor = state.cursor();
        let table = (self.source)(cx);
        let mut found = complete::complete_in(self.vocabulary, &text, cursor, &table, self.layout);
        // Only the word itself, already typed: nothing to offer.
        if found
            .as_ref()
            .is_some_and(|c| c.items.len() == 1 && c.items[0].name == c.word)
        {
            found = None;
        }
        self.completion = found;
        self.selected = None;
        self.closed = false;
        Task::ready(())
    }

    fn items_count(&self, _: usize, _: &App) -> usize {
        self.completion.as_ref().map_or(0, |c| c.items.len())
    }

    fn render_item(
        &mut self,
        ix: IndexPath,
        _: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> Option<ListItem> {
        let item = self.completion.as_ref()?.items.get(ix.row)?;
        let muted = cx.theme().muted_foreground;
        Some(
            ListItem::new(ix.row).child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .w_full()
                    .min_w_0()
                    .text_xs()
                    .child(
                        div()
                            .w(px(64.))
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .text_color(muted)
                            .child(item.kind),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .font_family(cx.theme().mono_font_family.clone())
                            .child(item.name.clone()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_right()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .text_color(muted)
                            .child(item.detail.clone()),
                    ),
            ),
        )
    }

    fn set_selected_index(
        &mut self,
        ix: Option<IndexPath>,
        _: &mut Window,
        _: &mut Context<ListState<Self>>,
    ) {
        self.selected = ix.map(|ix| ix.row);
    }

    fn confirm(&mut self, _: bool, window: &mut Window, cx: &mut Context<ListState<Self>>) {
        let Some(completion) = &self.completion else {
            return;
        };
        let Some(candidate) = self.selected.and_then(|i| completion.items.get(i)) else {
            return;
        };
        let text = self.input.read(cx).value().to_string();
        // The text the rows were found for; anything else is stale.
        if text.get(completion.range.clone()) != Some(completion.word.as_str()) {
            return;
        }
        let (text, cursor) = complete::apply(&text, completion, candidate);
        let column = text[..cursor].encode_utf16().count() as u32;
        self.input.update(cx, |input, cx| {
            input.set_value(text, window, cx);
            input.set_cursor_position(Position::new(0, column), window, cx);
        });
        self.closed = true;
    }

    fn cancel(&mut self, _: &mut Window, _: &mut Context<ListState<Self>>) {
        self.closed = true;
    }
}
