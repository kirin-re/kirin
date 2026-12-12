//! User memory layouts.
//!
//! The user can replace the loader's memory layout of an image with a layout of their own.
//!
//! The whole layout is stored as one assertion, so each edit is atomic and undoable.

use super::*;
const PROPERTY: &str = "analysis.memory-layout";
impl Knowledge {
    fn memory_key(program: &Program) -> AssertionKey {
        AssertionKey {
            location: program.location(0),
            property: PROPERTY.into(),
        }
    }

    /// Returns the saved memory layout of `program`, or `None` if the loader layout applies.
    ///
    /// # Errors
    ///
    /// Returns a message if the saved layout cannot be parsed or fails validation.
    pub fn memory_layout(&self, program: &Program) -> Result<Option<&Layout>, String> {
        let layouts = self.index.layouts.get_or_init(|| {
            self.grouped(|property| property == PROPERTY)
                .into_iter()
                .filter_map(|((image, space), entries)| {
                    // The layout of an image is saved at address 0 of its address space.
                    let (_, assertion) = entries
                        .into_iter()
                        .find(|(key, _)| key.location.virtual_address == 0)?;
                    let layout = serde_json::from_str::<Layout>(&assertion.value)
                        .map_err(|e| format!("Invalid saved memory layout: {e}"))
                        .and_then(|layout| layout.validate(&space).map(|()| layout));
                    Some(((image, space), layout))
                })
                .collect()
        });
        scoped(layouts, program)
    }

    /// Saves `layout` as the memory layout of `baseline`, or restores the loader layout with
    /// `None`.
    ///
    /// `source` is the original binary, or `None` if there is none. The layout is applied to
    /// `baseline` before the commit, so an invalid layout is rejected at that step.
    ///
    /// # Errors
    ///
    /// Returns a message in these cases:
    ///
    /// - The revision is stale.
    /// - The original binary is not the file that `baseline` was loaded from.
    /// - The layout does not apply to `baseline`.
    /// - The commit fails.
    pub fn edit_memory_layout(
        &self,
        expected: u64,
        baseline: &Program,
        source: Option<&Path>,
        layout: Option<Layout>,
    ) -> Result<Self, String> {
        if self.revision() != expected {
            return Err("Project changed; reopen the memory editor".into());
        }
        if let Some(source) = source
            && kirin_analysis::Engine::image_identity(source).map_err(|e| e.to_string())?
                != baseline.source_identity()
        {
            return Err("Original binary changed; reopen it before editing memory".into());
        }
        if let Some(layout) = &layout {
            layout.apply(baseline, source)?;
        }
        let key = Self::memory_key(baseline);
        let before = self.project.assertion(&key).cloned();
        let after = layout
            .map(|layout| {
                serde_json::to_string(&layout).map(|value| Assertion {
                    value,
                    origin: Origin::User,
                })
            })
            .transpose()
            .map_err(|e| e.to_string())?;
        self.commit_changes(
            expected,
            if after.is_some() {
                "Edit memory blocks"
            } else {
                "Restore loader memory layout"
            }
            .into(),
            vec![Change { key, before, after }],
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn invalid_file_mapping_and_changed_source_never_commit() {
        let root = std::env::temp_dir().join(format!("kirin-memory-file-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let source = root.join("source.bin");
        std::fs::write(&source, [1_u8, 2, 3, 4]).unwrap();
        let mut program = kirin_core::program::sample();
        program.image = kirin_analysis::Engine::image_identity(&source).unwrap();
        let database = root.join("project.kirin");
        let knowledge = Knowledge::load_at(&program, None, database).unwrap();
        let mut layout = Layout::from_program(&program);
        layout.blocks[0].backing = crate::memory::layout::Backing::File {
            source: None,
            offset: 3,
            initialized: 2,
        };

        assert!(
            knowledge
                .edit_memory_layout(0, &program, Some(&source), Some(layout.clone()))
                .err()
                .unwrap()
                .contains("but this region reads up to offset")
        );
        assert_eq!(knowledge.revision(), 0);
        std::fs::write(&source, [9_u8, 2, 3, 4]).unwrap();
        assert!(
            knowledge
                .edit_memory_layout(0, &program, Some(&source), Some(layout))
                .err()
                .unwrap()
                .contains("changed")
        );
        assert!(knowledge.memory_layout(&program).unwrap().is_none());
        drop(knowledge);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn layout_is_atomic_durable_undoable_and_resettable() {
        let program = kirin_core::program::sample();
        let path =
            std::env::temp_dir().join(format!("kirin-memory-{}.kirin", crate::scratch::unique()));
        let initial = Knowledge::load_at(&program, None, path.clone()).unwrap();
        let mut layout = Layout::from_program(&program);
        layout.blocks[0].name = "custom text".into();
        let saved = initial
            .edit_memory_layout(0, &program, None, Some(layout.clone()))
            .unwrap();
        assert_eq!(saved.memory_layout(&program).unwrap(), Some(&layout));
        let reopened = Knowledge::load_at(&program, None, path.clone()).unwrap();
        assert_eq!(reopened.memory_layout(&program).unwrap(), Some(&layout));
        assert!(
            reopened
                .edit_memory_layout(0, &program, None, None)
                .is_err()
        );

        let undone = reopened.undo(1).unwrap();
        assert!(undone.memory_layout(&program).unwrap().is_none());
        let redone = undone.redo(2).unwrap();
        assert_eq!(redone.memory_layout(&program).unwrap(), Some(&layout));
        let reset = redone.edit_memory_layout(3, &program, None, None).unwrap();
        assert!(reset.memory_layout(&program).unwrap().is_none());
        assert!(
            reset
                .undo(4)
                .unwrap()
                .memory_layout(&program)
                .unwrap()
                .is_some()
        );

        drop(initial);
        drop(saved);
        drop(reopened);
        drop(undone);
        drop(redone);
        drop(reset);
        std::fs::remove_file(path).unwrap();
    }
}
