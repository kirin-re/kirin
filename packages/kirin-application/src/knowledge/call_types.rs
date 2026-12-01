//! Call types: the prototype one call is decompiled with (Binary Ninja's
//! "Override Call Type", Ghidra's "Override Signature"), for an indirect
//! call or a variadic one whose arguments differ from call to call. Kept
//! per function, by the call instruction, and sent as `callproto`
//! directives with every annotated decompile of the function.
use super::*;
use kirin_domain::types::Signature;
use serde::{Deserialize, Serialize};

const PREFIX: &str = "annotation.call-type.";

#[derive(Serialize, Deserialize)]
struct Record {
    version: u32,
    signature: Signature,
}

impl Knowledge {
    /// The call types of the function at `function`, by call instruction.
    pub fn call_types(&self, function: &Location) -> Vec<(u64, Signature)> {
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

    /// The call type of the call at `address` in the function at `function`.
    pub fn call_type(&self, function: &Location, address: u64) -> Option<Signature> {
        self.call_types(function)
            .into_iter()
            .find(|(at, _)| *at == address)
            .map(|(_, signature)| signature)
    }

    /// Decompile the call at `address` in the function at `function` with
    /// `signature`, or with `None` as the decompiler reads it. One undo step.
    pub fn edit_call_type(
        &self,
        expected_revision: u64,
        program: &Program,
        function: u64,
        address: u64,
        signature: Option<&Signature>,
    ) -> Result<Self, String> {
        if program.functions.starting_at(function).is_none() {
            return Err("The call belongs to a stale or different function".into());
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
        let label = if signature.is_some() {
            "Override call type"
        } else {
            "Clear call type override"
        };
        self.commit_changes(
            expected_revision,
            label.into(),
            vec![Change { key, before, after }],
        )
    }
}
