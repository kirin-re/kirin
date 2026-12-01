//! How constants print in a function's decompiled code (Binary Ninja's
//! "Display As"): a format, or an enumeration whose member names spell the
//! value. Kept per function, by the instruction that reads the constant and
//! its value, and sent with every annotated decompile of the function.
use super::*;
use kirin_domain::decompiler::{Constant, DisplayAs};
use serde::{Deserialize, Serialize};

const PREFIX: &str = "annotation.display-as.";

#[derive(Serialize, Deserialize)]
struct Record {
    version: u32,
    constant: Constant,
    display: DisplayAs,
}

impl Knowledge {
    /// How the constants of the function at `function` print, in a stable
    /// order.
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

    /// Print `constant` in the function at `function` as `display`, or with
    /// `None` as the decompiler chooses. One undo step.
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
