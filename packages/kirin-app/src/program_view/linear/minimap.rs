//! Minimap overview of the listing in the scrollbar.
//!
//! Kirin bins the listing rows by kind for the overview and places labels for the mapped regions.
//! The functions here also compute the scrollbar thumb and which row a dragged thumb selects.

use crate::program_view::linear::{Listing, ListingKind};

/// Listing row kinds present in one minimap bin.
#[derive(Clone, Copy, Default)]
pub struct Bin {
    /// If true, the bin contains a function heading.
    pub functions: bool,

    /// If true, the bin contains instruction rows and labels.
    pub code: bool,

    /// If true, the bin contains data rows.
    pub data: bool,

    /// If true, the bin contains unclassified bytes, gaps, or padding without code.
    pub undefined: bool,

    /// If true, the bin contains unmapped space or a region heading.
    pub unmapped: bool,
}

/// Summary of the listing that the scrollbar minimap draws.
pub struct Overview {
    /// At most 2048 bins spread evenly over the listing rows.
    pub bins: Vec<Bin>,

    /// Number of listing rows.
    pub rows: u64,

    /// First listing row and name of each mapped region sorted by row.
    pub regions: Vec<(u64, String)>,

    /// Indexes into `regions` sorted by the number of listing rows in each region.
    ///
    /// The largest region comes first.
    label_priority: Vec<usize>,
}

impl Overview {
    /// Builds the minimap overview of `listing` with labels for `regions`.
    pub fn new(listing: &Listing, regions: &[kirin_core::program::Region]) -> Self {
        let rows = listing.base_len();
        let count = rows.min(2048) as usize;
        let mut bins = vec![Bin::default(); count];

        if rows > 0 {
            for (start, length, kind) in listing.base_runs() {
                let first = (start as u128 * count as u128 / rows as u128) as usize;
                let last = ((start + length - 1) as u128 * count as u128 / rows as u128) as usize;

                for bin in &mut bins[first..=last] {
                    match kind {
                        ListingKind::Function => bin.functions = true,
                        ListingKind::Instruction => bin.code = true,
                        ListingKind::Data => bin.data = true,
                        ListingKind::Undefined => bin.undefined = true,
                        ListingKind::Unmapped => bin.unmapped = true,
                    }
                }
            }
        }

        let mut regions: Vec<_> = regions
            .iter()
            .filter_map(|region| {
                listing.row_for_address(region.start).map(|row| {
                    let base = listing.base_row(row);
                    let last = region
                        .end()
                        .and_then(|end| end.checked_sub(1))
                        .and_then(|last| listing.row_for_address(last))
                        .map(|r| listing.base_row(r))
                        .unwrap_or(base);
                    (base, region.name.clone(), last.saturating_sub(base) + 1)
                })
            })
            .collect();
        regions.sort_by_key(|(row, _, _)| *row);
        let mut label_priority: Vec<_> = (0..regions.len()).collect();
        label_priority
            .sort_by_key(|&index| (std::cmp::Reverse(regions[index].2), regions[index].0));
        Self {
            bins,
            rows,
            regions: regions
                .into_iter()
                .map(|(row, name, _)| (row, name))
                .collect(),
            label_priority,
        }
    }

    /// Returns the region labels that fit a minimap of `height` and their y positions.
    ///
    /// `content_height` is the overview's drawn height. The y positions are scaled
    /// to it. When labels collide, the larger region's label is kept, and a tiny
    /// neighboring fragment loses its label instead.
    ///
    /// Each label is 14 pixels high and takes up 18 pixels, so neighboring labels are at least 18
    /// pixels apart.
    pub fn labels(&self, content_height: f32, height: f32) -> Vec<(f32, &str)> {
        if self.rows == 0
            || !height.is_finite()
            || !content_height.is_finite()
            || height < 14.
            || content_height <= 0.
        {
            return Vec::new();
        }

        // Slots are about 6 pixels tall, and there are at most 2048 of them.
        let slots = (height / 6.).ceil().clamp(1., 2048.) as usize;
        let mut occupied = vec![false; slots];
        let mut labels = Vec::new();

        for &index in &self.label_priority {
            let (row, name) = &self.regions[index];
            let y = content_height * *row as f32 / self.rows as f32;
            if y + 14. > height {
                continue;
            }
            let first = (y / height * slots as f32).floor() as usize;
            let end = (((y + 18.) / height * slots as f32).ceil() as usize).min(slots);
            if occupied[first..end].iter().any(|value| *value) {
                continue;
            }
            occupied[first..end].fill(true);
            labels.push((y, name.as_str()));
        }

        labels.sort_by(|a, b| a.0.total_cmp(&b.0));

        labels
    }
}

/// Returns the offset and length of the scrollbar thumb in a track of `height` pixels.
///
/// The length of the thumb corresponds to the `visible_rows` on screen. The thumb reaches the
/// bottom of the track at the last top row, which is the first top row that shows the final row.
/// The thumb is at least 18 pixels long, unless the track is shorter.
pub fn thumb(height: f32, total_rows: u64, visible_rows: f32, top_row: f32) -> (f32, f32) {
    let rows = total_rows as f32;
    let size = (height * visible_rows / rows.max(1.))
        .max(18.)
        .min(height)
        .max(0.);
    let last = last_top(total_rows, visible_rows);
    let fraction = if last > 0. {
        (top_row / last).clamp(0., 1.)
    } else {
        0.
    };
    ((height - size).max(0.) * fraction, size)
}

/// Returns the top row to show when a dragged thumb's grab point is at `pointer`.
///
/// `grab` is the distance in pixels from the top of the thumb to the point where it was grabbed.
pub fn scroll_row(
    pointer: f32,
    grab: f32,
    height: f32,
    thumb_size: f32,
    rows: u64,
    visible_rows: f32,
) -> u64 {
    // A thumb that fills the track leaves no room to scroll, so the divisor is at least one pixel.
    let fraction = ((pointer - grab) / (height - thumb_size).max(1.)).clamp(0., 1.);
    ((fraction * last_top(rows, visible_rows)).round() as u64).min(rows.saturating_sub(1))
}

// Returns the first top row that shows the final row. It is the bottom of the thumb's travel.
fn last_top(rows: u64, visible_rows: f32) -> f32 {
    (rows as f32 - visible_rows.max(0.)).max(0.).ceil()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn major_region_labels_win_over_adjacent_tiny_fragments() {
        let mut program = kirin_core::program::sample();
        program.instructions.clear();
        program.functions.clear();
        std::sync::Arc::make_mut(&mut program.data).clear();
        let mut text = program.regions[0].clone();
        program.regions[0].name = "padding".into();
        program.regions[0].length = 1;
        text.start += 1;
        text.length -= 1;
        program.regions.insert(1, text);
        let map = Overview::new(&Listing::new(&program).unwrap(), &program.regions);
        let labels = map.labels(100., 100.);
        assert!(labels.iter().any(|(_, name)| *name == ".text"));
        assert!(!labels.iter().any(|(_, name)| *name == "padding"));
        assert!(labels.windows(2).all(|pair| pair[1].0 - pair[0].0 >= 18.));
        assert!(map.labels(5., 5.).is_empty());
    }

    #[test]
    fn overview_retains_tiny_functions_and_sparse_ranges_in_bounded_storage() {
        let mut program = kirin_core::program::sample();
        program.regions.last_mut().unwrap().length = 1 << 40;
        let listing = Listing::new(&program).unwrap();
        let map = Overview::new(&listing, &program.regions);
        assert_eq!(map.bins.len(), 2048);
        assert_eq!(map.regions.len(), program.regions.len());

        for (row, name) in &map.regions {
            let region = program
                .regions
                .iter()
                .find(|region| &region.name == name)
                .unwrap();
            assert_eq!(Some(*row), listing.row_for_address(region.start));
        }

        assert!(map.bins.iter().any(|bin| bin.functions && bin.code));
        assert!(map.bins.iter().any(|bin| bin.data));
        assert!(map.bins.iter().any(|bin| bin.undefined));
        assert!(map.bins.iter().any(|bin| bin.unmapped));
        let (_, size) = thumb(600., listing.len(), 25., 0.);
        assert_eq!(size, 18.);
        assert_eq!(scroll_row(-20., 0., 600., size, 100, 25.), 0);
        assert_eq!(scroll_row(600., size, 600., size, 100, 25.), 75);

        // The length of the thumb matches the rows on screen. The thumb reaches the bottom of
        // the track.
        assert_eq!(thumb(400., 100, 25., 0.), (0., 100.));
        assert_eq!(thumb(400., 100, 25., 75.), (300., 100.));
        assert_eq!(thumb(400., 100, 25., 99.), (300., 100.));
        assert_eq!(thumb(400., 10, 25., 0.), (0., 400.));
    }

    #[test]
    fn overview_and_base_row_mapping_stay_stable_when_pcode_expands() {
        use kirin_core::pcode::{Opcode, PcodeOp, Space, Varnode};
        use std::sync::Arc;

        let program = kirin_core::program::sample();
        let op = PcodeOp {
            opcode: Opcode::Copy,
            output: Some(Varnode {
                space: Space::Unique,
                offset: 0x10,
                size: 8,
            }),
            inputs: vec![Varnode {
                space: Space::Const,
                offset: 1,
                size: 8,
            }]
            .into_boxed_slice(),
        };
        let mut pcode = crate::pcode::Pcode::default();
        for instr in program.instructions.iter().take(4) {
            pcode.insert_ops(
                instr.address,
                Arc::from(vec![op.clone(), op.clone(), op.clone()]),
            );
        }

        let mut listing = Listing::new(&program).expect("listing");
        let before = Overview::new(&listing, &program.regions);

        assert!(listing.set_pcode(Some(&pcode)));
        assert!(listing.len() > listing.base_len());

        let after = Overview::new(&listing, &program.regions);
        assert_eq!(before.rows, after.rows);
        assert_eq!(before.regions, after.regions);
        assert_eq!(before.bins.len(), after.bins.len());

        for base in 0..listing.base_len() {
            let display = listing.row_from_base(base);
            assert_eq!(listing.base_row(display), base);
        }
    }
}
