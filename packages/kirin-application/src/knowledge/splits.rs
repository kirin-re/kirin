//! Values split out of merged decompiler variables (Ghidra's "Split Out As
//! New Variable"). A split is the engine's data-flow anchor of one value
//! (`kirin_model::decompiler::Split`), kept per function. Every decompile
//! of the function sends its splits, the unannotated baseline included, so a
//! variable split out is a local like any other: names, types and comments
//! find it by evidence in the baseline.
use super::*;
use kirin_model::decompiler::{DecompilerOutput, Split, Variable};
use serde::{Deserialize, Serialize};

const PREFIX: &str = "annotation.local-split.";
/// The records bound to a local by its evidence, which a split carries over.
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
    /// The splits saved for the function at `function`, in a stable order.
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

    /// Save `split` for the function of `before`, the baseline it was found
    /// in, and carry the function's local names, types and comments over to
    /// `after`, the baseline with the split: a split can renumber other
    /// locals, and the split variable keeps its records on the part that
    /// does not hold `at`, the instruction of the token the user split. One
    /// undo step.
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
            engine: kirin_analysis::TESTED_VERSION.into(),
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

    /// The changes that rebind the function's local records from `before`
    /// to `after`. A record that resolves in `after` already stays; one that
    /// resolved in `before` moves to the variable of `after` with the same
    /// identity apart from its printed name, else to the part of its
    /// variable that does not hold `at` and shares the most instructions
    /// with it. Records that would land on one
    /// variable, or on none, stay as they are.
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
            // The split variable's other part: of its kind and size, without
            // `at`, sharing the most instructions with it. The merge pass may
            // join that part to a neighbour's values, so it need not be a
            // subset of the variable's.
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
            if engine != Some(kirin_analysis::TESTED_VERSION)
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
        // Two records of one kind landing on one key both stay where they were.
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
