//! Output language of single functions.
//!
//! An image has at most one language (`Program::language`), so a C++ function in an image that is
//! mostly Rust is printed as Rust. The language that the user chooses for a function overrides the
//! image language for that function.

use super::*;
use kirin_core::decompiler::OutputLanguage;

const LANGUAGE: &str = "annotation.decompiler-language";

impl Knowledge {
    /// Returns the output language that the user chose for `function`.
    pub fn decompiler_language(&self, function: &Location) -> Option<OutputLanguage> {
        let key = AssertionKey {
            location: function.clone(),
            property: LANGUAGE.into(),
        };
        OutputLanguage::parse(&self.project.assertion(&key)?.value)
    }

    /// Sets the output language of the function at `function`.
    ///
    /// With `None`, the function uses the automatic language again.
    ///
    /// # Errors
    ///
    /// Returns a message if no function starts at `function`, the revision is stale, or
    /// the commit fails.
    pub fn edit_decompiler_language(
        &self,
        expected_revision: u64,
        program: &Program,
        function: u64,
        language: Option<OutputLanguage>,
    ) -> Result<Self, String> {
        if !program.functions.starting_at(function).is_some() {
            return Err(tr!("no-function-starts-here"));
        }
        let key = AssertionKey {
            location: program.location(function),
            property: LANGUAGE.into(),
        };
        let before = self.project.assertion(&key).cloned();
        let after = language.map(|language| Assertion {
            value: language.id().into(),
            origin: Origin::User,
        });
        if before == after {
            return Ok(self.clone());
        }
        let action = Action::DecompileAs {
            language: language.map(|language| language.label().to_string()),
        };
        self.commit_changes(
            expected_revision,
            action,
            vec![Change { key, before, after }],
        )
    }

    /// Returns the output language of `function`, with `batch`'s staged changes overlaid (RFC 0014).
    pub fn decompiler_language_with_batch(
        &self,
        function: &Location,
        batch: &Batch,
    ) -> Option<OutputLanguage> {
        match batch.raw_value(function, LANGUAGE) {
            Some(Some(value)) => OutputLanguage::parse(value),
            Some(None) => None,
            None => self.decompiler_language(function),
        }
    }

    /// Stages a decompiler output language override into `batch` (RFC 0014).
    pub fn batch_decompiler_language(
        &self,
        batch: &mut Batch,
        program: &Program,
        function: u64,
        language: Option<OutputLanguage>,
    ) -> Result<(), String> {
        let edits = self.function_edits_with_batch(program, batch)?;
        let exists = match edits.get(&function) {
            Some(edit) => !edit.deleted,
            None => program.functions.starting_at(function).is_some(),
        };
        if !exists {
            return Err(tr!("no-function-starts-here"));
        }
        let key = AssertionKey {
            location: program.location(function),
            property: LANGUAGE.into(),
        };
        let before = self.project.assertion(&key).cloned();
        let after = language.map(|language| Assertion {
            value: language.id().into(),
            origin: Origin::User,
        });
        batch.apply_changes(self, vec![Change { key, before, after }])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_function_language_is_saved_undone_and_cleared() {
        let program = kirin_core::program::sample();
        let function = program.functions[0].start;
        let location = program.location(function);
        let dir = std::env::temp_dir().join(format!("kirin-language-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("p.kirin");
        let _ = std::fs::remove_file(&path);
        let knowledge = Knowledge::load_at(&program, None, path.clone()).unwrap();
        assert_eq!(knowledge.decompiler_language(&location), None);
        let rust = knowledge
            .edit_decompiler_language(
                knowledge.revision(),
                &program,
                function,
                Some(OutputLanguage::Rust),
            )
            .unwrap();

        assert_eq!(
            rust.decompiler_language(&location),
            Some(OutputLanguage::Rust)
        );

        let same = rust
            .edit_decompiler_language(
                rust.revision(),
                &program,
                function,
                Some(OutputLanguage::Rust),
            )
            .unwrap();
        assert_eq!(same.revision(), rust.revision());
        let undone = rust.undo(rust.revision()).unwrap();
        assert_eq!(undone.decompiler_language(&location), None);
        let go = undone
            .edit_decompiler_language(
                undone.revision(),
                &program,
                function,
                Some(OutputLanguage::Go),
            )
            .unwrap();
        assert_eq!(go.decompiler_language(&location), Some(OutputLanguage::Go));
        let cleared = go
            .edit_decompiler_language(go.revision(), &program, function, None)
            .unwrap();
        assert_eq!(cleared.decompiler_language(&location), None);
        assert!(
            knowledge
                .edit_decompiler_language(knowledge.revision(), &program, function + 1, None)
                .is_err()
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
