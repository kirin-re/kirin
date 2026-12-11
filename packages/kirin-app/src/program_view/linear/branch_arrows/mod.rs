//! Branch arrows for the linear listing, collected on the snapshot worker.

mod index;

pub use index::Index;

use kirin_core::program::{Function, Program, ReferenceKind};
use std::collections::{BTreeMap, HashSet};

/// Jump from a branch instruction to a target inside the same function.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Branch {
    /// Address of the branch instruction.
    pub from: u64,

    /// Target address.
    pub to: u64,
    pub conditional: bool,
}

impl Branch {
    /// Returns the lower of the two endpoints.
    pub fn low(&self) -> u64 {
        self.from.min(self.to)
    }

    /// Returns the higher of the two endpoints.
    pub fn high(&self) -> u64 {
        self.from.max(self.to)
    }

    /// Returns `true` if the target is at or before the branch, such as in a loop.
    pub fn backward(&self) -> bool {
        self.to <= self.from
    }
}

/// Branch placed in a lane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Arrow {
    pub branch: Branch,

    /// Lane index, where lane 0 is nearest the listing text.
    pub lane: usize,
}

/// Returns the jumps from instructions of `function` to targets inside it.
///
/// Calls leave the function and get no arrows.
pub fn function_branches(program: &Program, function: &Function) -> Vec<Branch> {
    let first = program
        .instructions
        .partition_point(|i| i.address < function.start);

    program.instructions[first..]
        .iter()
        .take_while(|i| i.address < function.end)
        .filter_map(|instruction| {
            let conditional = match instruction.reference_kind {
                ReferenceKind::Branch => false,
                ReferenceKind::ConditionalBranch => true,
                _ => return None,
            };
            let to = instruction.target?;
            (to != instruction.address && function.start <= to && to < function.end).then_some(
                Branch {
                    from: instruction.address,
                    to,
                    conditional,
                },
            )
        })
        .collect()
}

/// Assigns lanes to the branches that cross the window `low..=high`.
///
/// - At most `lanes` lanes are used.
/// - Shorter branches take inner lanes.
/// - A branch shares a lane only with branches it does not overlap.
/// - Branches that fit no other lane all share the outermost lane.
pub fn layout(
    branches: impl IntoIterator<Item = Branch>,
    low: u64,
    high: u64,
    lanes: usize,
) -> Vec<Arrow> {
    let mut visible: Vec<Branch> = branches
        .into_iter()
        .filter(|b| b.low() <= high && b.high() >= low)
        .collect();
    visible.sort_by_key(|b| (b.high() - b.low(), b.low()));
    let last = lanes.max(1) - 1;

    // The last lane takes every branch the other lanes cannot, overlapping or not, so
    // only the other lanes track their spans. In a large function most branches end up
    // in the last lane, and checking each one against all of them would be quadratic.
    let mut occupied: Vec<BTreeMap<u64, u64>> = vec![BTreeMap::new(); last];
    visible
        .into_iter()
        .map(|branch| {
            let span = (branch.low(), branch.high());
            let lane = occupied
                .iter()
                .position(|lane| {
                    // Spans in each lane are disjoint. Only the last one starting
                    // before this branch ends can overlap it.
                    lane.range(..=span.1)
                        .next_back()
                        .is_none_or(|(_, end)| *end < span.0)
                })
                .unwrap_or(last);
            if let Some(spans) = occupied.get_mut(lane) {
                spans.insert(span.0, span.1);
            }
            Arrow { branch, lane }
        })
        .collect()
}

/// Keeps a single representative of identical lines that cross the entire viewport.
///
/// - `low..=high` must contain every byte of every visible row, including parent data
///   rows whose extents may contain later rows.
/// - Arrows with an endpoint in the viewport are never removed.
/// - Runs after lane assignment, with the `cursor` used to paint these rows.
pub fn compact_through(arrows: &mut Vec<Arrow>, low: u64, high: u64, cursor: u64) {
    let mut seen = HashSet::new();
    arrows.retain(|arrow| {
        let branch = &arrow.branch;
        branch.low() >= low
            || branch.high() <= high
            || seen.insert((
                arrow.lane,
                branch.conditional,
                branch.backward(),
                branch.from == cursor || branch.to == cursor,
            ))
    });
}

/// Shape of an arrow within a single listing row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Segment {
    /// Leaves the branch instruction, and the line runs up or down from here.
    From { down: bool },

    /// Arrives at the target, and the line comes from above or below.
    To { from_above: bool },

    /// Runs through the row.
    Through,
}

/// Returns the segment of `branch` in the row at `address..end`, if the arrow touches it.
///
/// If `heading` is true, the row is a function heading. A heading shares the address of
/// the function entry but sits above it, so an arrow arriving at the entry passes through
/// the heading only from above.
pub fn segment(branch: &Branch, address: u64, end: u64, heading: bool) -> Option<Segment> {
    let (low, high) = (branch.low(), branch.high());
    if heading {
        return (low < address && address <= high).then_some(Segment::Through);
    }
    let end = end.max(address + 1);
    if (address..end).contains(&branch.from) {
        return Some(Segment::From {
            down: branch.to > branch.from,
        });
    }
    if branch.to == address {
        return Some(Segment::To {
            from_above: branch.from < branch.to,
        });
    }
    (address <= high && end > low).then_some(Segment::Through)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn branch(from: u64, to: u64) -> Branch {
        Branch {
            from,
            to,
            conditional: false,
        }
    }

    #[test]
    fn nested_branches_take_separate_lanes_and_disjoint_ones_share() {
        let arrows = layout(
            [
                branch(0, 40),
                branch(10, 20),
                branch(50, 60),
                branch(100, 200),
            ],
            0,
            70,
            4,
        );
        let lane = |from| arrows.iter().find(|a| a.branch.from == from).unwrap().lane;

        assert_eq!(arrows.len(), 3, "the branch outside the window is dropped");
        assert_eq!(lane(10), 0);
        assert_eq!(lane(50), 0);
        assert_eq!(lane(0), 1);

        // Overflow shares the outermost lane.
        let crowded = layout((0..5).map(|i| branch(i, 100 - i)), 0, 100, 2);
        assert!(crowded.iter().all(|a| a.lane < 2));
    }

    #[test]
    fn indexed_lanes_match_exhaustive_assignment() {
        // Include shared endpoints, duplicates, backwards jumps and overflow.
        let mut branches = Vec::new();
        let mut seed = 17_u64;

        for _ in 0..2_000 {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            let from = seed % 10_000;
            branches.push(branch(from, from.saturating_sub(seed % 100)));
            branches.push(branch(from, from + seed % 200));
        }

        branches.extend([branch(u64::MAX - 8, u64::MAX), branch(0, u64::MAX)]);

        for lanes in [0, 1, 2, 6] {
            let actual = layout(branches.clone(), 0, u64::MAX, lanes);
            let mut ordered = branches.clone();
            ordered.sort_by_key(|b| (b.high() - b.low(), b.low()));
            let last = lanes.max(1) - 1;
            let mut occupied: Vec<Vec<(u64, u64)>> = vec![Vec::new(); last];
            let expected: Vec<_> = ordered
                .into_iter()
                .map(|branch| {
                    let span = (branch.low(), branch.high());
                    let lane = occupied
                        .iter()
                        .position(|entries| {
                            entries
                                .iter()
                                .all(|(low, high)| span.1 < *low || span.0 > *high)
                        })
                        .unwrap_or(last);
                    if let Some(entries) = occupied.get_mut(lane) {
                        entries.push(span);
                    }
                    Arrow { branch, lane }
                })
                .collect();
            assert_eq!(actual, expected);
        }
    }

    #[test]
    fn many_disjoint_branches_share_the_inner_lane() {
        let arrows = layout(
            (0..100_000).map(|i| branch(i * 4, i * 4 + 2)),
            0,
            400_000,
            6,
        );
        assert_eq!(arrows.len(), 100_000);
        assert!(arrows.iter().all(|arrow| arrow.lane == 0));
    }

    #[test]
    fn viewport_compaction_preserves_painted_segments_and_endpoints() {
        let mut branches: Vec<_> = (0..10_000)
            .map(|i| Branch {
                from: if i % 2 == 0 { i } else { 100_000 - i },
                to: if i % 2 == 0 { 100_000 - i } else { i },
                conditional: i % 3 == 0,
            })
            .collect();
        branches.extend([
            branch(40_000, 40_010),
            branch(40_020, 40_050),
            branch(40_030, 40_000),
            branch(0, 40_050),
        ]);

        let original = layout(branches, 40_000, 40_050, 6);

        for cursor in [0, 1, 40_010, 100_000, u64::MAX] {
            let mut compact = original.clone();
            compact_through(&mut compact, 40_000, 40_050, cursor);
            assert!(compact.len() <= 6 * 8 + 4);

            for address in 40_000..=40_050 {
                for heading in [false, true] {
                    // Match the renderer's per-row Through deduplication and
                    // compare drawing order as well as all navigable endpoints.
                    let painted = |arrows: &[Arrow]| {
                        let mut seen = HashSet::new();
                        arrows
                            .iter()
                            .filter_map(|arrow| {
                                let piece = segment(&arrow.branch, address, address + 1, heading)?;
                                let active =
                                    arrow.branch.from == cursor || arrow.branch.to == cursor;
                                let style = (
                                    arrow.lane,
                                    arrow.branch.conditional,
                                    arrow.branch.backward(),
                                    active,
                                );
                                if piece == Segment::Through && !seen.insert(style) {
                                    return None;
                                }
                                let endpoint = (piece != Segment::Through).then_some(arrow.branch);
                                Some((style, piece, endpoint))
                            })
                            .collect::<Vec<_>>()
                    };
                    assert_eq!(painted(&original), painted(&compact));
                }
            }
        }
    }

    #[test]
    fn segments_follow_direction_and_skip_headings_at_the_top() {
        let down = branch(0x10, 0x30);
        assert_eq!(
            segment(&down, 0x10, 0x14, false),
            Some(Segment::From { down: true })
        );
        assert_eq!(segment(&down, 0x20, 0x24, false), Some(Segment::Through));
        assert_eq!(
            segment(&down, 0x30, 0x34, false),
            Some(Segment::To { from_above: true })
        );
        assert_eq!(segment(&down, 0x30, 0x30, true), Some(Segment::Through));
        assert_eq!(segment(&down, 0x10, 0x10, true), None);
        assert_eq!(segment(&down, 0x34, 0x38, false), None);
        let up = branch(0x30, 0x10);
        assert!(up.backward());
        assert_eq!(
            segment(&up, 0x10, 0x14, false),
            Some(Segment::To { from_above: false })
        );
        assert_eq!(
            segment(&up, 0x30, 0x34, false),
            Some(Segment::From { down: false })
        );
    }
}
