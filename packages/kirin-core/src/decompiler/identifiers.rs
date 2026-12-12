//! Resolves the identifiers in a single decompiler output to their targets.

use std::ops::Range;

/// Target of a resolved identifier reference in decompiler output.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    /// Function or global at this address.
    Address(u64),

    /// Declaration at this byte span of the same output.
    Declaration(Range<usize>),
}

/// Identifier in decompiler output that refers to a function, global, or declaration.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reference {
    /// Byte span of the identifier text in the output.
    pub range: Range<usize>,
    /// What the identifier refers to.
    pub target: Target,
}

/// Occurrence of a local variable or parameter in decompiler output.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalField {
    /// Byte span of the declaration that introduces the variable, if the output has one.
    pub declaration: Option<Range<usize>>,
    /// Byte span of this occurrence in the output.
    pub range: Range<usize>,

    /// Index into the decompiler output's variable list.
    pub variable: usize,

    /// Underlying engine variable selector, independent of user renames.
    pub selector: String,
}

/// Identifiers that Kirin resolves in a decompiler output, located by byte span.
///
/// Each field is `None` until it has been resolved.
#[derive(Clone, Debug, Default)]
pub struct Identifiers {
    /// Byte span of the function name in its own definition.
    pub declaration: Option<Range<usize>>,
    /// Occurrences of the locals and parameters.
    pub locals: Option<Vec<LocalField>>,
    /// Identifiers that refer to a function, a global, or a declaration.
    pub references: Option<Vec<Reference>>,
}

impl Identifiers {
    /// Shifts resolved spans after replacing `replaced` with `length` bytes.
    ///
    /// Spans that overlap the replaced range without covering it are dropped, and a
    /// declaration that overlaps the replaced range becomes `None`.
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
