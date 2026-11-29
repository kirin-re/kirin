//! Analysis seeds: addresses the user disassembled at, which automatic
//! analysis grows from as it does from an entry point. The seed is the
//! user's fact; the code, functions and calls found from it are derived and
//! rebuilt with the analysis.
use super::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

const KIND: &str = "analysis.seed";

#[derive(Default, Serialize, Deserialize)]
struct Seed {
    /// "arm" or "thumb" when the user chose; absent, analysis decides.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    isa: Option<String>,
}

impl Knowledge {
    /// This program's seeds: address and chosen instruction set.
    pub fn seeds(&self, program: &Program) -> Result<BTreeMap<u64, Option<String>>, String> {
        let mut seeds = BTreeMap::new();
        for (key, assertion) in self.project.assertions() {
            if key.property != KIND
                || key.location.image != program.image
                || key.location.address_space != program.address_space
            {
                continue;
            }
            let seed: Seed =
                serde_json::from_str(&assertion.value).map_err(|_| "Invalid project seed")?;
            seeds.insert(key.location.virtual_address, seed.isa);
        }
        Ok(seeds)
    }

    /// Starts automatic analysis at `address`, as one undoable step.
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
        let program = kirin_domain::program::sample();
        let path = std::env::temp_dir().join(format!(
            "kirin-seeds-{}-{}.kirin",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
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
            [(0x1000, Some("thumb".to_owned()))].into()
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
