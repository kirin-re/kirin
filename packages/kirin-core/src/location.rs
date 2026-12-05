//! Addresses qualified by program image, and selections built from them.

use serde::{Deserialize, Serialize};

/// Address within a specific program image and address space.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Location {
    /// Content identity of the program image, such as `sha256:<hex>`.
    pub image: String,
    pub address_space: String,
    pub virtual_address: u64,
}

/// Cursor or byte-range selection anchored to a [`Location`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Selection {
    /// Cursor on the item at a single address.
    Object(Location),

    /// One contiguous byte range of `length` bytes from `start`.
    Range { start: Location, length: u64 },

    /// Sorted, non-overlapping byte ranges, where `start` is at the first range.
    Ranges {
        start: Location,
        ranges: Vec<std::ops::Range<u64>>,
    },
}

impl Selection {
    /// Returns the starting [`Location`] of this selection.
    pub fn location(&self) -> &Location {
        match self {
            Self::Object(location) => location,
            Self::Range { start, .. } | Self::Ranges { start, .. } => start,
        }
    }

    /// Returns `true` if the selection covers byte ranges rather than a single object.
    pub fn is_range(&self) -> bool {
        !matches!(self, Self::Object(_))
    }

    /// Builds a selection from half-open byte ranges without filling the gaps between them.
    ///
    /// Sorts and merges overlapping or adjacent ranges, and moves `start` to the first range.
    ///
    /// # Returns
    ///
    /// Returns `None` if `ranges` is empty or contains an empty range.
    pub fn from_ranges(mut start: Location, mut ranges: Vec<std::ops::Range<u64>>) -> Option<Self> {
        if ranges.is_empty() || ranges.iter().any(|range| range.is_empty()) {
            return None;
        }
        ranges.sort_by_key(|range| range.start);
        let mut merged: Vec<std::ops::Range<u64>> = Vec::new();

        for range in ranges {
            if let Some(last) = merged.last_mut()
                && range.start <= last.end
            {
                last.end = last.end.max(range.end);
            } else {
                merged.push(range);
            }
        }
        start.virtual_address = merged[0].start;

        if merged.len() == 1 {
            Some(Self::Range {
                start,
                length: merged[0].end - merged[0].start,
            })
        } else {
            Some(Self::Ranges {
                start,
                ranges: merged,
            })
        }
    }

    /// Returns the selected byte ranges.
    ///
    /// # Returns
    ///
    /// Returns `None` for an `Object` selection, and for a range selection that is empty,

    /// overflows, or is not sorted and disjoint.
    pub fn byte_ranges(&self) -> Option<Vec<std::ops::Range<u64>>> {
        match self {
            Self::Object(_) => None,
            Self::Range { start, length } if *length > 0 => Some(
                std::iter::once(start.virtual_address..start.virtual_address.checked_add(*length)?)
                    .collect(),
            ),
            Self::Ranges { start, ranges }
                if !ranges.is_empty()
                    && ranges[0].start == start.virtual_address
                    && ranges.iter().all(|r| !r.is_empty())
                    && ranges.windows(2).all(|pair| pair[0].end <= pair[1].start) =>
            {
                Some(ranges.clone())
            }
            _ => None,
        }
    }

    /// Returns the total number of selected bytes, or `None` where `byte_ranges` returns `None`.
    pub fn byte_len(&self) -> Option<u64> {
        self.byte_ranges()?.iter().try_fold(0u64, |length, range| {
            length.checked_add(range.end - range.start)
        })
    }

    /// Returns `true` if `address` falls within this selection.
    pub fn contains(&self, address: u64) -> bool {
        match self {
            Self::Object(location) => location.virtual_address == address,
            Self::Range { start, length } => {
                address >= start.virtual_address && address - start.virtual_address < *length
            }
            Self::Ranges { ranges, .. } => {
                let index = ranges.partition_point(|range| range.end <= address);
                ranges
                    .get(index)
                    .is_some_and(|range| range.contains(&address))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn location() -> Location {
        Location {
            image: "test".into(),
            address_space: "va".into(),
            virtual_address: 0,
        }
    }

    #[test]
    fn ranges_are_canonical_and_preserve_gaps() {
        let selection = Selection::from_ranges(location(), vec![20..24, 2..4, 4..8, 3..6]).unwrap();
        assert_eq!(selection.byte_ranges().unwrap(), vec![2..8, 20..24]);
        assert_eq!(selection.location().virtual_address, 2);
        assert_eq!(selection.byte_len(), Some(10));
        assert!(selection.contains(7));
        assert!(!selection.contains(8));
        assert!(!selection.contains(19));
        assert!(selection.contains(20));
        assert!(!selection.contains(24));
        assert!(Selection::from_ranges(location(), vec![]).is_none());
        assert!(
            Selection::Range {
                start: location(),
                length: 0
            }
            .byte_ranges()
            .is_none()
        );
        let mut end = location();
        end.virtual_address = u64::MAX;
        assert!(
            Selection::Range {
                start: end,
                length: 1
            }
            .byte_ranges()
            .is_none()
        );
    }
}
