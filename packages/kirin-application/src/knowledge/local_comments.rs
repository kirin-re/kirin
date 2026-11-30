//! User comments on locals, independent of generated register/storage metadata.
use super::*;
use kirin_domain::decompiler::{DecompilerOutput, Variable};
use serde::{Deserialize, Serialize};

const PREFIX: &str = "annotation.local-comment.";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalComment {
    version: u32,
    engine: String,
    pub selector: String,
    pub text: String,
    pub evidence: Variable,
}

impl LocalComment {
    /// Resolve only against the unannotated inventory. Printed names and lines
    /// can change after applying the user's other annotations.
    pub fn resolve(&self, baseline: &DecompilerOutput) -> Option<usize> {
        if self.engine != kirin_kuna::TESTED_VERSION {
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
                    // Records saved before evidence ignored the type.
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
            return Err("Local comment belongs to a stale or different function".into());
        }
        if !locals::identifier(selector) || text.len() > 65536 || text.contains('\0') {
            return Err("Invalid local comment".into());
        }
        let record = LocalComment {
            version: 1,
            engine: kirin_kuna::TESTED_VERSION.into(),
            selector: selector.into(),
            text: text.into(),
            evidence: locals::evidence(variable),
        };
        let index = record
            .resolve(baseline)
            .ok_or("Local variable is absent or ambiguous in this result")?;
        let fields = crate::decompile::fields::local_fields(baseline)?;
        if !fields
            .iter()
            .any(|field| field.variable == index && field.selector == selector)
        {
            return Err("Local comment selector does not identify this variable".into());
        }
        for previous in self.local_comments(&baseline.function)? {
            if previous.selector == selector {
                if previous.engine != record.engine || previous.evidence != record.evidence {
                    return Err("Saved local comment needs reconciliation before editing".into());
                }
            } else if previous.evidence == record.evidence {
                return Err("This variable already has a comment under another selector".into());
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
                return Err("Local-comment evidence exceeds 64 KiB".into());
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
        self.commit_changes(expected_revision, "Edit local comment".into(), changes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comments_reopen_and_undo_without_rebinding_to_changed_variables() {
        let program = kirin_domain::program::sample();
        let path = std::env::temp_dir().join(format!(
            "kirin-local-comment-{}-{}.kirin",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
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
        let baseline = DecompilerOutput {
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
        };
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
