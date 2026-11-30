//! User function edits: created, deleted or corrected functions. They are
//! assertions at the function's start and are applied over every analysis
//! result, so reanalysis never undoes them.
use super::*;
use crate::knowledge::Classification;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, ops::Range};

const KIND: &str = "analysis.function";

/// What the user asserted about the function starting at an address. Fields
/// left `None` keep what analysis found.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FunctionEdit {
    /// No function starts here, whatever analysis finds. Its code stays.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub deleted: bool,
    /// Exclusive end of the function's extent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub noreturn: Option<bool>,
    /// "arm" or "thumb" on ARM raw images.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub isa: Option<String>,
}

impl Knowledge {
    /// Function edits of this program, by start address.
    pub fn function_edits(&self, program: &Program) -> Result<BTreeMap<u64, FunctionEdit>, String> {
        let mut edits = BTreeMap::new();
        for (key, assertion) in self.project.assertions() {
            if key.property != KIND
                || key.location.image != program.image
                || key.location.address_space != program.address_space
            {
                continue;
            }
            let edit: FunctionEdit = serde_json::from_str(&assertion.value)
                .map_err(|_| "Invalid project function edit")?;
            edits.insert(key.location.virtual_address, edit);
        }
        Ok(edits)
    }
    /// Starts of the functions the user created where `baseline` has none,
    /// which background analysis matches against the signature files.
    pub fn created_functions(
        &self,
        baseline: &Program,
    ) -> Result<std::collections::BTreeSet<u64>, String> {
        Ok(self
            .function_edits(baseline)?
            .into_iter()
            .filter(|(start, edit)| {
                !edit.deleted && baseline.functions.starting_at(*start).is_none()
            })
            .map(|(start, _)| start)
            .collect())
    }

    /// Sets (or with `None` removes) the edit at `start`, together with a new
    /// name and code to classify, as one undoable step.
    pub fn edit_function(
        &self,
        expected_revision: u64,
        program: &Program,
        start: u64,
        edit: Option<FunctionEdit>,
        name: Option<String>,
        code: &[Range<u64>],
    ) -> Result<Self, String> {
        if expected_revision != self.revision() {
            return Err("Project changed; reopen the form before saving".into());
        }
        if !program.regions.iter().any(|r| r.contains(start)) {
            return Err("The function start is not mapped".into());
        }
        if let Some(edit) = &edit {
            if edit.end.is_some_and(|end| end <= start) {
                return Err("A function must end after its start".into());
            }
            if edit
                .isa
                .as_deref()
                .is_some_and(|isa| !matches!(isa, "arm" | "thumb"))
            {
                return Err("Unknown instruction set".into());
            }
        }
        let label = match &edit {
            Some(edit) if edit.deleted => "Delete function",
            Some(_) if !program.functions.starting_at(start).is_some() => "Create function",
            Some(_) => "Edit function",
            None => "Restore analysed function",
        };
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
        let after = edit.map(|edit| Assertion {
            value: serde_json::to_string(&edit).expect("function edits serialize"),
            origin: Origin::User,
        });
        if before != after {
            changes.push(Change { key, before, after });
        }
        if let Some(name) = name
            && let Some(change) =
                self.annotation_change(program, program.location(start), Property::Name, name)?
        {
            changes.push(change);
        }
        self.commit_changes(expected_revision, label.into(), changes)
    }
}

/// Applies `edits` to `program.functions`: deleted functions go, edited ones
/// take the asserted fields, and created ones are added (named `sub_…`).
/// A changed extent drops blocks that no longer describe it.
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
                use kirin_domain::program::NameSource;
                // A loader label there names it, as a symbol names the
                // functions analysis finds; else a signature match
                // background analysis made there.
                let (name, name_source) = program
                    .labels
                    .get(start)
                    .map(|label| (label.clone(), NameSource::Symbol))
                    .or_else(|| {
                        // Only while its file is still matched: one the
                        // user turned off names nothing more.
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
                    kirin_domain::program::Function {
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

/// Where a created function without an asserted end stops: at the end of the
/// contiguous decoded code from its start, bounded by the next function.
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
        let mut program = kirin_domain::program::sample();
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
        // Inside the first function's code: a created function ends at its
        // contiguous code or the next function.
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
        // At a loader label, the function takes its name.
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
