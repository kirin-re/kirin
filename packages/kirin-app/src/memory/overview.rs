//! Memory map overview.
//!
//! The memory map shows a downsampled overview of each address space.

use crate::memory::layout::Layout;
use std::{collections::BTreeMap, sync::Arc};

/// Number of bins each address space is painted with.
const BIN_COUNT: usize = 512;

/// Overview of every address space in a memory layout.
#[derive(Default)]
pub struct Overview {
    /// Captions of the layout blocks in the order of `Layout::blocks`.
    pub labels: Arc<Vec<String>>,

    /// Overview of each address space keyed by space name.
    pub spaces: BTreeMap<String, Arc<Space>>,
}

/// Downsampled view of a single address space.
pub struct Space {
    /// Lowest block start in the space.
    pub start: u64,

    /// Exclusive end of the highest block in the space.
    pub end: u64,

    /// Index of the block that takes up the most of each bin. It is `None` for a gap.
    pub bins: Vec<Option<usize>>,

    /// Block extents as `(start, end, block index)` sorted by start.
    spans: Vec<(u64, u64, usize)>,
}

impl Overview {
    /// Builds the overview of every non-empty block in `layout`.
    pub fn new(layout: &Layout) -> Self {
        let mut groups: BTreeMap<String, Vec<(u64, u64, usize)>> = BTreeMap::new();

        for (index, block) in layout.blocks.iter().enumerate() {
            if let Some(end) = block.end()
                && end > block.start
            {
                groups
                    .entry(block.space.clone())
                    .or_default()
                    .push((block.start, end, index));
            }
        }

        Self {
            labels: Arc::new(crate::memory::labels(
                layout
                    .blocks
                    .iter()
                    .map(|b| (b.space.as_str(), b.name.as_str(), b.start)),
            )),
            spaces: groups
                .into_iter()
                .map(|(name, mut spans)| {
                    spans.sort_unstable();
                    let start = spans[0].0;
                    let end = spans.iter().map(|s| s.1).max().unwrap();
                    let length = (end - start) as u128;
                    let mut bins = vec![None; BIN_COUNT];
                    let mut weights = vec![0; BIN_COUNT];

                    for &(a, b, index) in &spans {
                        let first = ((a - start) as u128 * BIN_COUNT as u128 / length) as usize;
                        let last = (((b - start) as u128 * BIN_COUNT as u128).div_ceil(length)
                            as usize)
                            .min(BIN_COUNT);
                        for i in first..last {
                            // Overlaps are measured in scaled integer coordinates. Rounding each
                            // bin to whole bytes would leave false gaps in tiny spaces.
                            let left = length * i as u128;
                            let right = length * (i + 1) as u128;
                            let a = (a - start) as u128 * BIN_COUNT as u128;
                            let b = (b - start) as u128 * BIN_COUNT as u128;
                            let overlap = b.min(right).saturating_sub(a.max(left));
                            if overlap > weights[i] {
                                weights[i] = overlap;
                                bins[i] = Some(index);
                            }
                        }
                    }
                    (
                        name,
                        Arc::new(Space {
                            start,
                            end,
                            spans,
                            bins,
                        }),
                    )
                })
                .collect(),
        }
    }
}

impl Space {
    /// Returns the position of `address` within the space, from 0 to 1.
    pub fn fraction(&self, address: u64) -> f32 {
        (address.saturating_sub(self.start) as f64 / (self.end - self.start) as f64).clamp(0., 1.)
            as f32
    }

    /// Returns the block index at `fraction` of the space, or `None` for a gap.
    ///
    /// Hit testing checks the block extents instead of the bins. Each bin is painted for the block
    /// that takes up most of it, so part of a painted bin can be a gap.
    pub fn hit(&self, fraction: f64) -> Option<usize> {
        if !fraction.is_finite() || !(0.0..1.0).contains(&fraction) {
            return None;
        }
        let offset = ((self.end - self.start) as f64 * fraction) as u64;
        let address = self.start.checked_add(offset)?;
        let i = self
            .spans
            .partition_point(|s| s.0 <= address)
            .checked_sub(1)?;
        let (start, end, index) = self.spans[i];
        (start <= address && address < end).then_some(index)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memory::layout::{Backing, Block};
    fn block(space: &str, start: u64, length: u64) -> Block {
        Block {
            name: "block".into(),
            space: space.into(),
            start,
            length,
            readable: true,
            writable: false,
            executable: false,
            backing: Backing::Zero,
        }
    }

    #[test]
    fn isolates_overlays_preserves_gaps_and_half_open_ends() {
        let layout = Layout {
            version: 1,
            blocks: vec![
                block("ram", 100, 20),
                block("ram", 180, 20),
                block("overlay", 100, 100),
            ],
        };
        let map = Overview::new(&layout);
        let space = &map.spaces["ram"];
        assert_eq!(space.hit(0.), Some(0));
        assert_eq!(space.hit(0.2), None);
        assert_eq!(space.hit(0.5), None);
        assert_eq!(space.hit(0.8), Some(1));
        assert_eq!(space.hit(1.), None);
        assert_eq!(space.hit(f64::NAN), None);
        assert_eq!(map.spaces["overlay"].hit(0.5), Some(2));
        assert!(space.bins.iter().any(Option::is_none));
    }

    #[test]
    fn a_single_byte_fills_its_address_space_without_rounding_gaps() {
        let map = Overview::new(&Layout {
            version: 1,
            blocks: vec![block("ram", u64::MAX - 1, 1)],
        });
        assert!(map.spaces["ram"].bins.iter().all(|bin| *bin == Some(0)));
    }

    #[test]
    fn high_addresses_and_large_inventories_have_bounded_paint_data() {
        let start = u64::MAX - 100_000;
        let layout = Layout {
            version: 1,
            blocks: (0..10_000)
                .map(|i| block("ram", start + i * 10, 5))
                .collect(),
        };
        let map = Overview::new(&layout);
        let space = &map.spaces["ram"];
        assert_eq!(space.bins.len(), BIN_COUNT);
        assert_eq!(space.hit(0.), Some(0));
        assert_eq!(space.fraction(start), 0.);
        assert_eq!(space.fraction(space.end), 1.);
        assert_eq!(space.spans.len(), 10_000);
    }
}
