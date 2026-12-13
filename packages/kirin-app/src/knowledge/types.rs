//! User types, stored in the project as one assertion per type.
//!
//! Each type is stored in the `kirin.types` address space of its image under its type ID. A rename
//! therefore keeps the ID, and every reference to the type stays valid. An edit that changes the
//! size of a type also resizes the data typed with it, in the same transaction. Removing a type
//! returns the data typed with it to automatic analysis.

use super::classification::diff;
use super::*;
use crate::types::problems::problem_text;
use kirin_core::{
    data::DataType,
    types::{TypeDef, TypeId, TypeTable},
};
use std::ops::Range;

/// Address space of type assertions. No program uses it as its own address space.
pub const SPACE: &str = "kirin.types";
const PROPERTY: &str = "type.definition";

/// Value of a type assertion that deletes a debug-info type.
const DELETED: &str = "null";

/// Single change in a batch of type edits.
#[derive(Clone, Debug)]
pub enum TypeEdit {
    /// Creates or replaces a type.
    Set(TypeId, TypeDef),

    /// Removes a type. Types that still refer to it must be changed or removed in the same batch.
    Remove(TypeId),

    /// Types the data in `range` as items of `kind`.
    ///
    /// The typing is applied after the `Set` and `Remove` edits of the batch.
    Apply(Range<u64>, DataType),
}

/// Places where other types and data use a type.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Uses {
    /// IDs of the types whose definitions refer to the type.
    pub types: Vec<TypeId>,
    /// Address ranges of the data typed with the type.
    pub data: Vec<Range<u64>>,
}

fn location(program: &Program, id: TypeId) -> Location {
    Location {
        image: program.image.clone(),
        address_space: SPACE.into(),
        virtual_address: id.0.into(),
    }
}

impl Knowledge {
    /// Returns the type table of `program`. User types are layered over debug-info types.
    ///
    /// The debug-info types come from `Program::debug`. User types replace or delete them by ID.
    /// The composed table is cached and reused while `Program::debug` is the same allocation.
    pub fn types(&self, program: &Program) -> Arc<TypeTable> {
        let mut composed = self
            .index
            .composed
            .lock()
            .expect("composing a type table does not panic");
        if let Some((debug, table)) = &*composed
            && Arc::ptr_eq(debug, &program.debug)
        {
            return table.clone();
        }

        let mut types: BTreeMap<_, _> = program
            .debug
            .types
            .iter()
            .map(|(id, def)| (id, def.clone()))
            .collect();
        for (id, def) in self.user_types(program) {
            match def {
                Some(def) => types.insert(*id, def.clone()),
                None => types.remove(id),
            };
        }
        let table = Arc::new(TypeTable::new(types));
        *composed = Some((program.debug.clone(), table.clone()));
        table
    }

    /// Returns the types that the user defined for `program` keyed by ID.
    ///
    /// `None` deletes a debug-info type. Records that do not parse are skipped, so one bad record
    /// does not make the whole project unreadable.
    pub fn user_types(&self, program: &Program) -> &BTreeMap<TypeId, Option<TypeDef>> {
        static NONE: BTreeMap<TypeId, Option<TypeDef>> = BTreeMap::new();
        let types = self.index.types.get_or_init(|| {
            let mut types: HashMap<String, BTreeMap<_, _>> = HashMap::new();
            for ((image, space), entries) in self.grouped(|property| property == PROPERTY) {
                if space != SPACE {
                    continue;
                }
                let types = types.entry(image).or_default();
                for (key, assertion) in entries {
                    let Ok(id) = u32::try_from(key.location.virtual_address) else {
                        continue;
                    };
                    if assertion.value == DELETED {
                        types.insert(TypeId(id), None);
                    } else if let Ok(def) = serde_json::from_str::<TypeDef>(&assertion.value) {
                        types.insert(TypeId(id), Some(def));
                    }
                }
            }
            types
        });
        types.get(&program.image).unwrap_or(&NONE)
    }

    /// Returns the types that refer to `id` and any data ranges typed with it.
    ///
    /// # Errors
    ///
    /// Returns a message if the saved classifications are invalid.
    pub fn type_uses(&self, program: &Program, id: TypeId) -> Result<Uses, String> {
        let table = self.types(program);
        Ok(Uses {
            types: table.users(id),
            data: self
                .classifications(program)?
                .iter()
                .filter(|entry| {
                    matches!(entry.classification,
                        Classification::Data(DataType::Typed { id: used, .. }) if used == id)
                })
                .map(|entry| entry.range.clone())
                .collect(),
        })
    }

    /// Applies `edits` as one undo step labeled `label`.
    ///
    /// - Data typed with a type whose size changes is resized.
    /// - Data typed with a removed type returns to automatic analysis.
    ///
    /// # Errors
    ///
    /// Returns a message for the user in these cases:
    ///
    /// - The revision is stale.
    /// - An edit changes debug-info types that the decompiler reads itself.
    /// - A set type is invalid in the resulting table.
    /// - A remaining type still refers to a removed type.
    /// - Resized or applied data would overlap other data or leave mapped memory.
    /// - The commit fails.
    pub fn edit_types(
        &self,
        expected_revision: u64,
        program: &Program,
        action: Action,
        edits: &[TypeEdit],
    ) -> Result<Self, String> {
        if expected_revision != self.revision() {
            return Err(tr!("project-changed-retry"));
        }
        let changes = self.type_changes(program, edits)?;
        self.commit_changes(expected_revision, action, changes)
    }

    /// Returns the type table of `program` with `batch`'s staged type edits overlaid.
    pub fn types_with_batch(&self, program: &Program, batch: &Batch) -> TypeTable {
        let mut table = (*self.types(program)).clone();
        for (key, change) in &batch.changes {
            if key.property != PROPERTY
                || key.location.image != program.image
                || key.location.address_space != SPACE
            {
                continue;
            }
            let Ok(id) = u32::try_from(key.location.virtual_address) else {
                continue;
            };
            let id = TypeId(id);
            match &change.after {
                Some(a) if a.value == DELETED => {
                    table.remove(id);
                }
                Some(a) => {
                    if let Ok(def) = serde_json::from_str::<TypeDef>(&a.value) {
                        table.insert(id, def);
                    }
                }
                None => match program.debug.types.get(id) {
                    Some(def) => table.insert(id, def.clone()),
                    None => {
                        table.remove(id);
                    }
                },
            }
        }
        table
    }

    /// Stages `edits` into `batch` (RFC 0007, 0013), validating against the snapshot plus any
    /// types and classifications already staged in `batch`.
    pub fn batch_types(
        &self,
        batch: &mut Batch,
        program: &Program,
        edits: &[TypeEdit],
    ) -> Result<(), String> {
        let before = self.types_with_batch(program, batch);
        let previous = self.classifications_with_batch(program, batch)?;
        let changes = self.type_changes_from(program, &before, &previous, edits)?;
        batch.apply_changes(self, changes)
    }

    /// Validates `edits` the same way as [`Self::edit_types`] and returns their assertion changes.
    pub(super) fn type_changes(
        &self,
        program: &Program,
        edits: &[TypeEdit],
    ) -> Result<Vec<Change>, String> {
        let before = self.types(program);
        let previous = self.classifications(program)?;
        self.type_changes_from(program, &before, previous, edits)
    }

    fn type_changes_from(
        &self,
        program: &Program,
        before: &TypeTable,
        previous: &[ClassifiedRange],
        edits: &[TypeEdit],
    ) -> Result<Vec<Change>, String> {

        // When the engine reads the debug info itself, the decompiler never sees an edit to
        // those types, so such edits are refused.
        if let Some(language) = &program.debug.engine_language {
            let debug = &program.debug.types;
            if let Some(id) = edits.iter().find_map(|edit| match edit {
                TypeEdit::Set(id, def)
                    if debug.get(*id).is_some() && before.get(*id) != Some(def) =>
                {
                    Some(*id)
                }
                TypeEdit::Remove(id) if debug.get(*id).is_some() => Some(*id),
                _ => None,
            }) {
                let name = &debug
                    .get(id)
                    .expect("the edit is of a debug-info type")
                    .name;
                return Err(tr!(
                    "knowledge-debug-type-read-only",
                    name = name.as_str(),
                    language = language.as_str()
                ));
            }
        }
        let mut after = before.clone();
        let mut removed = Vec::new();

        for edit in edits {
            match edit {
                TypeEdit::Set(id, def) => after.insert(*id, def.clone()),
                TypeEdit::Remove(id) => {
                    after.remove(*id);
                    removed.push(*id);
                }
                TypeEdit::Apply(..) => {}
            }
        }

        // Structs laid out by C rules are packed again when a member changes size. Records that
        // use them are laid out again as well.
        let set: Vec<_> = edits
            .iter()
            .filter_map(|edit| match edit {
                TypeEdit::Set(id, _) => Some(*id),
                _ => None,
            })
            .collect();
        for (id, def) in after.reflow(before, &set, program.layout) {
            if !set.contains(&id) {
                after.insert(id, def);
            }
        }
        for edit in edits {
            if let TypeEdit::Set(id, def) = edit {
                let mut others = after.clone();
                others.remove(*id);
                if let Some(problem) = others.problems(*id, def, program.layout).first() {
                    return Err(format!("{}: {}", def.name, problem_text(&problem.kind)));
                }
            }
        }
        for id in &removed {
            if let Some(user) = after.users(*id).first() {
                let user = after
                    .get(*user)
                    .expect("users are types of the table")
                    .name
                    .as_str();
                return Err(match before.get(*id) {
                    Some(def) => tr!("type-in-use", name = def.name.as_str(), user = user),
                    None => tr!("type-in-use-unnamed", user = user),
                });
            }
        }
        let mut changes = Vec::new();

        for id in before
            .iter()
            .map(|(id, _)| id)
            .chain(after.iter().map(|(id, _)| id))
            .collect::<std::collections::BTreeSet<_>>()
        {
            let key = AssertionKey {
                location: location(program, id),
                property: PROPERTY.into(),
            };
            let old = self.project.assertion(&key).cloned();

            // Only differences from the debug-info layer are stored.
            let derived = program.debug.types.get(id);
            let new = match after.get(id) {
                Some(def) if derived == Some(def) => None,
                None if derived.is_some() => Some(Assertion {
                    value: DELETED.into(),
                    origin: Origin::User,
                }),
                Some(def) => Some(Assertion {
                    value: serde_json::to_string(def).map_err(|e| e.to_string())?,
                    origin: match &def.provenance {
                        kirin_core::types::Provenance::Imported(file) => {
                            Origin::Imported(file.clone())
                        }
                        _ => Origin::User,
                    },
                }),
                None => None,
            };
            if old != new || before.get(id) != after.get(id) {
                changes.push(Change {
                    key,
                    before: old,
                    after: new,
                });
            }
        }

        // Typed data is resized along with its type. Data of removed types is released.
        let mut typed = program.clone();
        typed.types = std::sync::Arc::new(after.clone());
        let mut next = Vec::new();

        for entry in previous {
            let Classification::Data(kind @ DataType::Typed { id, .. }) = entry.classification
            else {
                next.push(entry.clone());
                continue;
            };
            if after.get(id).is_none() {
                continue;
            }
            let old = kind.unit(program.layout, before);
            let new = kind.unit(program.layout, &after);

            match (old, new) {
                (Some(old), Some(new)) if old != new => {
                    let items = (entry.range.end - entry.range.start) / old;
                    let end = entry
                        .range
                        .start
                        .checked_add(items * new)
                        .ok_or_else(|| tr!("knowledge-resized-data-overflow"))?;
                    next.push(ClassifiedRange {
                        range: entry.range.start..end,
                        classification: entry.classification,
                    });
                }
                (_, None) => {}
                _ => next.push(entry.clone()),
            }
        }
        for edit in edits {
            if let TypeEdit::Apply(range, kind) = edit {
                if kind.unit(program.layout, &after).is_none() {
                    return Err(tr!("knowledge-type-has-no-size"));
                }
                next.retain(|entry| {
                    entry.range.end <= range.start || entry.range.start >= range.end
                });
                next.push(ClassifiedRange {
                    range: range.clone(),
                    classification: Classification::Data(*kind),
                });
            }
        }
        next.sort_by_key(|entry| entry.range.start);

        for pair in next.windows(2) {
            if pair[0].range.end > pair[1].range.start {
                return Err(tr!(
                    "knowledge-typed-data-overlap",
                    address = format!("0x{:x}", pair[0].range.start),
                    other = format!("0x{:x}", pair[1].range.start)
                ));
            }
        }
        for entry in &next {
            if !typed.contains_range(&entry.range) {
                return Err(tr!(
                    "knowledge-typed-data-unmapped",
                    address = format!("0x{:x}", entry.range.start)
                ));
            }
        }
        changes.extend(diff(program, previous, &next));
        Ok(changes)
    }
}

#[cfg(test)]
#[allow(clippy::single_range_in_vec_init)]
mod tests {
    use super::*;
    use kirin_core::{
        data::Scalar,
        types::{Field, Provenance, TypeExpr, TypeKind},
    };
    struct Database(PathBuf);
    impl Drop for Database {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    fn header(size: u64) -> TypeDef {
        TypeDef {
            name: "Header".into(),
            kind: TypeKind::Struct {
                size,
                fields: vec![Field {
                    offset: 0,
                    name: "magic".into(),
                    ty: TypeExpr::Scalar(Scalar::Unsigned(4)),
                    comment: String::new(),
                    bits: None,
                }],
            },
            comment: String::new(),
            provenance: Provenance::User,
        }
    }

    #[test]
    fn debug_info_types_are_a_layer_beneath_user_edits() {
        let mut program = kirin_core::program::sample();
        let derived = TypeId(kirin_core::types::DERIVED_BASE);

        program.debug = std::sync::Arc::new(kirin_core::types::DebugInfo {
            types: TypeTable::new([(derived, header(4))].into_iter().collect()),
            ..Default::default()
        });

        let path = Database(
            std::env::temp_dir().join(format!("kirin-debug-types-{}.kirin", std::process::id())),
        );
        let _ = std::fs::remove_file(&path.0);
        let knowledge = Knowledge::load_at(&program, None, path.0.clone()).unwrap();

        // Without user edits, the debug-info type is visible, and new user types start at ID 1.
        assert_eq!(knowledge.types(&program).get(derived), Some(&header(4)));
        assert_eq!(knowledge.types(&program).next_id(), TypeId(1));

        // The edit keeps the debug-info ID, and reopening the project keeps the edit.
        let edited = knowledge
            .edit_types(
                0,
                &program,
                Action::AddType,
                &[TypeEdit::Set(derived, header(8))],
            )
            .unwrap();
        let reopened = Knowledge::load_at(&program, None, path.0.clone()).unwrap();
        assert_eq!(reopened.types(&program).get(derived), Some(&header(8)));

        // Setting the debug-info definition again stores no assertion.
        let restored = edited
            .edit_types(
                1,
                &program,
                Action::AddType,
                &[TypeEdit::Set(derived, header(4))],
            )
            .unwrap();

        assert!(
            restored
                .project
                .assertions()
                .all(|(key, _)| key.property != PROPERTY)
        );

        // Deleting the type hides it, and undo restores it.
        let deleted = restored
            .edit_types(2, &program, Action::AddType, &[TypeEdit::Remove(derived)])
            .unwrap();
        assert!(deleted.types(&program).get(derived).is_none());
        let undone = deleted.undo(3).unwrap();
        assert_eq!(undone.types(&program).get(derived), Some(&header(4)));
    }

    #[test]
    fn types_persist_resize_their_data_refuse_dangling_uses_and_undo() {
        let program = kirin_core::program::sample();
        let path = Database(
            std::env::temp_dir().join(format!("kirin-types-{}.kirin", crate::scratch::unique())),
        );
        let knowledge = Knowledge::load_at(&program, None, path.0.clone()).unwrap();
        let id = TypeId(1);
        let typed = DataType::Typed { id, count: 2 };
        let created = knowledge
            .edit_types(
                0,
                &program,
                Action::CreateType {
                    name: "Header".into(),
                },
                &[
                    TypeEdit::Set(id, header(8)),
                    TypeEdit::Apply(0x2000..0x2010, typed),
                ],
            )
            .unwrap();
        assert_eq!(created.undo_label().as_deref(), Some("create type Header"));
        let reopened = Knowledge::load_at(&program, None, path.0.clone()).unwrap();
        assert_eq!(reopened.types(&program).get(id), Some(&header(8)));
        assert_eq!(
            reopened.type_uses(&program, id).unwrap().data,
            [0x2000..0x2010]
        );

        // Growing the type resizes its data in the same step.
        let grown = reopened
            .edit_types(
                1,
                &program,
                Action::AddType,
                &[TypeEdit::Set(id, header(12))],
            )
            .unwrap();

        assert_eq!(
            grown.type_uses(&program, id).unwrap().data,
            [0x2000..0x2018]
        );

        // Removing Header is refused while Wrapper refers to it.
        let user = TypeDef {
            name: "Wrapper".into(),
            kind: TypeKind::Typedef(TypeExpr::Named(id)),
            comment: String::new(),
            provenance: Provenance::User,
        };
        let wrapped = grown
            .edit_types(
                2,
                &program,
                Action::AddType,
                &[TypeEdit::Set(TypeId(2), user)],
            )
            .unwrap();
        let refused = wrapped
            .edit_types(3, &program, Action::AddType, &[TypeEdit::Remove(id)])
            .err()
            .unwrap();
        assert!(refused.contains("is used by Wrapper"), "{refused}");

        // Removing both types releases their data, and undo restores it.
        let removed = wrapped
            .edit_types(
                3,
                &program,
                Action::AddType,
                &[TypeEdit::Remove(id), TypeEdit::Remove(TypeId(2))],
            )
            .unwrap();
        assert!(removed.types(&program).is_empty());
        assert!(removed.classifications(&program).unwrap().is_empty());
        let restored = removed.undo(4).unwrap();
        assert_eq!(restored.types(&program).len(), 2);
        assert_eq!(
            restored.type_uses(&program, id).unwrap().data,
            [0x2000..0x2018]
        );

        // An invalid definition is refused with an error that mentions the type.
        let mut bad = header(2);
        bad.name = "Header".into();
        assert!(
            restored
                .edit_types(5, &program, Action::AddType, &[TypeEdit::Set(id, bad)])
                .err()
                .unwrap()
                .contains("past the end")
        );
    }
}
