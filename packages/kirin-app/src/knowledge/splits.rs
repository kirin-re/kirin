//! Splits of merged decompiler variables.
//!
//! The user can split a value out of a merged decompiler variable. This is Ghidra's Split Out As
//! New Variable feature.
//!
//! A split is one value. It is stored as a `kirin_core::decompiler::Split`, which contains the
//! engine data-flow hash of the value and the address where that hash is anchored. The project
//! stores the splits of each function, and Kirin sends them with every decompile of that function,
//! including the unannotated baseline. A split-out variable is then an ordinary local. Local names,
//! types, and comments are matched to it by evidence in the baseline, the same way as for any other
//! local.

use super::*;
use kirin_core::decompiler::{DecompilerOutput, Split, Variable};
use serde::{Deserialize, Serialize};

const PREFIX: &str = "annotation.local-split.";

/// Property prefixes of the local records that may need to move to other variables after a split.
const LOCAL_RECORDS: [&str; 3] = [
    "annotation.local-name.",
    "annotation.local-type.",
    "annotation.local-comment.",
];

#[derive(Serialize, Deserialize)]
struct Record {
    version: u32,
    engine: String,
    split: Split,
}

impl Knowledge {
    /// Returns the splits saved for `function`. They are sorted and contain no duplicates.
    ///
    /// Records written by another version are skipped.
    pub fn local_splits(&self, function: &Location) -> Vec<Split> {
        let mut splits: Vec<Split> = self
            .project
            .assertions()
            .filter(|(key, _)| key.location == *function && key.property.starts_with(PREFIX))
            .filter_map(|(_, assertion)| serde_json::from_str::<Record>(&assertion.value).ok())
            .filter(|record| record.version == 1)
            .map(|record| record.split)
            .collect();
        splits.sort_unstable();
        splits.dedup();
        splits
    }

    /// Saves `split` for the function of `before` and moves the local records of the function over
    /// to `after`.
    ///
    /// `before` is the baseline where the split was found, and `after` is the baseline with the
    /// split applied. Because a split can renumber other locals, the local names, types, and
    /// comments of the function are moved over to `after`. `at` is the address where the split
    /// token appears. Records without an identity match in `after` are moved to the part of their
    /// variable that does not use `at`. The whole edit is a single undo step.
    ///
    /// # Errors
    ///
    /// Returns a message in these cases:
    ///
    /// - The baselines belong to a stale or different function.
    /// - The value is already split.
    /// - The revision is stale.
    /// - The commit fails.
    pub fn split_local(
        &self,
        expected_revision: u64,
        program: &Program,
        before: &DecompilerOutput,
        after: &DecompilerOutput,
        split: Split,
        at: u64,
    ) -> Result<Self, String> {
        let function = &before.function;
        if *function != after.function
            || function.image != program.image
            || function.address_space != program.address_space
            || before.revision != program.revision
            || program
                .functions
                .starting_at(function.virtual_address)
                .is_none()
        {
            return Err("The variable belongs to a stale or different function".into());
        }
        let key = AssertionKey {
            location: function.clone(),
            property: format!("{PREFIX}{:x}.{:x}", split.address, split.hash),
        };
        if self.project.assertion(&key).is_some() {
            return Err("This value is already split from its variable".into());
        }
        let record = Record {
            version: 1,
            engine: kirin_analysis::ENGINE.into(),
            split,
        };
        let mut changes = vec![Change {
            key,
            before: None,
            after: Some(Assertion {
                value: serde_json::to_string(&record).map_err(|e| e.to_string())?,
                origin: Origin::User,
            }),
        }];
        changes.extend(self.carry_locals(before, after, at)?);
        self.commit_changes(expected_revision, "Split variable".into(), changes)
    }

    // Returns the changes that move the local records of the function from `before` to `after`.
    //
    // A record is left in place in these cases:
    //
    // - Its engine version differs.
    // - Its evidence already matches exactly one variable in `after`.
    // - Its evidence matched no single variable in `before`.
    // - It has no single target, or its new key clashes with another key.
    //
    // Otherwise the record is moved to the variable of `after` that has the same identity apart
    // from the printed name. If no variable has that identity, the record is moved to the part of
    // its variable that does not use `at` and shares the most instructions with it.
    fn carry_locals(
        &self,
        before: &DecompilerOutput,
        after: &DecompilerOutput,
        at: u64,
    ) -> Result<Vec<Change>, String> {
        let unnamed = |variable: &Variable| {
            let mut evidence = locals::evidence(variable);
            evidence.name.clear();
            evidence
        };
        let unique = |result: &DecompilerOutput, wanted: &Variable| {
            let mut found = result
                .variables
                .iter()
                .enumerate()
                .filter(|(_, v)| locals::evidence(v) == *wanted);
            match (found.next(), found.next()) {
                (Some((index, _)), None) => Some(index),
                _ => None,
            }
        };
        let fields = crate::decompile::fields::local_fields(after)?;
        let selector = |index: usize| {
            let mut selectors = fields
                .iter()
                .filter(|f| f.variable == index)
                .map(|f| &f.selector);
            let first = selectors.next()?;
            selectors.all(|s| s == first).then(|| first.clone())
        };
        let target = |old: &Variable| -> Option<usize> {
            let identity = unnamed(old);
            let same: Vec<usize> = (0..after.variables.len())
                .filter(|&i| unnamed(&after.variables[i]) == identity)
                .collect();
            if let [index] = same[..] {
                return Some(index);
            }

            // Picks the other part of the split variable. That part has the same kind and size as
            // `old`, does not use `at`, and shares the most instructions with `old`. The merge pass
            // may join that part with the values of a neighbour, so its instructions need not be a
            // subset of the instructions of `old`.
            let shared = |i: usize| {
                let v = &after.variables[i];
                if v.kind != old.kind || v.size != old.size || v.addresses.contains(&at) {
                    return 0;
                }
                v.addresses
                    .iter()
                    .filter(|a| old.addresses.contains(a))
                    .count()
            };
            let best = (0..after.variables.len()).map(shared).max().unwrap_or(0);
            let mut parts = (0..after.variables.len()).filter(|&i| best > 0 && shared(i) == best);

            match (parts.next(), parts.next()) {
                (Some(index), None) => Some(index),
                _ => None,
            }
        };
        let mut current = Vec::new();
        let mut moved = Vec::new();

        for (key, assertion) in self.project.assertions() {
            if key.location != before.function {
                continue;
            }
            let Some(prefix) = LOCAL_RECORDS.iter().find(|p| key.property.starts_with(**p)) else {
                continue;
            };
            let Ok(mut value) = serde_json::from_str::<serde_json::Value>(&assertion.value) else {
                continue;
            };
            let Some(evidence) = value
                .get("evidence")
                .and_then(|e| serde_json::from_value::<Variable>(e.clone()).ok())
                .map(|e| locals::evidence(&e))
            else {
                continue;
            };
            current.push(key.clone());
            let engine = value.get("engine").and_then(|e| e.as_str());
            if engine != Some(kirin_analysis::ENGINE)
                || unique(after, &evidence).is_some()
                || unique(before, &evidence).is_none()
            {
                moved.push((key.clone(), key.clone(), assertion.clone()));
                continue;
            }
            let Some((index, selector)) = target(&evidence).and_then(|i| Some((i, selector(i)?)))
            else {
                moved.push((key.clone(), key.clone(), assertion.clone()));
                continue;
            };
            value["selector"] = selector.clone().into();
            value["evidence"] = serde_json::to_value(locals::evidence(&after.variables[index]))
                .map_err(|e| e.to_string())?;
            let new_key = AssertionKey {
                location: key.location.clone(),
                property: format!("{prefix}{selector}"),
            };
            let new = Assertion {
                value: serde_json::to_string(&value).map_err(|e| e.to_string())?,
                origin: assertion.origin.clone(),
            };
            moved.push((key.clone(), new_key, new));
        }

        // Records whose new keys collide are left under their old keys.
        let mut desired: std::collections::BTreeMap<AssertionKey, Assertion> = Default::default();
        let mut clashes = std::collections::BTreeSet::new();

        for (_, new_key, assertion) in &moved {
            if desired.insert(new_key.clone(), assertion.clone()).is_some() {
                clashes.insert(new_key.clone());
            }
        }
        if !clashes.is_empty() {
            desired.clear();

            for (old_key, new_key, assertion) in &moved {
                if clashes.contains(new_key) {
                    let kept = self.project.assertion(old_key).cloned().expect("listed");
                    desired.insert(old_key.clone(), kept);
                } else {
                    desired.insert(new_key.clone(), assertion.clone());
                }
            }
        }
        let mut keys: std::collections::BTreeSet<AssertionKey> = current.into_iter().collect();
        keys.extend(desired.keys().cloned());
        Ok(keys
            .into_iter()
            .filter_map(|key| {
                let before = self.project.assertion(&key).cloned();
                let after = desired.get(&key).cloned();
                (before != after).then_some(Change { key, before, after })
            })
            .collect())
    }
}
