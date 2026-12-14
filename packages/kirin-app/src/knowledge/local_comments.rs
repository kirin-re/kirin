//! Comments on local variables.
//!
//! As with local names in [`super::locals`], a comment is bound to its variable by evidence from
//! the unannotated baseline.

use super::*;
use kirin_core::decompiler::{DecompilerOutput, Variable};
use serde::{Deserialize, Serialize};

const PREFIX: &str = "annotation.local-comment.";

/// Saved comment on a local variable.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalComment {
    version: u32,
    engine: String,

    /// Name of the variable in the baseline output when the comment was saved.
    pub selector: String,
    /// Text of the comment. It can have several lines.
    pub text: String,

    /// Evidence of the variable from the baseline. `locals::evidence` normalizes it.
    pub evidence: Variable,
}

impl LocalComment {
    /// Returns the index of the single variable in `baseline` that the comment belongs to.
    ///
    /// `baseline` must be the unannotated output, because printed names and lines can
    /// change once the other user annotations apply.
    ///
    /// # Returns
    ///
    /// Returns `None` in these cases:
    ///
    /// - The comment was saved by another engine version.
    /// - No variable in `baseline` matches the evidence of the comment.
    /// - Several variables in `baseline` match the evidence of the comment.
    pub fn resolve(&self, baseline: &DecompilerOutput) -> Option<usize> {
        if self.engine != kirin_analysis::ENGINE {
            return None;
        }
        let mut matches = baseline
            .variables
            .iter()
            .enumerate()
            .filter(|(_, variable)| locals::evidence(variable) == self.evidence);
        let (index, _) = matches.next()?;
        matches.next().is_none().then_some(index)
    }
}

impl Knowledge {
    /// Returns the local variable comments saved for `function`.
    ///
    /// # Errors
    ///
    /// Returns a message if a saved comment cannot be parsed or is invalid.
    pub fn local_comments(&self, function: &Location) -> Result<Vec<LocalComment>, String> {
        self.project
            .assertions()
            .filter_map(|(key, assertion)| {
                if key.location != *function {
                    return None;
                }
                let selector = key.property.strip_prefix(PREFIX)?;
                Some((|| {
                    let mut record: LocalComment = serde_json::from_str(&assertion.value)
                        .map_err(|_| "Invalid saved local comment")?;
                    // Normalizes the stored evidence so that it compares equal to
                    // evidence computed from fresh output.
                    record.evidence = locals::evidence(&record.evidence);
                    if record.version != 1
                        || record.selector != selector
                        || !locals::identifier(selector)
                        || record.text.len() > 65536
                        || record.text.contains('\0')
                    {
                        return Err("Invalid saved local comment".into());
                    }
                    Ok(record)
                })())
            })
            .collect()
    }

    /// Sets the comment on `variable` in `baseline`'s function, or clears it if blank.
    ///
    /// `baseline` must be the unannotated output where `variable` is printed as `selector`.
    ///
    /// # Errors
    ///
    /// Returns a message for the user in these cases:
    ///
    /// - `baseline` belongs to a stale or different function.
    /// - The selector or text is invalid, or the record exceeds 64 KiB.
    /// - The variable is absent or ambiguous in `baseline`.
    /// - A saved comment for the variable needs reconciliation or uses another selector.
    /// - The revision is stale or the commit fails.
    pub fn edit_local_comment(
        &self,
        expected_revision: u64,
        program: &Program,
        baseline: &DecompilerOutput,
        variable: &Variable,
        selector: &str,
        text: &str,
    ) -> Result<Self, String> {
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
        if !locals::identifier(selector) || text.len() > 65536 || text.contains('\0') {
            return Err(tr!("comment-invalid"));
        }
        let record = LocalComment {
            version: 1,
            engine: kirin_analysis::ENGINE.into(),
            selector: selector.into(),
            text: text.into(),
            evidence: locals::evidence(variable),
        };
        let index = record
            .resolve(baseline)
            .ok_or_else(|| tr!("variable-not-found"))?;
        let fields = crate::decompile::fields::local_fields(baseline)?;
        if !fields
            .iter()
            .any(|field| field.variable == index && field.selector == selector)
        {
            return Err(tr!("knowledge-comment-other-variable"));
        }
        for previous in self.local_comments(&baseline.function)? {
            if previous.selector == selector {
                if previous.engine != record.engine || previous.evidence != record.evidence {
                    return Err(tr!("knowledge-saved-comment-stale"));
                }
            } else if previous.evidence == record.evidence {
                return Err(tr!("knowledge-comment-exists"));
            }
        }
        let key = AssertionKey {
            location: baseline.function.clone(),
            property: format!("{PREFIX}{selector}"),
        };
        let before = self.project.assertion(&key).cloned();
        let after = if text.trim().is_empty() {
            None
        } else {
            let value = serde_json::to_string(&record).map_err(|error| error.to_string())?;
            if value.len() > 65536 {
                return Err(tr!("knowledge-evidence-too-large"));
            }
            Some(Assertion {
                value,
                origin: Origin::User,
            })
        };
        let changes = if before == after {
            vec![]
        } else {
            vec![Change { key, before, after }]
        };
        self.commit_changes(expected_revision, Action::EditLocalComment, changes)
    }

    /// Stages a local variable comment edit into `batch` (RFC 0014).
    pub fn batch_local_comment(
        &self,
        batch: &mut Batch,
        program: &Program,
        baseline: &DecompilerOutput,
        variable: &Variable,
        selector: &str,
        text: &str,
    ) -> Result<(), String> {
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
        if !locals::identifier(selector) || text.len() > 65536 || text.contains('\0') {
            return Err(tr!("comment-invalid"));
        }
        let record = LocalComment {
            version: 1,
            engine: kirin_analysis::ENGINE.into(),
            selector: selector.into(),
            text: text.into(),
            evidence: locals::evidence(variable),
        };
        let index = record
            .resolve(baseline)
            .ok_or_else(|| tr!("variable-not-found"))?;
        let fields = crate::decompile::fields::local_fields(baseline)?;
        if !fields
            .iter()
            .any(|field| field.variable == index && field.selector == selector)
        {
            return Err(tr!("knowledge-comment-other-variable"));
        }
        for previous in self.local_comments(&baseline.function)? {
            if previous.selector == selector {
                if previous.engine != record.engine || previous.evidence != record.evidence {
                    return Err(tr!("knowledge-saved-comment-stale"));
                }
            } else if previous.evidence == record.evidence {
                return Err(tr!("knowledge-comment-exists"));
            }
        }
        let key = AssertionKey {
            location: baseline.function.clone(),
            property: format!("{PREFIX}{selector}"),
        };
        let before = self.project.assertion(&key).cloned();
        let after = if text.trim().is_empty() {
            None
        } else {
            let value = serde_json::to_string(&record).map_err(|error| error.to_string())?;
            if value.len() > 65536 {
                return Err(tr!("knowledge-evidence-too-large"));
            }
            Some(Assertion {
                value,
                origin: Origin::User,
            })
        };
        batch.apply_changes(self, vec![Change { key, before, after }])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comments_reopen_and_undo_without_rebinding_to_changed_variables() {
        let program = kirin_core::program::sample();
        let path = std::env::temp_dir().join(format!(
            "kirin-local-comment-{}.kirin",
            crate::scratch::unique()
        ));
        let empty = Knowledge::load_at(&program, None, path.clone()).unwrap();
        let variable = Variable {
            ty: None,
            name: "v1".into(),
            kind: "register".into(),
            arg_index: None,
            stack_offset: None,
            size: 8,
            line_numbers: vec![2],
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
            code: "long main() {\nlong v1; /* rax */\nreturn v1;\n}".into(),
            mappings: vec![],
            warnings: vec![],
            comments: vec![],
            variables: vec![variable.clone()],
        });
        let saved = empty
            .edit_local_comment(0, &program, &baseline, &variable, "v1", "Total\nλ")
            .unwrap();
        let loaded = Knowledge::load_at(&program, None, path.clone()).unwrap();
        let records = loaded.local_comments(&baseline.function).unwrap();
        assert_eq!(records[0].text, "Total\nλ");
        assert_eq!(records[0].resolve(&baseline), Some(0));
        let mut moved = baseline.clone();
        moved.variables[0].line_numbers = vec![30];
        assert_eq!(records[0].resolve(&moved), Some(0));
        moved.variables[0].addresses = vec![0x1010];
        assert_eq!(records[0].resolve(&moved), None);
        assert!(
            loaded
                .edit_local_comment(1, &program, &moved, &moved.variables[0], "v1", "other")
                .is_err()
        );

        moved = baseline.clone();
        moved.variables.push(variable.clone());
        assert_eq!(records[0].resolve(&moved), None);
        assert!(
            loaded
                .edit_local_comment(1, &program, &moved, &variable, "v1", "other")
                .is_err()
        );
        assert!(
            loaded
                .edit_local_comment(1, &program, &baseline, &variable, "other", "wrong target")
                .is_err()
        );
        assert!(
            empty
                .edit_local_comment(0, &program, &baseline, &variable, "v1", "stale")
                .is_err()
        );
        assert_eq!(
            loaded
                .edit_local_comment(1, &program, &baseline, &variable, "v1", "Total\nλ")
                .unwrap()
                .revision(),
            1
        );

        let renamed = saved
            .edit_local_name(1, &program, &baseline, &variable, "v1", "total")
            .unwrap();
        assert_eq!(renamed.local_comments(&baseline.function).unwrap(), records);
        let removed = renamed
            .edit_local_comment(2, &program, &baseline, &variable, "v1", "")
            .unwrap();

        assert!(
            removed
                .local_comments(&baseline.function)
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            removed.local_names(&baseline.function).unwrap()[0].name,
            "total"
        );

        let undone = removed.undo(3).unwrap();
        assert_eq!(undone.local_comments(&baseline.function).unwrap(), records);
        let redone = undone.redo(4).unwrap();
        assert!(
            redone
                .local_comments(&baseline.function)
                .unwrap()
                .is_empty()
        );

        std::fs::remove_file(path).unwrap();
    }
}
