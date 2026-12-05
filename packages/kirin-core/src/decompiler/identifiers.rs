//! Identifier resolution anchored to a single decompiler output.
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
    /// Index into the decompiler output's variable list.
    pub variable: usize,
    /// Underlying engine variable selector, independent of user renames.
    pub selector: String,
}

/// Byte spans of resolved identifiers in a decompiler document (`None` if unresolved).
#[derive(Clone, Debug, Default)]
pub struct Identifiers {
    pub declaration: Option<Range<usize>>,
    pub locals: Option<Vec<LocalField>>,
    pub references: Option<Vec<Reference>>,
    pub bindings: Option<std::collections::BTreeSet<String>>,
}

impl Identifiers {
    /// Shifts resolved spans after replacing `range` with `replacement_len` bytes.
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
