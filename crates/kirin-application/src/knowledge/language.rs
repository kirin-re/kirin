//! The decompiler output language chosen for a function. The engine picks
//! one language for a whole image, so C++ with a little Rust linked in
//! prints as Rust; this overrides it per function.
use super::*;
use kirin_domain::pseudocode::OutputLanguage;

const LANGUAGE: &str = "annotation.decompiler-language";

impl Knowledge {
    /// The language chosen for the function at `function`, if any.
    pub fn decompiler_language(&self, function: &Location) -> Option<OutputLanguage> {
        let key = AssertionKey {
            location: function.clone(),
            property: LANGUAGE.into(),
        };
        OutputLanguage::parse(&self.project.assertion(&key)?.value)
    }

    /// Choose (or with `None`, stop choosing) the function's language.
    pub fn edit_decompiler_language(
        &self,
        expected_revision: u64,
        program: &Program,
        function: u64,
        language: Option<OutputLanguage>,
    ) -> Result<Self, String> {
        if !program.functions.iter().any(|f| f.start == function) {
            return Err("No function starts here".into());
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
        let label = match language {
            Some(language) => format!("Decompile as {}", language.label()),
            None => "Decompile in the automatic language".into(),
        };
        self.commit_changes(
            expected_revision,
            label,
            vec![Change { key, before, after }],
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_function_language_is_saved_undone_and_cleared() {
        let program = kirin_domain::program::sample();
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
