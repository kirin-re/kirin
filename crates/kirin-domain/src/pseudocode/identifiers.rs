//! Resolved identifiers belong to one pseudocode snapshot, not to source spelling.
use std::ops::Range;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    Address(u64),
    Declaration(Range<usize>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reference {
    pub range: Range<usize>,
    pub target: Target,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalField {
    pub declaration: Option<Range<usize>>,
    pub range: Range<usize>,
    /// Index into the owning snapshot's engine variable inventory.
    pub variable: usize,
    /// Engine selector, independent of any subsequent presentation label.
    pub selector: String,
}

/// None means that a resolver has not established that part of the document.
/// These derived ranges are deliberately not persisted in an analysis cache.
#[derive(Clone, Debug, Default)]
pub struct Identifiers {
    pub declaration: Option<Range<usize>>,
    pub locals: Option<Vec<LocalField>>,
    pub references: Option<Vec<Reference>>,
    pub bindings: Option<std::collections::BTreeSet<String>>,
}

impl Identifiers {
    /// Translate known semantic ranges through a presentation-only replacement.
    /// Overlapping occurrences other than the exact replaced token are discarded.
    pub fn replace(&mut self, replaced: Range<usize>, length: usize) {
        fn translate(range: &mut Range<usize>, edit: &Range<usize>, length: usize) -> bool {
            if range.start >= edit.end {
                *range = range.start - edit.len() + length..range.end - edit.len() + length;
            } else if range.end <= edit.start {
            } else if range == edit {
                range.end = range.start + length;
            } else if range.start <= edit.start && range.end >= edit.end {
                range.end = range.end - edit.len() + length;
            } else {
                return false;
            }
            true
        }
        if self
            .declaration
            .as_mut()
            .is_some_and(|range| !translate(range, &replaced, length))
        {
            self.declaration = None;
        }
        if let Some(locals) = &mut self.locals {
            locals.retain_mut(|field| {
                translate(&mut field.range, &replaced, length)
                    && field
                        .declaration
                        .as_mut()
                        .is_none_or(|range| translate(range, &replaced, length))
            });
        }
        if let Some(references) = &mut self.references {
            references.retain_mut(|reference| {
                translate(&mut reference.range, &replaced, length)
                    && match &mut reference.target {
                        Target::Address(_) => true,
                        Target::Declaration(range) => translate(range, &replaced, length),
                    }
            });
        }
    }
}
