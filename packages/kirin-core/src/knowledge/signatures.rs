//! Function signatures and local variable types: user knowledge the
//! decompiler applies as `prototype` and `type` directives. A local's type is
//! bound to the variable's evidence in the unannotated result, as its name
//! is, so it is never rebound by spelling alone.
use super::locals::evidence;
use super::*;
use kirin_model::{
    decompiler::{DecompilerOutput, Variable},
    types::{Signature, TypeExpr},
};
use serde::{Deserialize, Serialize};

const LOCAL_PREFIX: &str = "annotation.local-type.";
const SIGNATURE: &str = "annotation.signature";

/// Cancellable preparation of saved prototypes for listing headings.
#[derive(Clone, Default)]
pub struct DeclarationRequest {
    cancellation: kirin_analysis::Cancellation,
}
impl DeclarationRequest {
    pub fn cancel(&self) {
        self.cancellation.cancel();
    }
    /// Run on a worker. `None` means the request was cancelled.
    pub fn run(
        &self,
        knowledge: &Knowledge,
        program: &Program,
    ) -> Option<std::collections::BTreeMap<u64, String>> {
        knowledge.signature_declarations(program, &self.cancellation)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalType {
    version: u32,
    engine: String,
    pub selector: String,
    pub ty: TypeExpr,
    pub evidence: Variable,
}

/// What one decompiler declaration edit changes; see
/// [`Knowledge::edit_declaration`].
#[derive(Default)]
pub struct DeclarationParts<'a> {
    pub function_name: Option<&'a str>,
    pub signature: Option<&'a Signature>,
    /// A local's variable, selector and new type.
    pub retype: Option<(&'a Variable, &'a str, &'a TypeExpr)>,
    /// Variables, selectors and new names.
    pub renames: Vec<(&'a Variable, &'a str, &'a str)>,
}

impl Knowledge {
    /// Saved prototypes spelled for listing headings. Run on a worker: types
    /// and signatures may be large. `None` means the request was cancelled.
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
                    kirin_model::types::Spelling::C,
                ),
            );
        }
        (!cancellation.is_cancelled()).then_some(declarations)
    }

    /// The saved signature of the function at `function`.
    pub fn signature(&self, function: &Location) -> Option<Signature> {
        let key = AssertionKey {
            location: function.clone(),
            property: SIGNATURE.into(),
        };
        serde_json::from_str(&self.project.assertion(&key)?.value).ok()
    }

    /// Every saved signature of `program`, by function start.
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

    /// Save (or with `None`, clear) the function's signature.
    pub fn edit_signature(
        &self,
        expected_revision: u64,
        program: &Program,
        function: u64,
        signature: Option<&Signature>,
    ) -> Result<Self, String> {
        let changes = self.signature_change(program, function, signature)?;
        let label = if signature.is_some() {
            "Edit signature"
        } else {
            "Clear signature"
        };
        self.commit_changes(expected_revision, label.into(), changes)
    }

    fn signature_change(
        &self,
        program: &Program,
        function: u64,
        signature: Option<&Signature>,
    ) -> Result<Vec<Change>, String> {
        if !program.functions.starting_at(function).is_some() {
            return Err("No function starts here".into());
        }
        if let Some(signature) = signature {
            let ty = TypeExpr::Function(Box::new(signature.clone()));
            if let Some(missing) = missing_type(&self.types(program), &ty) {
                return Err(missing);
            }
            if signature
                .params
                .iter()
                .any(|p| !p.name.is_empty() && !kirin_model::types::identifier(&p.name))
            {
                return Err("Parameter names must be C identifiers".into());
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

    /// Save a declaration edited in the decompiler as one undoable step:
    /// any of the function's label and signature, a local's type, and local
    /// names. `baseline` must be the unannotated result the variables and
    /// selectors come from.
    pub fn edit_declaration(
        &self,
        expected_revision: u64,
        program: &Program,
        baseline: &DecompilerOutput,
        parts: &DeclarationParts<'_>,
    ) -> Result<Self, String> {
        let function = baseline.function.virtual_address;
        let mut changes = Vec::new();
        if let Some(name) = parts.function_name {
            changes.extend(self.annotation_change(
                program,
                baseline.function.clone(),
                super::Property::Name,
                name.into(),
            )?);
        }
        if let Some(signature) = parts.signature {
            changes.extend(self.signature_change(program, function, Some(signature))?);
        }
        if let Some((variable, selector, ty)) = parts.retype {
            if let Some(missing) = missing_type(&self.types(program), ty) {
                return Err(missing);
            }
            changes.extend(self.local_type_change(baseline, variable, selector, Some(ty))?);
        }
        for (variable, selector, name) in &parts.renames {
            changes.extend(self.local_name_change(program, baseline, variable, selector, name)?);
        }
        let label = match parts {
            DeclarationParts {
                function_name: Some(_),
                ..
            }
            | DeclarationParts {
                signature: Some(_), ..
            } => "Edit prototype",
            DeclarationParts {
                retype: Some(_),
                renames,
                ..
            } if !renames.is_empty() => "Edit local declaration",
            DeclarationParts {
                retype: Some(_), ..
            } => "Change local variable type",
            _ => "Rename local variable",
        };
        self.commit_changes(expected_revision, label.into(), changes)
    }

    /// The saved type of `variable`, a variable of an unannotated result.
    pub fn local_type(&self, function: &Location, variable: &Variable) -> Option<LocalType> {
        let wanted = evidence(variable);
        self.local_types(function)
            .into_iter()
            .find(|record| record.evidence == wanted)
    }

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

    /// Saved local types that identify exactly one variable of `baseline`,
    /// and those that need reconciliation.
    pub fn resolve_local_types(
        &self,
        baseline: &DecompilerOutput,
    ) -> (Vec<LocalType>, Vec<LocalType>) {
        self.local_types(&baseline.function)
            .into_iter()
            .partition(|record| {
                record.engine == kirin_analysis::TESTED_VERSION
                    && baseline
                        .variables
                        .iter()
                        .filter(|v| evidence(v) == record.evidence)
                        .count()
                        == 1
            })
    }

    /// Save (or with `None`, clear) a local's type. `baseline` must be the
    /// unannotated result that printed `selector` for `variable`.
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
            return Err("Local type belongs to a different function".into());
        }
        if !kirin_model::types::identifier(selector) {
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
                "Change local variable type".into()
            } else {
                "Clear local variable type".into()
            },
            changes,
        )
    }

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
            return Err("Local variable is absent or ambiguous in this result".into());
        }
        // Keep the key of an existing record for this variable.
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
                    engine: kirin_analysis::TESTED_VERSION.into(),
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

    /// Add `def` as type `id` and give each listed local of `baseline` its
    /// type, as one undoable step.
    pub fn adopt_type(
        &self,
        expected_revision: u64,
        program: &Program,
        baseline: &DecompilerOutput,
        id: kirin_model::types::TypeId,
        def: kirin_model::types::TypeDef,
        locals: &[(Variable, String, TypeExpr)],
    ) -> Result<Self, String> {
        if expected_revision != self.revision() {
            return Err("Project changed; reload before adopting".into());
        }
        let name = def.name.clone();
        let reused = self.types(program).get(id) == Some(&def);
        // The locals name a type that exists only once this commits.
        let mut table = self.types(program);
        table.insert(id, def.clone());
        let mut changes = self.type_changes(program, &[super::types::TypeEdit::Set(id, def)])?;
        for (variable, selector, ty) in locals {
            if let Some(missing) = missing_type(&table, ty) {
                return Err(missing);
            }
            changes.extend(self.local_type_change(baseline, variable, selector, Some(ty))?);
        }
        let label = if reused {
            format!("Use type {name}")
        } else {
            format!("Adopt type {name}")
        };
        self.commit_changes(expected_revision, label, changes)
    }
}

/// The message for a type expression naming a type the program lacks.
/// Checked against the project's table: an edit reaches the project
/// before the recomposed program does.
fn missing_type(table: &kirin_model::types::TypeTable, ty: &TypeExpr) -> Option<String> {
    let mut ids = Vec::new();
    collect(ty, &mut ids);
    ids.into_iter()
        .find(|id| table.get(*id).is_none())
        .map(|id| format!("Type #{} no longer exists", id.0))
}
fn collect(ty: &TypeExpr, out: &mut Vec<kirin_model::types::TypeId>) {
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
/// Types a signature or local type names, for declarations.
pub fn named_types(ty: &TypeExpr) -> Vec<kirin_model::types::TypeId> {
    let mut ids = Vec::new();
    collect(ty, &mut ids);
    ids
}

#[cfg(test)]
mod declaration_tests {
    use super::*;

    #[test]
    fn declarations_follow_saved_signatures_and_cancellation() {
        let program = kirin_model::program::sample();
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
        let saved = knowledge
            .edit_signature(knowledge.revision(), &program, 0x1000, Some(&signature))
            .unwrap();
        let request = DeclarationRequest::default();
        let declarations = request.run(&saved, &program).unwrap();
        assert_eq!(declarations.len(), 1);
        assert_eq!(declarations[&0x1000], "void main(void)");
        let cleared = saved
            .edit_signature(saved.revision(), &program, 0x1000, None)
            .unwrap();
        assert!(request.run(&cleared, &program).unwrap().is_empty());
        request.cancel();
        assert!(request.run(&saved, &program).is_none());
        let _ = std::fs::remove_file(path);
    }
}
