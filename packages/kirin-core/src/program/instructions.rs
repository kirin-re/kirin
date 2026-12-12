//! Sorted instruction list of a program.
//!
//! [`Instructions`] is the sorted list of a program's instructions.
//!
//! Program snapshots share one list. The list is copied before the first change, so that the other
//! snapshots still see their own instructions.

use super::Instruction;
use crate::program::ReferenceKind;
use serde::{Deserialize, Serialize};
use std::{
    collections::TryReserveError,
    ops::{Deref, DerefMut, Range},
    sync::{Arc, OnceLock},
};

/// Sorted instruction list that can be shared between snapshots. It is copied before the first
/// mutation.
///
/// Facts derived from all instructions are cached with the list. They are dropped on a mutation.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Instructions {
    list: Arc<Vec<Instruction>>,
    /// Indices of the instructions that do not start where the previous instruction ends.
    #[serde(skip)]
    breaks: OnceLock<Arc<Vec<usize>>>,
    /// Sorted, distinct targets of branches.
    #[serde(skip)]
    branch_targets: OnceLock<Arc<Vec<u64>>>,
}

impl Instructions {
    /// Computes the cached contiguity breaks ahead of time, so that they are ready before the
    /// snapshot is published to the UI.
    pub fn prepare_coverage(&self) {
        self.breaks();
    }

    fn breaks(&self) -> &Arc<Vec<usize>> {
        self.breaks.get_or_init(|| {
            Arc::new(
                self.windows(2)
                    .enumerate()
                    .filter_map(|(index, pair)| {
                        let end = pair[0].address.saturating_add(pair[0].bytes.len() as u64);
                        (end != pair[1].address).then_some(index + 1)
                    })
                    .collect(),
            )
        })
    }

    /// Returns `true` if a branch or conditional branch targets `address`.
    pub fn is_branch_target(&self, address: u64) -> bool {
        self.branch_targets().binary_search(&address).is_ok()
    }

    /// Returns the sorted, distinct targets of branches and conditional branches.
    ///
    /// The first call scans every instruction. Clones made after that call share the result.
    pub fn branch_targets(&self) -> &[u64] {
        self.branch_targets.get_or_init(|| {
            let mut targets: Vec<u64> = self
                .iter()
                .filter(|instruction| {
                    matches!(
                        instruction.reference_kind,
                        ReferenceKind::Branch | ReferenceKind::ConditionalBranch
                    )
                })
                .filter_map(|instruction| instruction.target)
                .collect();
            targets.sort_unstable();
            targets.dedup();
            Arc::new(targets)
        })
    }

    /// Returns `true` if the sorted instructions cover the half-open `range` exactly.
    ///
    /// Both ends must be instruction boundaries. The instructions inside `range` must have no
    /// gap or overlap between them. An empty range is covered, and a reversed range is not.
    pub fn covers(&self, range: Range<u64>) -> bool {
        if range.start >= range.end {
            return range.start == range.end;
        }
        let first = self.partition_point(|instruction| instruction.address < range.start);
        let after = self.partition_point(|instruction| instruction.address < range.end);

        if first == after || self[first].address != range.start {
            return false;
        }
        let last = &self[after - 1];

        if last.address.saturating_add(last.bytes.len() as u64) != range.end {
            return false;
        }
        let breaks = self.breaks();
        let next = breaks.partition_point(|index| *index <= first);

        breaks.get(next).is_none_or(|index| *index >= after)
    }

    /// Replaces the instructions in each range of `replacements` with the instructions given
    /// for it. The list is rebuilt in a single pass.
    ///
    /// The ranges must be sorted and disjoint. The instructions of each range must be sorted
    /// and lie inside its range.
    ///
    /// If a snapshot still shares the list, its instructions are cloned into the new list.
    ///
    /// # Errors
    ///
    /// Returns the allocation error if the new list cannot be reserved. The list is then
    /// unchanged.
    pub fn replace_ranges(
        &mut self,
        replacements: Vec<(Range<u64>, Vec<Instruction>)>,
    ) -> Result<(), TryReserveError> {
        let removed: usize = replacements
            .iter()
            .map(|(range, _)| {
                self.partition_point(|i| i.address < range.end)
                    - self.partition_point(|i| i.address < range.start)
            })
            .sum();
        let added: usize = replacements.iter().map(|(_, new)| new.len()).sum();
        let mut merged = Vec::new();
        merged.try_reserve_exact(self.len() - removed + added)?;

        // The instructions of an unshared list are moved without copying. A shared list is cloned
        // so that the other snapshots that share it still see their instructions.
        let old: Box<dyn Iterator<Item = Instruction>> =
            match Arc::try_unwrap(std::mem::take(&mut self.list)) {
                Ok(owned) => Box::new(owned.into_iter()),
                Err(shared) => Box::new((0..shared.len()).map(move |index| shared[index].clone())),
            };
        let mut old = old.peekable();
        for (range, new) in replacements {
            while let Some(instruction) = old.next_if(|i| i.address < range.start) {
                merged.push(instruction);
            }
            while old.next_if(|i| i.address < range.end).is_some() {}
            merged.extend(new);
        }
        merged.extend(old);
        *self = merged.into();
        Ok(())
    }
}

impl Deref for Instructions {
    type Target = Vec<Instruction>;
    fn deref(&self) -> &Self::Target {
        &self.list
    }
}

impl DerefMut for Instructions {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.breaks.take();
        self.branch_targets.take();
        Arc::make_mut(&mut self.list)
    }
}

impl From<Vec<Instruction>> for Instructions {
    fn from(value: Vec<Instruction>) -> Self {
        Self {
            list: Arc::new(value),
            breaks: OnceLock::new(),
            branch_targets: OnceLock::new(),
        }
    }
}

impl FromIterator<Instruction> for Instructions {
    fn from_iter<T: IntoIterator<Item = Instruction>>(iter: T) -> Self {
        Vec::from_iter(iter).into()
    }
}

impl<'a> IntoIterator for &'a Instructions {
    type Item = &'a Instruction;
    type IntoIter = std::slice::Iter<'a, Instruction>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl<'a> IntoIterator for &'a mut Instructions {
    type Item = &'a mut Instruction;
    type IntoIter = std::slice::IterMut<'a, Instruction>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter_mut()
    }
}

impl IntoIterator for Instructions {
    type Item = Instruction;
    type IntoIter = std::vec::IntoIter<Instruction>;
    fn into_iter(self) -> Self::IntoIter {
        Arc::unwrap_or_clone(self.list).into_iter()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshots_share_storage_until_an_edit_and_keep_the_wire_format() {
        let original = super::super::sample();
        let mut edited = original.clone();
        assert_eq!(original.instructions.as_ptr(), edited.instructions.as_ptr());
        let old_mnemonic = original.instructions[0].mnemonic.clone();
        edited.instructions[0].mnemonic = "changed".into();
        assert_ne!(original.instructions.as_ptr(), edited.instructions.as_ptr());
        assert_eq!(original.instructions[0].mnemonic, old_mnemonic);
        assert_eq!(edited.instructions[0].mnemonic.as_ref(), "changed");
        let encoded = serde_json::to_vec(&original.instructions).unwrap();
        assert_eq!(
            encoded,
            serde_json::to_vec(original.instructions.as_slice()).unwrap()
        );
        let decoded: Instructions = serde_json::from_slice(&encoded).unwrap();
        assert_eq!(serde_json::to_vec(&decoded).unwrap(), encoded);
    }

    #[test]
    fn indexed_coverage_matches_scan_and_follows_edits() {
        let prototype = super::super::sample().instructions[0].clone();
        let mut inventory: Instructions = [
            (0, 2),
            (2, 2),
            (6, 1),
            (7, 2),
            (8, 1),
            (12, 0),
            (12, 2),
            (u64::MAX - 2, 4),
        ]
        .into_iter()
        .map(|(address, length)| {
            let mut instruction = prototype.clone();
            instruction.address = address;
            instruction.bytes = vec![0; length].into();
            instruction
        })
        .collect();
        let scan = |instructions: &Instructions, range: Range<u64>| {
            let mut cursor = range.start;

            for instruction in instructions
                .iter()
                .skip_while(|i| i.address < range.start)
                .take_while(|i| i.address < range.end)
            {
                if instruction.address != cursor {
                    return false;
                }
                cursor = instruction
                    .address
                    .saturating_add(instruction.bytes.len() as u64);
            }
            cursor == range.end
        };
        let addresses: Vec<_> = (0..16).chain(u64::MAX - 3..=u64::MAX).collect();

        for &start in &addresses {
            for &end in &addresses {
                assert_eq!(
                    inventory.covers(start..end),
                    scan(&inventory, start..end),
                    "{start}..{end}"
                );
            }
        }
        assert!(inventory.covers(0..4));
        let original = inventory.clone();
        assert!(Arc::ptr_eq(inventory.breaks(), original.breaks()));
        inventory[1].address = 3;
        assert!(!inventory.covers(0..4));
        assert!(original.covers(0..4));
        let encoded = serde_json::to_vec(&original).unwrap();
        assert_eq!(encoded, serde_json::to_vec(original.as_slice()).unwrap());
        let restored: Instructions = serde_json::from_slice(&encoded).unwrap();
        assert!(restored.breaks.get().is_none());
        assert!(restored.covers(0..4));
    }

    #[test]
    fn replacing_ranges_splices_each_and_leaves_shared_snapshots_alone() {
        let prototype = super::super::sample().instructions[0].clone();
        let at = |address: u64, length: usize| {
            let mut instruction = prototype.clone();
            instruction.address = address;
            instruction.bytes = vec![0; length].into();
            instruction
        };
        let original: Instructions = [(0, 2), (2, 2), (4, 4), (8, 4), (12, 4)]
            .into_iter()
            .map(|(address, length)| at(address, length))
            .collect();
        let mut edited = original.clone();
        edited
            .replace_ranges(vec![
                (2..8, vec![at(2, 1), at(3, 1)]),
                (12..20, vec![at(12, 2), at(16, 4)]),
            ])
            .unwrap();
        let addresses = |list: &Instructions| list.iter().map(|i| i.address).collect::<Vec<_>>();
        assert_eq!(addresses(&edited), [0, 2, 3, 8, 12, 16]);
        assert_eq!(addresses(&original), [0, 2, 4, 8, 12]);
        assert!(edited.covers(0..4));
    }
}
