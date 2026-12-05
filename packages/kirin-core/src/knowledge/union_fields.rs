//! Union fields forced where a function reads a union (Ghidra's "Force
//! Union Field"). Each is the engine's data-flow anchor of the op and slot
//! that read the union (`kirin_model::decompiler::UnionField`), kept per
//! function and sent with every annotated decompile of it.
use super::*;
use kirin_model::decompiler::{UnionEdge, UnionField};
use serde::{Deserialize, Serialize};

const PREFIX: &str = "annotation.union-field.";

#[derive(Serialize, Deserialize)]
struct Record {
    version: u32,
    engine: String,
    field: UnionField,
}

impl Knowledge {
    /// The union fields forced in the function at `function`, in a stable
    /// order.
    pub fn union_fields(&self, function: &Location) -> Vec<UnionField> {
        let mut fields: Vec<UnionField> = self
            .project
            .assertions()
            .filter(|(key, _)| key.location == *function && key.property.starts_with(PREFIX))
            .filter_map(|(_, assertion)| serde_json::from_str::<Record>(&assertion.value).ok())
            .filter(|record| record.version == 1)
            .map(|record| record.field)
            .collect();
        fields.sort_unstable();
        fields
    }

    /// Force `field` at `edge` in the function at `function`, or with `None`
    /// let the decompiler choose again. One undo step.
    pub fn force_union_field(
        &self,
        expected_revision: u64,
        program: &Program,
        function: &Location,
        edge: &UnionEdge,
        field: Option<UnionField>,
    ) -> Result<Self, String> {
        if function.image != program.image
            || function.address_space != program.address_space
            || program
                .functions
                .starting_at(function.virtual_address)
                .is_none()
        {
            return Err("The union belongs to a stale or different function".into());
        }
        if field.as_ref().is_some_and(|field| !field.at(edge)) {
            return Err("The field is forced at another place".into());
        }
        let key = AssertionKey {
            location: function.clone(),
            property: format!("{PREFIX}{:x}.{:x}", edge.address, edge.hash),
        };
        let before = self.project.assertion(&key).cloned();
        let after = field
            .map(|field| {
                let record = Record {
                    version: 1,
                    engine: kirin_analysis::TESTED_VERSION.into(),
                    field,
                };
                serde_json::to_string(&record).map(|value| Assertion {
                    value,
                    origin: Origin::User,
                })
            })
            .transpose()
            .map_err(|e| e.to_string())?;
        if before == after {
            return Ok(self.clone());
        }
        let label = if after.is_some() {
            "Force union field"
        } else {
            "Clear forced union field"
        };
        self.commit_changes(
            expected_revision,
            label.into(),
            vec![Change { key, before, after }],
        )
    }
}
