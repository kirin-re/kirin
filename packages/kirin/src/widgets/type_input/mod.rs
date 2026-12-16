//! Type name completion in every field where the user types a type.
//!
//! `TypeInput` is the field. Suggestions appear under it while the user types. The list scrolls and
//! follows the pointer. A click inserts a suggestion. The keys are:
//!
//! - Down opens the list, and Up and Down choose a suggestion.
//! - Enter inserts the chosen suggestion, or submits the text when none is chosen.
//! - Escape closes the list.
//!
//! Only the word at the caret is completed. Any pointer, array, or parameter list around the type
//! name is left as it is.
//!
//! [`offer`] and [`accept`] provide the same logic without a field for editors with their own
//! completion menu (e.g. declaration drafts in the decompiler).

mod input;
mod rows;

use std::rc::Rc;
use std::sync::Arc;

pub use input::TypeInputProps;
pub use rows::CompletionListProps;
use kirin_app::types::complete::{self as engine};
pub use kirin_app::types::complete::{Candidate, Completion, Vocabulary};
use kirin_core::{data::DataLayout, types::TypeTable};
use zgui::prelude::*;

/// Function that supplies the types that a field offers.
///
/// A field calls it when the user types so that edits made in the meantime are offered.
pub type TypeSource = Rc<dyn Fn() -> Arc<TypeTable>>;

/// Returns the completions to offer for the word at byte `caret` of `text`.
///
/// Returns `None` where no type name goes, or when no candidate other than the word already typed
/// remains.
pub fn offer(
    vocabulary: Vocabulary,
    text: &str,
    caret: usize,
    table: &TypeTable,
    layout: DataLayout,
) -> Option<Completion> {
    let found = engine::complete_in(vocabulary, text, caret, table, layout)?;
    let only_itself = found.items.len() == 1 && found.items[0].name == found.word;
    (!only_itself && !found.items.is_empty()).then_some(found)
}

/// Returns `text` with `candidate` in place of the completed word, with the caret byte after it.
///
/// Returns `None` if the completed word is no longer at its range in `text`, which means that the
/// rows are stale.
pub fn accept(
    text: &str,
    completion: &Completion,
    candidate: &Candidate,
) -> Option<(String, usize)> {
    (text.get(completion.range.clone()) == Some(completion.word.as_str()))
        .then(|| engine::apply(text, completion, candidate))
}

/// Tracks the suggestions that a type field offers across edits.
///
/// A caller that needs to know whether suggestions are showing creates one and passes it to
/// `TypeInput`. A table cell does this, because otherwise Up and Down move between table rows.
/// Without one, the field creates its own.
#[derive(Clone, Copy)]
pub struct TypeCompletion {
    found: RwSignal<Option<Rc<Completion>>, LocalStorage>,
    chosen: RwSignal<Option<usize>, LocalStorage>,
    closed: RwSignal<bool, LocalStorage>,
}

impl TypeCompletion {
    pub fn new() -> Self {
        Self {
            found: RwSignal::new_local(None),
            chosen: RwSignal::new_local(None),
            closed: RwSignal::new_local(true),
        }
    }

    /// Returns `true` while suggestions are showing.
    ///
    /// While they are showing, Up, Down, Enter, and Escape act on the list.
    pub fn showing(self) -> bool {
        !self.closed.get()
            && self
                .found
                .with(|f| f.as_ref().is_some_and(|c| !c.items.is_empty()))
    }

    /// Returns the same result as [`showing`](Self::showing) without tracking. Listeners use it.
    pub fn showing_untracked(self) -> bool {
        !self.closed.get_untracked()
            && self
                .found
                .with_untracked(|f| f.as_ref().is_some_and(|c| !c.items.is_empty()))
    }

    /// Closes the rows until the text changes again.
    pub fn close(self) {
        self.closed.set(true);
        self.chosen.set(None);
    }

    /// Offers the completions in `found` with no row chosen.
    fn show(self, found: Option<Completion>) {
        self.found.set(found.map(Rc::new));
        self.chosen.set(None);
        self.closed.set(false);
    }

    /// Moves the chosen row by `step` and wraps at either end.
    fn step(self, step: isize) {
        let count = self
            .found
            .with_untracked(|f| f.as_ref().map_or(0, |c| c.items.len()));
        if count == 0 {
            return;
        }
        let next = match self.chosen.get_untracked() {
            None if step < 0 => count - 1,
            None => 0,
            Some(at) => (at as isize + step).rem_euclid(count as isize) as usize,
        };
        self.chosen.set(Some(next));
    }

    fn completion(self) -> Option<Rc<Completion>> {
        self.found.get_untracked()
    }
}

impl Default for TypeCompletion {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kirin_core::types::{Provenance, TypeDef, TypeId, TypeKind};

    const LP64: DataLayout = DataLayout {
        pointer_bytes: 8,
        big_endian: false,
    };

    fn table() -> TypeTable {
        let mut table = TypeTable::default();
        table.insert(
            TypeId(1),
            TypeDef {
                name: "Node".into(),
                kind: TypeKind::Struct {
                    size: 16,
                    fields: Vec::new(),
                },
                comment: String::new(),
                provenance: Provenance::User,
            },
        );
        table
    }

    #[core::prelude::v1::test]
    fn completes_the_word_at_the_caret_keeping_what_surrounds_it() {
        let table = table();
        let text = "struct No *";
        let found = offer(Vocabulary::C, text, 9, &table, LP64).unwrap();
        let node = found.items.iter().find(|c| c.name == "Node").unwrap();
        let (text, caret) = accept(text, &found, node).unwrap();
        assert_eq!(text, "struct Node *");
        assert_eq!(caret, "struct Node".len());
    }

    #[core::prelude::v1::test]
    fn the_word_already_typed_is_not_offered_alone() {
        let table = table();
        assert!(offer(Vocabulary::C, "Node", 4, &table, LP64).is_none());
    }

    #[core::prelude::v1::test]
    fn rows_for_older_text_are_refused() {
        let table = table();
        let found = offer(Vocabulary::C, "No", 2, &table, LP64).unwrap();
        let first = found.items[0].clone();
        assert!(accept("Nx", &found, &first).is_none());
    }
}
