//! Suggests type names in a popup under the caret while the user edits a declaration, either the
//! prototype or a local's.
//!
//! The panel keeps a [`Scope`] up to date with the declarations in the shown code or in the draft
//! being edited. Completion reads only that scope and the typed text.

use std::ops::Range;
use std::sync::Arc;

use crate::widgets::type_input::{Vocabulary, offer};
use kirin_core::program::Program;
use kirin_core::types::TypeTable;

#[derive(Default)]
pub(crate) struct Scope {
    program: Option<Arc<Program>>,
    /// Declaration ranges of the shown code, of `length` bytes.
    regions: Vec<Range<usize>>,
    length: usize,
    /// While a declaration is drafted: the fixed text before and after it.
    draft: Option<(usize, usize)>,
    may_start: bool,
}

/// One offered type name.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Item {
    pub name: String,
    pub detail: String,
}

/// The open popup: what it offers, which entry is lit, and the text it replaces.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Completion {
    pub items: Vec<Item>,
    pub selected: usize,
    pub replaces: Range<usize>,
    /// The word typed there, which must still be there when a row is taken.
    pub word: String,
}

impl Scope {
    /// Updates the scope for the code now shown, after it changed.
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

    /// Sets the open draft (`fixed`), and whether a new one may start in a shown declaration.
    pub(crate) fn draft(&mut self, fixed: Option<(usize, usize)>, may_start: bool) {
        self.draft = fixed;
        self.may_start = may_start;
    }

    pub(crate) fn program(&self) -> Option<&Arc<Program>> {
        self.program.as_ref()
    }

    /// Returns the declaration holding `offset` in a document of `length` bytes.
    fn region(&self, offset: usize, length: usize) -> Option<Range<usize>> {
        if let Some((prefix, suffix)) = self.draft {
            let end = length.checked_sub(suffix)?;
            return (prefix <= offset && offset <= end).then_some(prefix..end);
        }
        if !self.may_start {
            return None;
        }
        // Before a draft begins, only the keystroke starting it has changed the code, inside the
        // region it starts.
        let grown = length as isize - self.length as isize;
        self.regions.iter().find_map(|range| {
            let end = (range.end as isize + grown).max(range.start as isize) as usize;
            (range.start <= offset && offset <= end).then_some(range.start..end)
        })
    }

    /// Returns the type names to offer at `offset` of `text`, from `table`.
    ///
    /// The names are offered as every type field offers them, by
    /// `crate::widgets::type_input::offer`.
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

/// Returns true if typing `inserted` asks for completion.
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
        // "abc{ int x; }def": the draft is between the fixed four and three bytes.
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
