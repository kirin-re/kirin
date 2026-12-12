//! Address index of graph blocks.
//!
//! Kirin builds an index from addresses to graph blocks once, so that rendering does not scan block
//! extents.

use std::collections::BTreeSet;

#[derive(Clone, Debug, Default)]
pub(super) struct Addresses {
    spans: Vec<(u64, u64, usize)>,
}

impl Addresses {
    /// Builds the index from block extents given in layout order.
    ///
    /// The index of an extent is its position in `extents`. An empty extent contains no address.
    pub fn new(extents: impl Iterator<Item = (u64, u64)>) -> Self {
        let mut events = Vec::new();

        for (index, (start, end)) in extents.enumerate() {
            if start < end {
                events.push((start, true, index));
                events.push((end, false, index));
            }
        }

        events.sort_unstable();
        let mut active = BTreeSet::new();
        let mut spans: Vec<(u64, u64, usize)> = Vec::new();
        let mut previous = 0;
        let mut cursor = 0;

        while cursor < events.len() {
            let address = events[cursor].0;
            if previous < address
                && let Some(&index) = active.first()
            {
                if let Some(last) = spans
                    .last_mut()
                    .filter(|last| last.1 == previous && last.2 == index)
                {
                    last.1 = address;
                } else {
                    spans.push((previous, address, index));
                }
            }
            while cursor < events.len() && events[cursor].0 == address {
                let (_, starts, index) = events[cursor];
                if starts {
                    active.insert(index);
                } else {
                    active.remove(&index);
                }
                cursor += 1;
            }
            previous = address;
        }

        Self { spans }
    }

    /// Returns the index of the block that contains `address`, or `None` if no block does.
    ///
    /// If blocks overlap, the first block in layout order is returned.
    pub fn at(&self, address: u64) -> Option<usize> {
        let end = self.spans.partition_point(|span| span.0 <= address);
        self.spans[..end]
            .last()
            .filter(|span| address < span.1)
            .map(|span| span.2)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn matches_scan_for_unsorted_overlapping_empty_and_adjacent_extents() {
        let extents = [
            (50, 90),
            (0, 100),
            (50, 60),
            (100, 110),
            (80, 80),
            (170, 160),
            (120, 130),
            (u64::MAX - 5, u64::MAX),
        ];
        let index = Addresses::new(extents.into_iter());

        for address in (0..200).chain(u64::MAX - 6..=u64::MAX) {
            assert_eq!(
                index.at(address),
                extents
                    .iter()
                    .position(|(start, end)| *start <= address && address < *end),
                "{address:x}"
            );
        }

        assert!(Addresses::default().at(0).is_none());
    }

    #[test]
    fn nested_extents_resolve_to_one_span_instead_of_a_per_frame_scan() {
        let index = Addresses::new((0..100_000).map(|start| (start, 200_000 - start)));
        assert_eq!(index.spans, [(0, 200_000, 0)]);
        assert_eq!(index.at(150_000), Some(0));
        assert_eq!(index.at(200_000), None);
    }
}
