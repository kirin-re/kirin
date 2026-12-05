//! Completes type names in any field that takes a type.
//!
//! The completion uses the GPUI Kit input list (`Input::new(&input).list(&types)`). Rows
//! appear under the field while typing, scroll, follow the pointer and insert on click.
//!
//! - Down opens the rows.
//! - Up and Down choose a row.
//! - Enter inserts the chosen row, or submits the text when no row is chosen.
//! - Escape closes the rows.
//!
//! The list completes the word at the caret, where a type name goes, so a pointer, array or
//! parameter list around the word is kept.

use gpui_kit::base::IndexPath;
use gpui_kit::component::{
    ActiveTheme,
    input::{InputState, Position},
    list::{ListDelegate, ListItem, ListState},
};
use gpui_kit::*;
use kirin_app::types::complete::{self, Completion, Vocabulary};
use kirin_core::{data::DataLayout, types::TypeTable};
use std::rc::Rc;

/// Callback that returns the types a field offers.
///
/// It is called each time the user types, so type edits made while the field is open are
/// offered too.
pub type Source = Rc<dyn Fn(&App) -> TypeTable>;

/// List delegate that offers type-name completions for a single input field.
pub struct TypeList {
    input: Entity<InputState>,
    vocabulary: Vocabulary,
    layout: DataLayout,
    source: Source,
    completion: Option<Completion>,
    selected: Option<usize>,

    /// If true, Escape or an insertion has closed the rows since the last search.
    closed: bool,
}

/// Creates the completion list for `input`.
///
/// Renders the field as `Input::new(&input).list(&list)`.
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
    /// Returns `true` if completion rows are showing.
    ///
    /// While rows show, Up and Down belong to the list and not to the view that holds the field.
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

        // The only candidate is the word already typed, so there is nothing to offer.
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

        // Rows found for different text are stale.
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
