//! Names of local variables.
//!
//! Each name is bound to its variable by evidence from the unannotated decompiler output. A record
//! that no longer resolves stays in the project, and Kirin never moves it to another variable by
//! spelling alone.

use super::*;
use kirin_core::decompiler::{DecompilerOutput, Variable};
use serde::{Deserialize, Serialize};

const PREFIX: &str = "annotation.local-name.";

/// Saved user name for a local variable.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalName {
    version: u32,
    engine: String,

    /// Name of the variable in the baseline (e.g. `a0`). The record key is built from it.
    pub selector: String,

    /// Name that the user gave the variable.
    pub name: String,

    /// Evidence of the variable from the baseline. The `evidence` function normalizes it.
    pub evidence: Variable,
}

/// Saved local names of a function, split by whether they resolve in a baseline.
#[derive(Default)]
pub struct ResolvedNames {
    /// Names that match exactly one variable of the baseline.
    pub names: Vec<LocalName>,

    /// Saved records that are kept in the project but need explicit reconciliation.
    pub unresolved: Vec<LocalName>,
}

// Returns `true` if `name` is a valid local identifier.
pub(super) fn identifier(name: &str) -> bool {
    crate::decompile::labels::validate_local_label(name).is_ok()
}

// Returns a copy of `variable` without the parts that change between annotated decompiles.
pub(crate) fn evidence(variable: &Variable) -> Variable {
    let mut variable = variable.clone();

    // Lines move when comments are inserted, but native uses do not.
    variable.line_numbers.clear();

    // A retype changes the reported type, not which variable it is.
    variable.ty = None;
    variable.addresses.sort_unstable();
    variable.addresses.dedup();
    variable
}

impl Knowledge {
    /// Returns the local names saved for `function`.
    ///
    /// # Errors
    ///
    /// Returns a message if a saved name cannot be parsed or is invalid.
    pub fn local_names(&self, function: &Location) -> Result<Vec<LocalName>, String> {
        self.project
            .assertions()
            .filter_map(|(key, assertion)| {
                (key.location == *function)
                    .then(|| {
                        key.property.strip_prefix(PREFIX).map(|selector| {
                            let mut record: LocalName = serde_json::from_str(&assertion.value)
                                .map_err(|_| "Invalid saved local-name annotation".to_owned())?;
                            // Normalizes stored evidence so that it compares equal to
                            // the evidence computed from fresh output.
                            record.evidence = evidence(&record.evidence);
                            if record.version != 1
                                || record.selector != selector
                                || !identifier(selector)
                                || crate::decompile::labels::validate_label(&record.name).is_err()
                            {
                                return Err("Invalid saved local-name annotation".into());
                            }
                            Ok(record)
                        })
                    })
                    .flatten()
            })
            .collect()
    }

    /// Splits the saved local names of the function into resolved and unresolved records.
    ///
    /// `baseline` must be a fresh, unannotated output, before any renames apply. A record
    /// counts as resolved if it was saved by the current engine version and matches exactly one
    /// variable.
    ///
    /// # Errors
    ///
    /// Returns a message if a saved name is invalid.
    pub fn resolve_local_names(
        &self,
        baseline: &DecompilerOutput,
    ) -> Result<ResolvedNames, String> {
        let mut result = ResolvedNames::default();

        for record in self.local_names(&baseline.function)? {
            let matches = baseline
                .variables
                .iter()
                .filter(|v| evidence(v) == record.evidence)
                .count();
            if record.engine == kirin_analysis::ENGINE && matches == 1 {
                result.names.push(record);
            } else {
                result.unresolved.push(record);
            }
        }
        Ok(result)
    }

    /// Checks that `name` can be given to `variable` without clashing with other locals.
    ///
    /// Callers run this before they commit an edit. An empty `name` means that the variable keeps
    /// its selector as its name.
    ///
    /// # Errors
    ///
    /// Returns a message in these cases:
    ///
    /// - The selector or the name is invalid.
    /// - The variable is absent from `baseline` or ambiguous in it.
    /// - The selector does not identify the variable.
    /// - Another local or argument already uses the name.
    pub fn validate_local_name(
        &self,
        baseline: &DecompilerOutput,
        variable: &Variable,
        selector: &str,
        name: &str,
    ) -> Result<(), String> {
        if !identifier(selector) {
            return Err("Invalid local selector".into());
        }
        if !name.is_empty() {
            crate::decompile::labels::validate_local_label(name)?;
        }
        let wanted = evidence(variable);
        let mut matching = baseline
            .variables
            .iter()
            .enumerate()
            .filter(|(_, variable)| evidence(variable) == wanted);
        let (index, _) = matching.next().ok_or_else(|| tr!("variable-not-found"))?;
        if matching.next().is_some() {
            return Err(tr!("variable-ambiguous"));
        }
        let fields = crate::decompile::fields::local_fields(baseline)?;
        if !fields
            .iter()
            .any(|field| field.variable == index && field.selector == selector)
        {
            return Err(tr!("variable-not-found"));
        }
        let records = self.local_names(&baseline.function)?;
        let effective_name = if name.is_empty() { selector } else { name };
        if fields.iter().any(|field| {
            if field.variable == index {
                return false;
            }
            let original = evidence(&baseline.variables[field.variable]);
            let effective = records
                .iter()
                .find(|record| {
                    record.engine == kirin_analysis::ENGINE
                        && record.evidence == original
                        && crate::decompile::labels::validate_local_label(&record.name).is_ok()
                })
                .map_or(field.selector.as_str(), |record| record.name.as_str());
            effective == effective_name
        }) {
            return Err(tr!("name-used-by-local"));
        }
        Ok(())
    }

    /// Renames `variable` to `name`, or removes its saved name if `name` is empty.
    ///
    /// `baseline` must be the unannotated output used to resolve the edited token, never a renamed
    /// output. `selector` can differ from the spelling in the variable list (e.g. `a0` instead of
    /// `param_1`).
    ///
    /// # Errors
    ///
    /// Returns the errors of [`Self::validate_local_name`]. Also returns a message in these cases:
    ///
    /// - `baseline` is stale.
    /// - A saved name needs reconciliation.
    /// - The revision is stale.
    /// - The commit fails.
    pub fn edit_local_name(
        &self,
        expected_revision: u64,
        program: &Program,
        baseline: &DecompilerOutput,
        variable: &Variable,
        selector: &str,
        name: &str,
    ) -> Result<Self, String> {
        let changes = self.local_name_change(program, baseline, variable, selector, name)?;
        self.commit_changes(expected_revision, Action::RenameLocal, changes)
    }

    /// Stages a local variable rename into `batch` (RFC 0014).
    pub fn batch_local_name(
        &self,
        batch: &mut Batch,
        program: &Program,
        baseline: &DecompilerOutput,
        variable: &Variable,
        selector: &str,
        name: &str,
    ) -> Result<(), String> {
        let mut changes = self.local_name_change(program, baseline, variable, selector, name)?;
        if changes.is_empty() {
            // Ensure clearing back to the snapshot value removes any earlier staged rename in `batch`.
            let key = AssertionKey {
                location: baseline.function.clone(),
                property: format!("{PREFIX}{selector}"),
            };
            let before = self.project.assertion(&key).cloned();
            changes.push(Change {
                key,
                before: before.clone(),
                after: before,
            });
        }
        batch.apply_changes(self, changes)
    }

    /// Returns the assertion changes for [`Self::edit_local_name`] so that callers can batch them.
    pub(super) fn local_name_change(
        &self,
        program: &Program,
        baseline: &DecompilerOutput,
        variable: &Variable,
        selector: &str,
        name: &str,
    ) -> Result<Vec<Change>, String> {
        if baseline.function.image != program.image
            || baseline.function.address_space != program.address_space
            || baseline.revision != program.revision
            || !program
                .functions
                .iter()
                .any(|f| f.start == baseline.function.virtual_address)
        {
            return Err(tr!("decompiled-function-changed"));
        }
        self.validate_local_name(baseline, variable, selector, name)?;
        let evidence = evidence(variable);
        if baseline
            .variables
            .iter()
            .filter(|v| self::evidence(v) == evidence)
            .count()
            != 1
        {
            return Err(tr!("variable-not-found"));
        }
        let records = self.local_names(&baseline.function)?;
        let existing: Vec<_> = records
            .iter()
            .filter(|record| record.evidence == evidence)
            .collect();
        if existing.len() > 1 {
            return Err(tr!("knowledge-several-saved-names"));
        }

        // Keep the existing record key when another output language spells the variable's selector
        // differently.
        let selector = existing
            .first()
            .map_or(selector, |record| record.selector.as_str());
        let key = AssertionKey {
            location: baseline.function.clone(),
            property: format!("{PREFIX}{selector}"),
        };
        let before = self.project.assertion(&key).cloned();
        if let Some(before) = &before {
            let previous: LocalName = serde_json::from_str(&before.value)
                .map_err(|_| "Invalid saved local-name annotation")?;
            if previous.engine != kirin_analysis::ENGINE
                || self::evidence(&previous.evidence) != evidence
            {
                return Err(tr!("knowledge-saved-name-stale"));
            }
        }
        let after = if name.is_empty() {
            None
        } else {
            let record = LocalName {
                version: 1,
                engine: kirin_analysis::ENGINE.into(),
                selector: selector.into(),
                name: name.into(),
                evidence,
            };
            let value = serde_json::to_string(&record).map_err(|e| e.to_string())?;
            if value.len() > 65536 {
                return Err(tr!("knowledge-evidence-too-large"));
            }
            Some(Assertion {
                value,
                origin: Origin::User,
            })
        };
        Ok(if before == after {
            vec![]
        } else {
            vec![Change { key, before, after }]
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn conflicting_argument_and_local_names_never_commit() {
        let program = kirin_core::program::sample();
        let path = std::env::temp_dir().join(format!(
            "kirin-local-collisions-{}.kirin",
            crate::scratch::unique()
        ));
        let empty = Knowledge::load_at(&program, None, path.clone()).unwrap();
        let argument = |index| Variable {
            ty: None,
            name: format!("param_{}", index + 1),
            kind: "arg".into(),
            arg_index: Some(index),
            stack_offset: None,
            size: 8,
            line_numbers: vec![3],
            addresses: vec![0x1000 + index],
        };
        let baseline = crate::decompile::fixtures::c_tokens(DecompilerOutput {
            tokens: Vec::new(),
            rejected: Vec::new(),
            types: Vec::new(),
            body: Vec::new(),
            identifiers: Default::default(),
            function: program.location(0x1000),
            revision: program.revision,
            name: "main".into(),
            language: "c".into(),
            code: "long main(long a0, long a1) { long v1 = a0; return v1 + a1; }".into(),
            mappings: vec![],
            warnings: vec![],
            comments: vec![],
            variables: vec![
                argument(0),
                argument(1),
                Variable {
                    ty: None,
                    name: "v1".into(),
                    kind: "register".into(),
                    arg_index: None,
                    stack_offset: None,
                    size: 8,
                    line_numbers: vec![3],
                    addresses: vec![0x1002],
                },
            ],
        });

        for invalid in ["a1", "v1", "bad\nname", "not a name"] {
            assert!(
                empty
                    .edit_local_name(
                        0,
                        &program,
                        &baseline,
                        &baseline.variables[0],
                        "a0",
                        invalid
                    )
                    .is_err()
            );
        }

        assert!(
            empty
                .edit_local_name(
                    0,
                    &program,
                    &baseline,
                    &baseline.variables[0],
                    "a1",
                    "wrong_target"
                )
                .is_err()
        );
        assert_eq!(
            Knowledge::load_at(&program, None, path.clone())
                .unwrap()
                .revision(),
            0
        );

        let saved = empty
            .edit_local_name(
                0,
                &program,
                &baseline,
                &baseline.variables[1],
                "a1",
                "right",
            )
            .unwrap();

        assert!(
            saved
                .edit_local_name(
                    1,
                    &program,
                    &baseline,
                    &baseline.variables[0],
                    "a0",
                    "right"
                )
                .is_err()
        );
        assert_eq!(
            Knowledge::load_at(&program, None, path.clone())
                .unwrap()
                .revision(),
            1
        );
        assert!(
            saved
                .validate_local_name(&baseline, &baseline.variables[1], "a1", "right")
                .is_ok()
        );
        assert!(
            saved
                .validate_local_name(&baseline, &baseline.variables[0], "a0", "left")
                .is_ok()
        );
        assert!(
            saved
                .validate_local_name(&baseline, &baseline.variables[0], "a0", "a1")
                .is_ok(),
            "a renamed-away name can be reused after ordering its original selector first"
        );

        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn names_reopen_undo_and_resolve_only_the_original_variable() {
        let program = kirin_core::program::sample();
        let path = std::env::temp_dir().join(format!(
            "kirin-local-name-{}.kirin",
            crate::scratch::unique()
        ));
        let empty = Knowledge::load_at(&program, None, path.clone()).unwrap();
        let variable = Variable {
            ty: None,
            name: "param_1".into(),
            kind: "arg".into(),
            arg_index: Some(0),
            stack_offset: None,
            size: 8,
            line_numbers: vec![3],
            addresses: vec![0x1001],
        };
        let baseline = crate::decompile::fixtures::c_tokens(DecompilerOutput {
            tokens: Vec::new(),
            rejected: Vec::new(),
            types: Vec::new(),
            body: Vec::new(),
            identifiers: Default::default(),
            function: program.location(0x1000),
            revision: program.revision,
            name: "main".into(),
            language: "c".into(),
            code: "void main(long a0) {}".into(),
            mappings: vec![],
            warnings: vec![],
            comments: vec![],
            variables: vec![variable.clone()],
        });
        let saved = empty
            .edit_local_name(0, &program, &baseline, &variable, "a0", "count")
            .unwrap();
        let loaded = Knowledge::load_at(&program, None, path.clone()).unwrap();

        assert_eq!(
            loaded
                .edit_local_name(1, &program, &baseline, &variable, "a0", "count")
                .unwrap()
                .revision(),
            1,
            "no-op edits must not add undo entries"
        );
        assert!(
            loaded
                .edit_local_name(1, &program, &baseline, &variable, "param_1", "duplicate")
                .is_err()
        );
        assert_eq!(
            loaded.local_names(&baseline.function).unwrap()[0].name,
            "count"
        );
        assert_eq!(
            loaded
                .resolve_local_names(&baseline)
                .unwrap()
                .names
                .iter()
                .map(|record| (record.selector.as_str(), record.name.as_str()))
                .collect::<Vec<_>>(),
            vec![("a0", "count")]
        );
        assert!(
            empty
                .edit_local_name(0, &program, &baseline, &variable, "a0", "stale")
                .is_err()
        );

        let mut changed = baseline.clone();
        changed.variables[0].line_numbers = vec![20];
        assert_eq!(loaded.resolve_local_names(&changed).unwrap().names.len(), 1);
        changed.variables[0].addresses = vec![0x1008];
        let resolved = loaded.resolve_local_names(&changed).unwrap();
        assert!(resolved.names.is_empty());
        assert_eq!(resolved.unresolved.len(), 1);
        assert!(
            loaded
                .edit_local_name(1, &program, &changed, &changed.variables[0], "a0", "other")
                .is_err()
        );

        changed = baseline.clone();
        changed.variables.push(variable.clone());
        assert_eq!(
            loaded
                .resolve_local_names(&changed)
                .unwrap()
                .unresolved
                .len(),
            1
        );
        assert!(
            loaded
                .edit_local_name(1, &program, &changed, &variable, "a0", "other")
                .is_err()
        );

        changed = baseline.clone();
        changed.function = program.location(0x1040);
        assert!(
            loaded
                .resolve_local_names(&changed)
                .unwrap()
                .names
                .is_empty()
        );

        changed = baseline.clone();
        changed.revision += 1;
        assert!(
            loaded
                .edit_local_name(1, &program, &changed, &variable, "a0", "other")
                .is_err()
        );

        let undone = saved.undo(1).unwrap();
        assert!(undone.local_names(&baseline.function).unwrap().is_empty());
        let redone = undone.redo(2).unwrap();
        assert_eq!(
            redone.local_names(&baseline.function).unwrap()[0].name,
            "count"
        );

        let removed = redone
            .edit_local_name(3, &program, &baseline, &variable, "a0", "")
            .unwrap();
        assert!(removed.local_names(&baseline.function).unwrap().is_empty());
        let _ = std::fs::remove_file(path);
    }
}
