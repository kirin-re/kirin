//! Saved function signatures and local variable types.
//!
//! The decompiler applies both as `prototype` and `type` directives. Local types are matched to
//! variables by evidence in the unannotated output, as local names are. A type is never moved to
//! another variable by spelling alone.

use super::locals::evidence;
use super::*;
use kirin_core::{
    decompiler::{DecompilerOutput, Variable},
    types::{Signature, TypeExpr},
};
use serde::{Deserialize, Serialize};

const LOCAL_PREFIX: &str = "annotation.local-type.";
const SIGNATURE: &str = "annotation.signature";

/// Cancellable request for the C declarations of saved signatures.
///
/// The listing shows these declarations in function headings.
#[derive(Clone, Default)]
pub struct DeclarationRequest {
    cancellation: kirin_analysis::Cancellation,
}

impl DeclarationRequest {
    /// Cancels the request so that a running or later [`Self::run`] returns `None`.
    pub fn cancel(&self) {
        self.cancellation.cancel();
    }

    /// Returns the C declaration of every function with a saved signature keyed by start address.
    ///
    /// Callers run this on a worker thread, since it declares every saved signature in turn.
    ///
    /// # Returns
    ///
    /// Returns `None` if the request was cancelled.
    pub fn run(
        &self,
        knowledge: &Knowledge,
        program: &Program,
    ) -> Option<std::collections::BTreeMap<u64, String>> {
        knowledge.signature_declarations(program, &self.cancellation)
    }
}

/// Saved user type for a local variable.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalType {
    version: u32,
    engine: String,

    /// Name of the variable in the baseline (e.g. `a0`). The record key is built from it.
    pub selector: String,

    /// Type given to the variable.
    pub ty: TypeExpr,

    /// Evidence of the variable from the baseline. `locals::evidence` normalizes it.
    pub evidence: Variable,
}

/// Parts of a declaration edited in the decompiler. [`Knowledge::edit_declaration`] saves them.
#[derive(Default)]
pub struct DeclarationParts<'a> {
    /// New name of the function. It is `None` unless the edit renames the function.
    pub function_name: Option<&'a str>,

    /// New signature of the function. It is `None` unless the edit changes the signature.
    pub signature: Option<&'a Signature>,

    /// Variable, selector, and new type of each retyped local or parameter.
    pub retypes: Vec<(&'a Variable, &'a str, &'a TypeExpr)>,

    /// Variable, selector, and new name of each renamed local.
    pub renames: Vec<(&'a Variable, &'a str, &'a str)>,
}

impl Knowledge {
    // Returns the saved prototypes spelled for listing headings, or `None` if cancelled.
    fn signature_declarations(
        &self,
        program: &Program,
        cancellation: &kirin_analysis::Cancellation,
    ) -> Option<std::collections::BTreeMap<u64, String>> {
        if cancellation.is_cancelled() {
            return None;
        }
        let types = self.types(program);
        let mut declarations = std::collections::BTreeMap::new();

        for (start, signature) in self.signatures(program) {
            if cancellation.is_cancelled() {
                return None;
            }
            let name = program
                .functions
                .starting_at(start)
                .map_or_else(|| format!("sub_{start:x}"), |f| f.name.clone());
            declarations.insert(
                start,
                types.declare(
                    &TypeExpr::Function(Box::new(signature)),
                    &name,
                    kirin_core::types::Spelling::C,
                ),
            );
        }
        (!cancellation.is_cancelled()).then_some(declarations)
    }

    /// Returns the saved signature of `function` with `batch`'s staged changes overlaid.
    pub fn signature_with_batch(&self, function: &Location, batch: &Batch) -> Option<Signature> {
        if let Some(staged) = batch.raw_value(function, SIGNATURE) {
            return staged.and_then(|v| serde_json::from_str(v).ok());
        }
        self.signature(function)
    }

    /// Stages setting or clearing the signature of `function` into `batch` (RFC 0007, 0013).
    ///
    /// Validates that a function starts at `function` (in `program` or staged in `batch`) and
    /// that every referenced type exists in the snapshot + `batch`.
    pub fn batch_declaration(
        &self,
        batch: &mut Batch,
        program: &Program,
        function: u64,
        signature: Option<Signature>,
    ) -> Result<(), String> {
        let edits = self.function_edits_with_batch(program, batch)?;
        let exists = match edits.get(&function) {
            Some(edit) => !edit.deleted,
            None => program.functions.starting_at(function).is_some(),
        };
        if !exists {
            return Err(tr!("no-function-starts-here"));
        }
        let types = self.types_with_batch(program, batch);
        let mut referenced = Vec::new();
        if let Some(sig) = &signature {
            let ty = TypeExpr::Function(Box::new(sig.clone()));
            if let Some(missing) = missing_type(&types, &ty) {
                return Err(missing);
            }
            if sig
                .params
                .iter()
                .any(|p| !p.name.is_empty() && !kirin_core::types::identifier(&p.name))
            {
                return Err(tr!("knowledge-parameter-name-invalid"));
            }
            referenced = named_types(&ty);
        }
        let key = AssertionKey {
            location: program.location(function),
            property: SIGNATURE.into(),
        };
        let before = self.project.assertion(&key).cloned();
        let after = signature
            .as_ref()
            .map(|sig| {
                serde_json::to_string(sig).map(|value| Assertion {
                    value,
                    origin: batch.origin.clone(),
                })
            })
            .transpose()
            .map_err(|e| e.to_string())?;
        batch.apply_changes(self, vec![Change { key, before, after }])?;
        for id in referenced {
            batch.record_referenced_type(self, program, id);
        }
        Ok(())
    }

    /// Returns the saved signature of `function`.
    pub fn signature(&self, function: &Location) -> Option<Signature> {
        let key = AssertionKey {
            location: function.clone(),
            property: SIGNATURE.into(),
        };
        serde_json::from_str(&self.project.assertion(&key)?.value).ok()
    }

    /// Returns each saved signature of `program` with its function's start address.
    pub fn signatures(&self, program: &Program) -> Vec<(u64, Signature)> {
        self.project
            .assertions()
            .filter(|(key, _)| {
                key.property == SIGNATURE
                    && key.location.image == program.image
                    && key.location.address_space == program.address_space
            })
            .filter_map(|(key, assertion)| {
                Some((
                    key.location.virtual_address,
                    serde_json::from_str(&assertion.value).ok()?,
                ))
            })
            .collect()
    }

    // Validates the signature and returns the change that sets or clears it.
    pub(super) fn signature_change(
        &self,
        program: &Program,
        function: u64,
        signature: Option<&Signature>,
    ) -> Result<Vec<Change>, String> {
        if !program.functions.starting_at(function).is_some() {
            return Err(tr!("no-function-starts-here"));
        }
        if let Some(signature) = signature {
            let ty = TypeExpr::Function(Box::new(signature.clone()));
            if let Some(missing) = missing_type(&self.types(program), &ty) {
                return Err(missing);
            }
            if signature
                .params
                .iter()
                .any(|p| !p.name.is_empty() && !kirin_core::types::identifier(&p.name))
            {
                return Err(tr!("knowledge-parameter-name-invalid"));
            }
        }
        let key = AssertionKey {
            location: program.location(function),
            property: SIGNATURE.into(),
        };
        let before = self.project.assertion(&key).cloned();
        let after = signature
            .map(|signature| {
                serde_json::to_string(signature).map(|value| Assertion {
                    value,
                    origin: Origin::User,
                })
            })
            .transpose()
            .map_err(|e| e.to_string())?;
        Ok(if before == after {
            vec![]
        } else {
            vec![Change { key, before, after }]
        })
    }

    /// Saves a declaration edited in the decompiler as one undo step.
    ///
    /// The edit may change the function's name and signature, a local's type, and local names.
    /// `baseline` must be the unannotated output that the variables and selectors come from.
    ///
    /// # Errors
    ///
    /// Returns the first validation error of any part, or a message if the revision is
    /// stale or the commit fails.
    pub fn edit_declaration(
        &self,
        expected_revision: u64,
        program: &Program,
        baseline: &DecompilerOutput,
        parts: &DeclarationParts<'_>,
    ) -> Result<Self, String> {
        let function = baseline.function.virtual_address;
        let mut changes = Vec::new();
        let table = self.types(program);
        if let Some(name) = parts.function_name {
            changes.extend(self.annotation_change(
                program,
                baseline.function.clone(),
                super::Property::Name,
                name.into(),
                Origin::User,
            )?);
        }
        if let Some(signature) = parts.signature {
            changes.extend(self.signature_change(program, function, Some(signature))?);
        }
        for (variable, selector, ty) in &parts.retypes {
            if let Some(missing) = missing_type(&table, ty) {
                return Err(missing);
            }
            changes.extend(self.local_type_change(baseline, variable, selector, Some(ty))?);
        }
        for (variable, selector, name) in &parts.renames {
            changes.extend(self.local_name_change(program, baseline, variable, selector, name)?);
        }
        let action = match parts {
            DeclarationParts {
                function_name: Some(_),
                ..
            }
            | DeclarationParts {
                signature: Some(_), ..
            } => Action::EditPrototype,
            DeclarationParts {
                retypes, renames, ..
            } if !retypes.is_empty() && !renames.is_empty() => Action::EditLocalDeclaration,
            DeclarationParts { retypes, .. } if !retypes.is_empty() => Action::ChangeLocalType,
            _ => Action::RenameLocal,
        };
        self.commit_changes(expected_revision, action, changes)
    }

    /// Returns the saved type of `variable`, which must come from an unannotated output.
    pub fn local_type(&self, function: &Location, variable: &Variable) -> Option<LocalType> {
        let wanted = evidence(variable);
        self.local_types(function)
            .into_iter()
            .find(|record| record.evidence == wanted)
    }

    /// Returns the local types saved for `function`.
    ///
    /// Records that do not parse, that have another version, or whose selector differs from
    /// their key are skipped.
    pub fn local_types(&self, function: &Location) -> Vec<LocalType> {
        self.project
            .assertions()
            .filter(|(key, _)| key.location == *function)
            .filter_map(|(key, assertion)| {
                let selector = key.property.strip_prefix(LOCAL_PREFIX)?;
                let mut record: LocalType = serde_json::from_str(&assertion.value).ok()?;
                record.evidence = evidence(&record.evidence);
                (record.version == 1 && record.selector == selector).then_some(record)
            })
            .collect()
    }

    /// Splits the saved local types into resolved and unresolved records.
    ///
    /// The first list contains the records saved by the current engine version, each matched
    /// to exactly one variable of `baseline`. The second list contains the records that need
    /// reconciliation.
    pub fn resolve_local_types(
        &self,
        baseline: &DecompilerOutput,
    ) -> (Vec<LocalType>, Vec<LocalType>) {
        self.local_types(&baseline.function)
            .into_iter()
            .partition(|record| {
                record.engine == kirin_analysis::ENGINE
                    && baseline
                        .variables
                        .iter()
                        .filter(|v| evidence(v) == record.evidence)
                        .count()
                        == 1
            })
    }

    /// Sets the type of a local variable, or clears it with `None`.
    ///
    /// `baseline` must be the unannotated output where `variable` is printed as `selector`.
    ///
    /// # Errors
    ///
    /// Returns a message in these cases:
    ///
    /// - `baseline` belongs to a different function.
    /// - The selector is invalid.
    /// - The type refers to a missing type.
    /// - The variable is absent or ambiguous.
    /// - The revision is stale.
    /// - The commit fails.
    pub fn edit_local_type(
        &self,
        expected_revision: u64,
        program: &Program,
        baseline: &DecompilerOutput,
        variable: &Variable,
        selector: &str,
        ty: Option<&TypeExpr>,
    ) -> Result<Self, String> {
        if baseline.function.image != program.image
            || baseline.function.address_space != program.address_space
            || !program
                .functions
                .iter()
                .any(|f| f.start == baseline.function.virtual_address)
        {
            return Err(tr!("decompiled-function-changed"));
        }
        if !kirin_core::types::identifier(selector) {
            return Err("Invalid local selector".into());
        }
        if let Some(ty) = ty
            && let Some(missing) = missing_type(&self.types(program), ty)
        {
            return Err(missing);
        }
        let changes = self.local_type_change(baseline, variable, selector, ty)?;
        self.commit_changes(
            expected_revision,
            if ty.is_some() {
                Action::ChangeLocalType
            } else {
                Action::ClearLocalType
            },
            changes,
        )
    }

    /// Stages a local variable type edit into `batch` (RFC 0014), validating type names
    /// against the snapshot plus any types already staged in `batch`.
    pub fn batch_local_type(
        &self,
        batch: &mut Batch,
        program: &Program,
        baseline: &DecompilerOutput,
        variable: &Variable,
        selector: &str,
        ty: Option<&TypeExpr>,
    ) -> Result<(), String> {
        if baseline.function.image != program.image
            || baseline.function.address_space != program.address_space
            || !program
                .functions
                .iter()
                .any(|f| f.start == baseline.function.virtual_address)
        {
            return Err(tr!("decompiled-function-changed"));
        }
        if !kirin_core::types::identifier(selector) {
            return Err("Invalid local selector".into());
        }
        let table = self.types_with_batch(program, batch);
        if let Some(ty) = ty
            && let Some(missing) = missing_type(&table, ty)
        {
            return Err(missing);
        }
        let mut changes = self.local_type_change(baseline, variable, selector, ty)?;
        if changes.is_empty() {
            let evidence = evidence(variable);
            let actual_selector = self
                .local_types(&baseline.function)
                .into_iter()
                .find(|record| record.evidence == evidence)
                .map_or_else(|| selector.to_owned(), |record| record.selector);
            let key = AssertionKey {
                location: baseline.function.clone(),
                property: format!("{LOCAL_PREFIX}{actual_selector}"),
            };
            let before = self.project.assertion(&key).cloned();
            changes.push(Change {
                key,
                before: before.clone(),
                after: before,
            });
        }
        batch.apply_changes(self, changes)?;
        if let Some(ty) = ty {
            for id in named_types(ty) {
                batch.record_referenced_type(self, program, id);
            }
        }
        Ok(())
    }

    // Returns the change that sets or clears the type of a local variable.
    fn local_type_change(
        &self,
        baseline: &DecompilerOutput,
        variable: &Variable,
        selector: &str,
        ty: Option<&TypeExpr>,
    ) -> Result<Vec<Change>, String> {
        let evidence = evidence(variable);
        if baseline
            .variables
            .iter()
            .filter(|v| super::locals::evidence(v) == evidence)
            .count()
            != 1
        {
            return Err(tr!("variable-not-found"));
        }

        // An existing record for this variable keeps its key.
        let selector = self
            .local_types(&baseline.function)
            .into_iter()
            .find(|record| record.evidence == evidence)
            .map_or_else(|| selector.to_owned(), |record| record.selector);
        let key = AssertionKey {
            location: baseline.function.clone(),
            property: format!("{LOCAL_PREFIX}{selector}"),
        };
        let before = self.project.assertion(&key).cloned();
        let after = match ty {
            Some(ty) => Some(Assertion {
                value: serde_json::to_string(&LocalType {
                    version: 1,
                    engine: kirin_analysis::ENGINE.into(),
                    selector: selector.clone(),
                    ty: ty.clone(),
                    evidence,
                })
                .map_err(|e| e.to_string())?,
                origin: Origin::User,
            }),
            None => None,
        };
        Ok(if before == after {
            vec![]
        } else {
            vec![Change { key, before, after }]
        })
    }

    /// Adds `def` as type `id` and assigns each listed local of `baseline` its type.
    ///
    /// Both happen in a single undo step. The undo label starts with "Use type" if `id` already has
    /// the definition `def`, and with "Adopt type" otherwise.
    ///
    /// # Errors
    ///
    /// Returns a message in these cases:
    ///
    /// - The revision is stale.
    /// - The type is invalid.
    /// - A local refers to a missing type.
    /// - A local cannot be resolved.
    /// - The commit fails.
    pub fn adopt_type(
        &self,
        expected_revision: u64,
        program: &Program,
        baseline: &DecompilerOutput,
        id: kirin_core::types::TypeId,
        def: kirin_core::types::TypeDef,
        locals: &[(Variable, String, TypeExpr)],
    ) -> Result<Self, String> {
        if expected_revision != self.revision() {
            return Err(tr!("project-changed-retry"));
        }
        let name = def.name.clone();
        let reused = self.types(program).get(id) == Some(&def);

        // The new type is in the project only after this edit commits. The locals are therefore
        // checked against a copy of the table that already has it.
        let mut table = (*self.types(program)).clone();
        table.insert(id, def.clone());
        let mut changes = self.type_changes(program, &[super::types::TypeEdit::Set(id, def)])?;

        for (variable, selector, ty) in locals {
            if let Some(missing) = missing_type(&table, ty) {
                return Err(missing);
            }
            changes.extend(self.local_type_change(baseline, variable, selector, Some(ty))?);
        }
        let name = name.to_string();
        let action = if reused {
            Action::UseType { name }
        } else {
            Action::AdoptType { name }
        };
        self.commit_changes(expected_revision, action, changes)
    }
}

// Returns an error message if `ty` refers to a type that `table` lacks.
//
// Callers pass the project's type table, because an edit reaches the project before the
// recomposed program does.
fn missing_type(table: &kirin_core::types::TypeTable, ty: &TypeExpr) -> Option<String> {
    let mut ids = Vec::new();
    collect(ty, &mut ids);
    ids.into_iter()
        .find(|id| table.get(*id).is_none())
        .map(|_| tr!("type-deleted"))
}

fn collect(ty: &TypeExpr, out: &mut Vec<kirin_core::types::TypeId>) {
    match ty {
        TypeExpr::Named(id) => out.push(*id),
        TypeExpr::Pointer(inner) | TypeExpr::Array(inner, _) => collect(inner, out),
        TypeExpr::Function(signature) => {
            collect(&signature.ret, out);

            for param in &signature.params {
                collect(&param.ty, out);
            }
        }
        _ => {}
    }
}

/// Returns the IDs of the types that a signature or local type refers to.
pub fn named_types(ty: &TypeExpr) -> Vec<kirin_core::types::TypeId> {
    let mut ids = Vec::new();
    collect(ty, &mut ids);
    ids
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn declarations_follow_saved_signatures_and_cancellation() {
        let program = kirin_core::program::sample();
        let path = std::env::temp_dir().join(format!(
            "kirin-declarations-{}.kirin",
            crate::scratch::unique()
        ));
        let knowledge = Knowledge::load_at(&program, None, path.clone()).unwrap();
        let signature = Signature {
            ret: TypeExpr::Void,
            params: vec![],
            variadic: false,
        };
        let prototype = |signature| super::Prototype {
            signature: Some(signature),
            ..Default::default()
        };
        let saved = knowledge
            .edit_function(
                knowledge.revision(),
                &program,
                0x1000,
                None,
                prototype(Some(signature)),
                &[],
            )
            .unwrap();
        let request = DeclarationRequest::default();
        let declarations = request.run(&saved, &program).unwrap();
        assert_eq!(declarations.len(), 1);
        assert_eq!(declarations[&0x1000], "void main(void)");
        let cleared = saved
            .edit_function(
                saved.revision(),
                &program,
                0x1000,
                None,
                prototype(None),
                &[],
            )
            .unwrap();
        assert!(request.run(&cleared, &program).unwrap().is_empty());
        request.cancel();
        assert!(request.run(&saved, &program).is_none());
        let _ = std::fs::remove_file(path);
    }
}
