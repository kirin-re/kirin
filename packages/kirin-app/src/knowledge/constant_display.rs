//! Display of constants in decompiled code.
//!
//! The user can choose how a constant is printed in the decompiled code of a function.
//!
//! This is the Binary Ninja Display As feature. A constant is printed in a chosen number format, or
//! as the enumeration members that make up its value. Each choice is stored on its function. It is
//! keyed by the address of the instruction that reads the constant and by the value that it reads.
//! Kirin sends the choices with each annotated decompile of the function.

use super::*;
use kirin_core::decompiler::{Constant, DisplayAs};
use serde::{Deserialize, Serialize};

const PREFIX: &str = "annotation.display-as.";

#[derive(Serialize, Deserialize)]
struct Record {
    version: u32,
    constant: Constant,
    display: DisplayAs,
}

impl Knowledge {
    /// Returns the display choices for constants in `function` sorted by constant.
    pub fn constant_displays(&self, function: &Location) -> Vec<(Constant, DisplayAs)> {
        let mut displays: Vec<(Constant, DisplayAs)> = self
            .project
            .assertions()
            .filter(|(key, _)| key.location == *function && key.property.starts_with(PREFIX))
            .filter_map(|(_, assertion)| serde_json::from_str::<Record>(&assertion.value).ok())
            .filter(|record| record.version == 1)
            .map(|record| (record.constant, record.display))
            .collect();
        displays.sort_unstable_by_key(|(constant, _)| *constant);
        displays
    }

    /// Sets how `constant` is printed in `function`.
    ///
    /// With `None`, the decompiler chooses the format again. The edit is a single undo step.
    ///
    /// # Errors
    ///
    /// Returns a message if `function` is not a function of `program`, the revision is stale, or
    /// the commit fails.
    pub fn display_constant(
        &self,
        expected_revision: u64,
        program: &Program,
        function: &Location,
        constant: Constant,
        display: Option<DisplayAs>,
    ) -> Result<Self, String> {
        if function.image != program.image
            || function.address_space != program.address_space
            || program
                .functions
                .starting_at(function.virtual_address)
                .is_none()
        {
            return Err("The constant belongs to a stale or different function".into());
        }
        let key = AssertionKey {
            location: function.clone(),
            property: format!("{PREFIX}{:x}.{:x}", constant.address, constant.value),
        };
        let before = self.project.assertion(&key).cloned();
        let after = display
            .map(|display| {
                let record = Record {
                    version: 1,
                    constant,
                    display,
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
        self.commit_changes(
            expected_revision,
            "Display constant as".into(),
            vec![Change { key, before, after }],
        )
    }
}
