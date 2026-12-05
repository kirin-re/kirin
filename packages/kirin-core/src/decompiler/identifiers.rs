//! Identifier resolution anchored to a single decompiler output.

use std::ops::Range;

/// Target of a resolved identifier reference in decompiler output.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    /// Function or global at this address.
    Address(u64),

    /// Declaration at this byte span of the same output.
    Declaration(Range<usize>),
}

/// Byte span of a reference in decompiler output and its resolved target.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reference {
    pub range: Range<usize>,
    pub target: Target,
}

/// Occurrence of a local variable or parameter in decompiler output.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalField {
    /// Byte span of the declaration that introduces the variable, if the output has one.
    pub declaration: Option<Range<usize>>,
    pub range: Range<usize>,

    /// Index into the decompiler output's variable list.
    pub variable: usize,

    /// Underlying engine variable selector, independent of user renames.
    pub selector: String,
}

/// Byte spans of resolved identifiers in a decompiler document.
///
/// Each field is `None` until it has been resolved.
#[derive(Clone, Debug, Default)]
pub struct Identifiers {
    /// Byte span of the function name in its own definition.
    pub declaration: Option<Range<usize>>,
    pub locals: Option<Vec<LocalField>>,
    pub references: Option<Vec<Reference>>,

    /// Names bound by declarations inside the output, such as parameters and locals.
    pub bindings: Option<std::collections::BTreeSet<String>>,
}

impl Identifiers {
    /// Shifts resolved spans after replacing `replaced` with `length` bytes.
    ///
    /// Spans that partly overlap the replaced range are dropped, and a declaration that
    /// overlaps it becomes `None`.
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
