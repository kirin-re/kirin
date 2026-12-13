//! Prototypes that override how one call is decompiled.
//!
//! Ghidra calls this Override Signature, and Binary Ninja calls it Override Call Type. Indirect
//! calls and variadic calls need overrides, because their arguments can differ from call to call.
//! Each override is stored on its function under the address of the call instruction. Kirin sends
//! every override as a `callproto` directive with each annotated decompile of the function.

use super::*;
use kirin_core::types::Signature;
use serde::{Deserialize, Serialize};

const PREFIX: &str = "annotation.call-signature.";

#[derive(Serialize, Deserialize)]
struct Record {
    version: u32,
    signature: Signature,
}

impl Knowledge {
    /// Returns the call signature overrides in `function` with the address of each call
    /// instruction.
    pub fn call_signatures(&self, function: &Location) -> Vec<(u64, Signature)> {
        let mut types: Vec<(u64, Signature)> = self
            .project
            .assertions()
            .filter(|(key, _)| key.location == *function && key.property.starts_with(PREFIX))
            .filter_map(|(key, assertion)| {
                let address = u64::from_str_radix(&key.property[PREFIX.len()..], 16).ok()?;
                let record: Record = serde_json::from_str(&assertion.value).ok()?;
                (record.version == 1).then_some((address, record.signature))
            })
            .collect();
        types.sort_unstable_by_key(|(address, _)| *address);
        types
    }

    /// Returns the call signature override for the call at `address` in `function`.
    pub fn call_signature(&self, function: &Location, address: u64) -> Option<Signature> {
        self.call_signatures(function)
            .into_iter()
            .find(|(at, _)| *at == address)
            .map(|(_, signature)| signature)
    }

    /// Sets the signature used to decompile the call at `address` in `function`.
    ///
    /// With `None`, the override is removed so that the decompiler infers the call again. The
    /// edit is a single undo step.
    ///
    /// # Errors
    ///
    /// Returns a message if no function starts at `function`, the revision is stale, or
    /// the commit fails.
    pub fn edit_call_signature(
        &self,
        expected_revision: u64,
        program: &Program,
        function: u64,
        address: u64,
        signature: Option<&Signature>,
    ) -> Result<Self, String> {
        if program.functions.starting_at(function).is_none() {
            return Err(tr!("decompiled-function-changed"));
        }
        let key = AssertionKey {
            location: program.location(function),
            property: format!("{PREFIX}{address:x}"),
        };
        let before = self.project.assertion(&key).cloned();
        let after = signature
            .map(|signature| {
                serde_json::to_string(&Record {
                    version: 1,
                    signature: signature.clone(),
                })
                .map(|value| Assertion {
                    value,
                    origin: Origin::User,
                })
            })
            .transpose()
            .map_err(|e| e.to_string())?;
        if before == after {
            return Ok(self.clone());
        }
        let action = if signature.is_some() {
            Action::OverrideCallSignature
        } else {
            Action::RemoveCallSignature
        };
        self.commit_changes(
            expected_revision,
            action,
            vec![Change { key, before, after }],
        )
    }

    /// Stages a call-site prototype override into `batch` (RFC 0014).
    pub fn batch_call_signature(
        &self,
        batch: &mut Batch,
        program: &Program,
        function: u64,
        address: u64,
        signature: Option<&Signature>,
    ) -> Result<(), String> {
        let edits = self.function_edits_with_batch(program, batch)?;
        let exists = match edits.get(&function) {
            Some(edit) => !edit.deleted,
            None => program.functions.starting_at(function).is_some(),
        };
        if !exists {
            return Err(tr!("decompiled-function-changed"));
        }
        let key = AssertionKey {
            location: program.location(function),
            property: format!("{PREFIX}{address:x}"),
        };
        let before = self.project.assertion(&key).cloned();
        let after = signature
            .map(|signature| {
                serde_json::to_string(&Record {
                    version: 1,
                    signature: signature.clone(),
                })
                .map(|value| Assertion {
                    value,
                    origin: Origin::User,
                })
            })
            .transpose()
            .map_err(|e| e.to_string())?;
        batch.apply_changes(self, vec![Change { key, before, after }])?;
        if let Some(sig) = signature {
            let expr = kirin_core::types::TypeExpr::Function(Box::new(sig.clone()));
            for id in super::signatures::named_types(&expr) {
                batch.record_referenced_type(self, program, id);
            }
        }
        Ok(())
    }
}
