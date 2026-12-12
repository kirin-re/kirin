//! Addresses where the user started disassembly.
//!
//! An analysis seed is an address where the user started disassembly.
//!
//! Automatic analysis starts decoding at a seed the same way it does at an entry point. The seed is
//! user knowledge. The code, functions, and calls found from it are derived and rebuilt with the
//! analysis.

use super::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

const KIND: &str = "analysis.seed";

#[derive(Default, Serialize, Deserialize)]
struct Seed {
    // Instruction set that the user chose ("arm" or "thumb"). If it is `None`, analysis chooses.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    isa: Option<String>,
}

impl Knowledge {
    /// Returns the seeds of `program`, each with its chosen instruction set.
    ///
    /// The instruction set is `None` when the user did not choose one.
    ///
    /// # Errors
    ///
    /// Returns a message if a stored seed cannot be parsed.
    pub fn seeds(&self, program: &Program) -> Result<&BTreeMap<u64, Option<String>>, String> {
        static NONE: BTreeMap<u64, Option<String>> = BTreeMap::new();
        let seeds = self.index.seeds.get_or_init(|| {
            self.grouped(|property| property == KIND)
                .into_iter()
                .map(|(scope, entries)| {
                    let seeds = entries
                        .into_iter()
                        .map(|(key, assertion)| {
                            let seed: Seed = serde_json::from_str(&assertion.value)
                                .map_err(|_| "Invalid project seed")?;
                            Ok((key.location.virtual_address, seed.isa))
                        })
                        .collect();
                    (scope, seeds)
                })
                .collect()
        });
        Ok(scoped(seeds, program)?.unwrap_or(&NONE))
    }

    /// Adds a seed at `address` so that automatic analysis starts there. The edit is one undo step.
    ///
    /// `isa` may be `arm` or `thumb` to choose the instruction set.
    ///
    /// # Errors
    ///
    /// Returns a message in these cases:
    ///
    /// - The revision is stale.
    /// - `address` is not in executable memory.
    /// - `isa` is unknown.
    /// - The same seed already exists.
    /// - The commit fails.
    pub fn add_seed(
        &self,
        expected_revision: u64,
        program: &Program,
        address: u64,
        isa: Option<String>,
    ) -> Result<Self, String> {
        if expected_revision != self.revision() {
            return Err("Project changed; reload before disassembling".into());
        }
        if !program
            .regions
            .iter()
            .any(|r| r.executable && r.contains(address))
        {
            return Err("Disassembly needs an executable memory region".into());
        }
        if isa
            .as_deref()
            .is_some_and(|isa| !matches!(isa, "arm" | "thumb"))
        {
            return Err("Unknown instruction set".into());
        }
        let key = AssertionKey {
            location: program.location(address),
            property: KIND.into(),
        };
        let after = Some(Assertion {
            value: serde_json::to_string(&Seed { isa }).expect("seeds serialize"),
            origin: Origin::User,
        });
        let before = self.project.assertion(&key).cloned();
        if before == after {
            return Err("Disassembly already starts here".into());
        }
        self.commit_changes(
            expected_revision,
            "Disassemble".into(),
            vec![Change { key, before, after }],
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn seeds_are_undoable_assertions_in_executable_memory() {
        let program = kirin_core::program::sample();
        let path =
            std::env::temp_dir().join(format!("kirin-seeds-{}.kirin", crate::scratch::unique()));
        let empty = Knowledge::load_at(&program, None, path.clone()).unwrap();
        assert!(empty.add_seed(0, &program, 0x10, None).is_err(), "unmapped");
        assert!(
            empty
                .add_seed(0, &program, 0x1000, Some("mips".into()))
                .is_err()
        );

        let seeded = empty
            .add_seed(0, &program, 0x1000, Some("thumb".into()))
            .unwrap();

        assert_eq!(
            seeded.seeds(&program).unwrap(),
            &BTreeMap::from([(0x1000, Some("thumb".to_owned()))])
        );
        assert_eq!(seeded.undo_label(), Some("Disassemble"));
        assert!(
            seeded
                .add_seed(seeded.revision(), &program, 0x1000, Some("thumb".into()))
                .is_err(),
            "already a seed"
        );

        let undone = seeded.undo(seeded.revision()).unwrap();
        assert!(undone.seeds(&program).unwrap().is_empty());
        drop((empty, seeded, undone));
        let _ = std::fs::remove_file(path);
    }
}
