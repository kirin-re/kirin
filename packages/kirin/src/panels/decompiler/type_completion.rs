//! Type name completion in declarations.
//!
//! While the user edits a declaration (the prototype or the declaration of a local), the decompiler
//! suggests type names in a popup under the caret.
//!
//! The panel keeps a [`Scope`] up to date with the declarations in the shown code or in the draft
//! being edited. Completion reads only that scope and the text typed so far.

use std::ops::Range;
use std::sync::Arc;

use crate::widgets::type_input::{Vocabulary, offer};
use kirin_core::program::Program;
use kirin_core::types::TypeTable;

/// Declarations in which type names can be completed: the shown code and an open draft.
#[derive(Default)]
pub(crate) struct Scope {
    /// Program of the shown code. The names come from its types and layout.
    program: Option<Arc<Program>>,
    /// Declaration ranges in the shown code.
    regions: Vec<Range<usize>>,
    /// Length of the shown code in bytes.
    length: usize,
    /// Bytes of fixed text before and after the open draft.
    draft: Option<(usize, usize)>,
    /// If true, a keystroke may start a draft in a shown declaration.
    may_start: bool,
}

/// Offered type name.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Item {
    pub name: String,
    pub detail: String,
}

/// Open completion popup with its items and the selected item.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Completion {
    pub items: Vec<Item>,
    pub selected: usize,
    /// Byte range that an accepted item replaces.
    pub replaces: Range<usize>,
    /// Word typed in `replaces`. An item is accepted only while the text in that range is still
    /// this word.
    pub word: String,
}

impl Scope {
    /// Updates the scope for the code now shown after it changed.
    pub(crate) fn show(
        &mut self,
        program: Option<Arc<Program>>,
        result: &kirin_core::decompiler::DecompilerOutput,
    ) {
        self.program = program;
        self.regions = kirin_app::decompile::declarations::regions(result)
            .into_iter()
            .map(|region| region.range)
            .collect();
        self.length = result.code.len();
    }

    /// Sets the fixed text of the open draft and whether a keystroke may start a draft.
    pub(crate) fn draft(&mut self, fixed: Option<(usize, usize)>, may_start: bool) {
        self.draft = fixed;
        self.may_start = may_start;
    }

    pub(crate) fn program(&self) -> Option<&Arc<Program>> {
        self.program.as_ref()
    }

    /// Returns the declaration that contains `offset` in a document of `length` bytes.
    fn region(&self, offset: usize, length: usize) -> Option<Range<usize>> {
        if let Some((prefix, suffix)) = self.draft {
            let end = length.checked_sub(suffix)?;
            return (prefix <= offset && offset <= end).then_some(prefix..end);
        }
        if !self.may_start {
            return None;
        }
        // Before a draft begins, the only change to the code is the keystroke that starts it, and
        // that keystroke is in the declaration that it starts. The end of the declaration moves by
        // the change in length.
        let grown = length as isize - self.length as isize;
        self.regions.iter().find_map(|range| {
            let end = (range.end as isize + grown).max(range.start as isize) as usize;
            (range.start <= offset && offset <= end).then_some(range.start..end)
        })
    }

    /// Returns the type names from `table` to offer at `offset` of `text`.
    ///
    /// The names come from `crate::widgets::type_input::offer`, which every type field uses.
    pub(crate) fn complete(
        &self,
        text: &str,
        offset: usize,
        table: &TypeTable,
    ) -> Option<Completion> {
        let program = self.program.as_ref()?;
        let region = self.region(offset, text.len())?;
        let code = text.get(region.clone())?;
        let found = offer(
            Vocabulary::C,
            code,
            offset - region.start,
            table,
            program.layout,
        )?;
        Some(Completion {
            items: found
                .items
                .iter()
                .map(|item| Item {
                    name: item.name.clone(),
                    detail: if item.detail.is_empty() {
                        item.kind.to_owned()
                    } else {
                        format!("{} · {}", item.kind, item.detail)
                    },
                })
                .collect(),
            selected: 0,
            replaces: region.start + found.range.start..region.start + found.range.end,
            word: found.word,
        })
    }
}

/// Returns `true` if typing `inserted` starts completion.
pub(crate) fn triggers(inserted: &str) -> bool {
    !inserted.is_empty() && inserted.chars().all(|c| c.is_alphanumeric() || c == '_')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_draft_bounds_completion_by_its_fixed_text() {
        let scope = Scope {
            draft: Some((4, 3)),
            ..Scope::default()
        };
        // In "abc{ int x; }def", the draft is between the four bytes before it and the three bytes
        // after it.
        assert_eq!(scope.region(6, 20), Some(4..17));
        assert_eq!(scope.region(2, 20), None);
        assert_eq!(scope.region(18, 20), None);
    }

    #[test]
    fn a_keystroke_may_start_a_draft_in_a_shown_declaration() {
        let mut scope = Scope {
            regions: std::iter::once(10..20).collect(),
            length: 100,
            ..Scope::default()
        };
        assert_eq!(scope.region(12, 101), None);
        scope.draft(None, true);
        assert_eq!(scope.region(12, 101), Some(10..21));
        assert_eq!(scope.region(25, 101), None);
    }

    #[test]
    fn only_identifier_text_triggers() {
        assert!(triggers("u"));
        assert!(triggers("_8"));
        assert!(!triggers(" "));
        assert!(!triggers(""));
        assert!(!triggers("*"));
    }
}
