//! Functions that the user creates, deletes, or corrects.
//!
//! Each edit is an assertion keyed by the function start. Kirin applies the edits over every
//! analysis result, so a new analysis does not undo them.

use super::*;
use crate::knowledge::Classification;
use kirin_core::types::Signature;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, ops::Range};

const KIND: &str = "analysis.function";

/// User edits to the function that starts at an address.
///
/// Fields that are `None` use the value that analysis found.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FunctionEdit {
    /// If true, no function starts here, whatever analysis finds. The code itself is kept.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub deleted: bool,

    /// Exclusive end address of the function.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<u64>,
    /// Controls whether the function never returns to its caller.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub noreturn: Option<bool>,

    /// Instruction set (`arm` or `thumb`) of a function in an ARM raw image.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub isa: Option<String>,
}

/// Changes to the name and signature of a function.
///
/// [`Knowledge::edit_function`] saves them in the same undo step as the edit.
#[derive(Clone, Debug, Default)]
pub struct Prototype {
    /// New name of the function, or `None` to keep the current name.
    pub name: Option<String>,

    /// Change to the saved signature, or `None` to keep it.
    ///
    /// `Some(None)` clears the saved signature, so the decompiler infers one again.
    pub signature: Option<Option<Signature>>,
}

impl Knowledge {
    /// Returns the function edits of `program` keyed by start address.
    ///
    /// # Errors
    ///
    /// Returns a message if a saved edit cannot be parsed.
    pub fn function_edits(
        &self,
        program: &Program,
    ) -> Result<&BTreeMap<u64, FunctionEdit>, String> {
        static NONE: BTreeMap<u64, FunctionEdit> = BTreeMap::new();
        let edits = self.index.functions.get_or_init(|| {
            self.grouped(|property| property == KIND)
                .into_iter()
                .map(|(scope, entries)| {
                    let edits = entries
                        .into_iter()
                        .map(|(key, assertion)| {
                            let edit: FunctionEdit = serde_json::from_str(&assertion.value)
                                .map_err(|_| "Invalid project function edit")?;
                            Ok((key.location.virtual_address, edit))
                        })
                        .collect();
                    (scope, edits)
                })
                .collect()
        });
        Ok(scoped(edits, program)?.unwrap_or(&NONE))
    }

    /// Returns the start addresses of user-created functions that `baseline` lacks.
    ///
    /// Background analysis matches these functions against the signature files.
    ///
    /// # Errors
    ///
    /// Returns a message if a saved edit cannot be parsed.
    pub fn created_functions(
        &self,
        baseline: &Program,
    ) -> Result<std::collections::BTreeSet<u64>, String> {
        Ok(self
            .function_edits(baseline)?
            .iter()
            .filter(|(start, edit)| {
                !edit.deleted && baseline.functions.starting_at(**start).is_none()
            })
            .map(|(start, _)| *start)
            .collect())
    }

    /// Sets the function edit at `start`, or removes it with `None`. The edit is one undo step.
    ///
    /// The same step can also change the name and signature in `prototype`, and classify the ranges
    /// in `code` as code.
    ///
    /// # Errors
    ///
    /// Returns a message in these cases:
    ///
    /// - The revision is stale or the commit fails.
    /// - `start` is not mapped.
    /// - The end is not after the start, or the instruction set is unknown.
    /// - The name is invalid.
    /// - The signature is set where no function starts, refers to a missing type, or has a
    ///   parameter name that is not a C identifier.
    pub fn edit_function(
        &self,
        expected_revision: u64,
        program: &Program,
        start: u64,
        edit: Option<FunctionEdit>,
        prototype: Prototype,
        code: &[Range<u64>],
    ) -> Result<Self, String> {
        if expected_revision != self.revision() {
            return Err(tr!("project-changed-reopen-form"));
        }
        if !program.regions.iter().any(|r| r.contains(start)) {
            return Err(tr!("knowledge-function-start-unmapped"));
        }
        if let Some(edit) = &edit {
            if edit.end.is_some_and(|end| end <= start) {
                return Err(tr!("knowledge-function-end-before-start"));
            }
            if edit
                .isa
                .as_deref()
                .is_some_and(|isa| !matches!(isa, "arm" | "thumb"))
            {
                return Err(tr!("unknown-instruction-set"));
            }
        }
        let mut changes = if code.is_empty() {
            vec![]
        } else {
            self.classification_changes(program, code, Some(Classification::Code))?
        };
        let key = AssertionKey {
            location: program.location(start),
            property: KIND.into(),
        };
        let before = self.project.assertion(&key).cloned();
        let action = match &edit {
            Some(edit) if edit.deleted => Action::DeleteFunction,
            Some(_) if !program.functions.starting_at(start).is_some() => Action::CreateFunction,
            None if before.is_some() => Action::RestoreFunction,
            _ => Action::EditFunction,
        };
        let after = edit.map(|edit| Assertion {
            value: serde_json::to_string(&edit).expect("function edits serialize"),
            origin: Origin::User,
        });
        if before != after {
            changes.push(Change { key, before, after });
        }
        if let Some(name) = prototype.name
            && let Some(change) = self.annotation_change(
                program,
                program.location(start),
                Property::Name,
                name,
                Origin::User,
            )?
        {
            changes.push(change);
        }
        if let Some(signature) = &prototype.signature {
            changes.extend(self.signature_change(program, start, signature.as_ref())?);
        }
        self.commit_changes(expected_revision, action, changes)
    }

    /// Returns the function edits of `program` with `batch`'s staged changes overlaid.
    pub fn function_edits_with_batch(
        &self,
        program: &Program,
        batch: &Batch,
    ) -> Result<BTreeMap<u64, FunctionEdit>, String> {
        let mut edits = self.function_edits(program)?.clone();
        for (key, change) in &batch.changes {
            if key.property != KIND
                || key.location.image != program.image
                || key.location.address_space != program.address_space
            {
                continue;
            }
            match &change.after {
                Some(a) => {
                    let edit: FunctionEdit = serde_json::from_str(&a.value)
                        .map_err(|_| "Invalid project function edit")?;
                    edits.insert(key.location.virtual_address, edit);
                }
                None => {
                    edits.remove(&key.location.virtual_address);
                }
            }
        }
        Ok(edits)
    }

    /// Stages a function edit (and optional name/signature) into `batch` (RFC 0007, 0013).
    pub fn batch_function(
        &self,
        batch: &mut Batch,
        program: &Program,
        start: u64,
        edit: Option<FunctionEdit>,
        prototype: Prototype,
    ) -> Result<(), String> {
        if !program.regions.iter().any(|r| r.contains(start)) {
            return Err(tr!("knowledge-function-start-unmapped"));
        }
        if let Some(edit) = &edit {
            if edit.end.is_some_and(|end| end <= start) {
                return Err(tr!("knowledge-function-end-before-start"));
            }
            if edit
                .isa
                .as_deref()
                .is_some_and(|isa| !matches!(isa, "arm" | "thumb"))
            {
                return Err(tr!("unknown-instruction-set"));
            }
        }
        let key = AssertionKey {
            location: program.location(start),
            property: KIND.into(),
        };
        let before = self.project.assertion(&key).cloned();
        let end = edit.as_ref().and_then(|e| e.end);
        let after = edit.map(|edit| Assertion {
            value: serde_json::to_string(&edit).expect("function edits serialize"),
            origin: batch.origin.clone(),
        });
        batch.apply_changes(self, vec![Change { key, before, after }])?;
        batch.record_function_range(program, start, end);

        if let Some(name) = prototype.name {
            self.batch_annotation(
                batch,
                program,
                program.location(start),
                Property::Name,
                name,
            )?;
        }
        if let Some(signature) = prototype.signature {
            self.batch_declaration(batch, program, start, signature)?;
        }
        Ok(())
    }
}

/// Applies `edits` to `program.functions`.
///
/// - Deleted functions are removed.
/// - The fields that an edit sets replace the analysed values of its function.
/// - Created functions are added. Each is named from a loader label or a signature match, or
///   defaults to `sub_…`.
///
/// A changed end or instruction set clears the blocks of the function, because the blocks were
/// decoded for the old extent or instruction set.
pub fn apply(program: &mut Program, edits: &BTreeMap<u64, FunctionEdit>) {
    if edits.is_empty() {
        return;
    }

    program
        .functions
        .retain(|f| !edits.get(&f.start).is_some_and(|e| e.deleted));

    for (start, edit) in edits.iter().filter(|(_, e)| !e.deleted) {
        let index = match program.functions.binary_search_by_key(start, |f| f.start) {
            Ok(index) => index,
            Err(index) => {
                let end = edit.end.unwrap_or_else(|| default_end(program, *start));
                use kirin_core::program::NameSource;

                // A loader label is a program symbol, so the function is named from the label
                // with `NameSource::Symbol`. Otherwise the name comes from a signature match in
                // background analysis.
                let (name, name_source) = program
                    .labels
                    .get(start)
                    .map(|label| (label.clone(), NameSource::Symbol))
                    .or_else(|| {
                        // The library match is used for the name only while its
                        // signature file is still enabled.
                        let matched = program.library_functions.get(start)?;
                        let file = matched.file.as_ref()?;
                        program
                            .analysis
                            .as_ref()?
                            .signatures
                            .contains(file)
                            .then(|| (matched.name.clone(), NameSource::Library))
                    })
                    .unwrap_or_else(|| (format!("sub_{start:x}"), NameSource::Generated));
                program.functions.insert(
                    index,
                    kirin_core::program::Function {
                        name,
                        start: *start,
                        end,
                        blocks: vec![],
                        isa: None,
                        noreturn: false,
                        name_source,
                    },
                );
                index
            }
        };
        let function = &mut program.functions[index];
        if let Some(end) = edit.end
            && end != function.end
        {
            function.end = end;
            function.blocks.clear();
        }
        if let Some(noreturn) = edit.noreturn {
            function.noreturn = noreturn;
        }
        if edit.isa.is_some() && edit.isa != function.isa {
            function.isa = edit.isa.clone();
            function.blocks.clear();
        }
    }
}

// Returns the end of a created function without an asserted end.
//
// The function ends where the contiguous decoded code from its start ends, but no later
// than the next function start.
fn default_end(program: &Program, start: u64) -> u64 {
    let next = program
        .functions
        .iter()
        .map(|f| f.start)
        .filter(|s| *s > start)
        .min()
        .unwrap_or(u64::MAX);
    let first = program.instructions.partition_point(|i| i.address < start);
    let mut end = start;

    for instruction in &program.instructions[first..] {
        if instruction.address != end || instruction.address >= next {
            break;
        }
        end = instruction.address + instruction.bytes.len() as u64;
    }
    end.max(start + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn function_edits_create_delete_and_correct_functions() {
        let mut program = kirin_core::program::sample();
        let first = program.functions[0].clone();
        let mut edits = BTreeMap::new();
        edits.insert(
            first.start,
            FunctionEdit {
                noreturn: Some(true),
                end: Some(first.end - 1),
                ..Default::default()
            },
        );

        // A function created inside the first function's code ends at its contiguous
        // code or at the next function.
        let inner = program
            .instructions
            .iter()
            .find(|i| i.address > first.start && i.address < first.end)
            .unwrap()
            .address;
        edits.insert(inner, FunctionEdit::default());
        apply(&mut program, &edits);
        let edited = &program.functions[0];
        assert!(edited.noreturn);
        assert_eq!(edited.end, first.end - 1);
        assert!(edited.blocks.is_empty());
        let created = program.functions.iter().find(|f| f.start == inner).unwrap();
        assert_eq!(created.name, format!("sub_{inner:x}"));

        // A function created at a loader label is named after the label.
        let mut labelled = program.clone();
        labelled.functions.retain(|f| f.start != inner);
        labelled.labels.insert(inner, "code".into());
        apply(&mut labelled, &edits);
        let created = labelled
            .functions
            .iter()
            .find(|f| f.start == inner)
            .unwrap();
        assert_eq!(created.name, "code");
        assert!(created.end > inner);
        assert!(program.functions.is_sorted_by_key(|f| f.start));
        let mut deleted = BTreeMap::new();
        deleted.insert(
            inner,
            FunctionEdit {
                deleted: true,
                ..Default::default()
            },
        );

        let count = program.functions.len();
        let instructions = program.instructions.len();

        apply(&mut program, &deleted);
        assert_eq!(program.functions.len(), count - 1);
        assert_eq!(program.instructions.len(), instructions);
    }
}
