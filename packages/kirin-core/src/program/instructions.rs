//! Shared instruction inventories with isolated mutation.

use super::Instruction;
use serde::{Deserialize, Serialize};
use std::{
    collections::TryReserveError,
    ops::{Deref, DerefMut, Range},
    sync::{Arc, OnceLock},
};

/// Sorted instruction list shared between snapshots, copied on the first mutation.
///
/// Also caches the indices where consecutive instructions stop being contiguous.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Instructions(
    Arc<Vec<Instruction>>,
    #[serde(skip)] OnceLock<Arc<Vec<usize>>>,
);

impl Instructions {
    /// Computes the cached contiguity breaks, so a published UI snapshot does not pay for them.
    pub fn prepare_coverage(&self) {
        self.breaks();
    }

    fn breaks(&self) -> &Arc<Vec<usize>> {
        self.1.get_or_init(|| {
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

    /// Returns `true` if sorted instructions tile the exact half-open `range`.
    ///
    /// Both ends must be instruction boundaries. A gap or an overlap between instructions
    /// inside `range` returns `false`. An empty range returns `true`.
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

    /// Reserves capacity for exactly `additional` more instructions before a mutation.
    ///
    /// Copies shared storage only after the allocation succeeds, so a failed reservation
    /// leaves every snapshot unchanged.
    ///
    /// # Errors
    ///
    /// Returns the allocation error if the capacity cannot be reserved.
    pub fn try_reserve_exact(&mut self, additional: usize) -> Result<(), TryReserveError> {
        if let Some(instructions) = Arc::get_mut(&mut self.0) {
            return instructions.try_reserve_exact(additional);
        }
        let mut instructions = Vec::new();
        let required = self.len().saturating_add(additional);
        instructions.try_reserve_exact(required)?;
        instructions.extend(self.iter().cloned());
        self.0 = Arc::new(instructions);
        Ok(())
    }

    /// Returns `true` if this list can be mutated without copying its shared backing.
    pub fn is_unique(&self) -> bool {
        Arc::strong_count(&self.0) == 1 && Arc::weak_count(&self.0) == 0
    }
}

impl Deref for Instructions {
    type Target = Vec<Instruction>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl DerefMut for Instructions {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.1.take();
        Arc::make_mut(&mut self.0)
    }
}

impl From<Vec<Instruction>> for Instructions {
    fn from(value: Vec<Instruction>) -> Self {
        Self(Arc::new(value), OnceLock::new())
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
        Arc::unwrap_or_clone(self.0).into_iter()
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
        assert!(restored.1.get().is_none());
        assert!(restored.covers(0..4));
    }

    #[test]
    fn fallible_reservation_is_transactional_and_detaches_before_mutation() {
        let original = super::super::sample().instructions;
        let mut edited = original.clone();
        let pointer = original.as_ptr();
        assert!(edited.try_reserve_exact(usize::MAX).is_err());
        assert_eq!(edited.as_ptr(), pointer);
        assert_eq!(edited.len(), original.len());
        edited.try_reserve_exact(10).unwrap();
        assert_ne!(edited.as_ptr(), pointer);
        assert!(edited.capacity() >= edited.len() + 10);
        assert!(edited.is_unique());
        let before = original.len();
        edited.push(original[0].clone());
        assert_eq!(original.len(), before);
        assert_eq!(edited.len(), before + 1);
        assert_eq!(original.as_ptr(), pointer);
    }
}
