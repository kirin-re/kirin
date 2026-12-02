//! Branch arrows for the linear listing's gutter. Branches are collected per
//! function (once per program revision, by the caller's cache) and laid out
//! only for the visible address window, so huge functions stay cheap.
use kirin_domain::program::{Function, Program, ReferenceKind};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Branch {
    pub from: u64,
    pub to: u64,
    pub conditional: bool,
}
impl Branch {
    pub fn low(&self) -> u64 {
        self.from.min(self.to)
    }
    pub fn high(&self) -> u64 {
        self.from.max(self.to)
    }
    /// A backward jump: the target is at or before the branch, as in a loop.
    pub fn backward(&self) -> bool {
        self.to <= self.from
    }
}

/// A branch placed in a lane; lane 0 is nearest the listing text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Arrow {
    pub branch: Branch,
    pub lane: usize,
}

/// Jumps from `function`'s instructions to targets inside it. Calls leave the
/// function and get no arrows.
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

/// Arrows for the branches that cross the window `low..=high`, in at most
/// `lanes` lanes. Shorter branches take inner lanes; a branch shares a lane
/// only with branches it does not overlap. Overflow shares the outermost lane.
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
    // The last lane takes whatever the others cannot, overlapping or not, so
    // only the others keep their spans: in a large function most branches
    // end up in it, and checking each against all of them was quadratic.
    let mut occupied: Vec<Vec<(u64, u64)>> = vec![Vec::new(); last];
    visible
        .into_iter()
        .map(|branch| {
            let span = (branch.low(), branch.high());
            let lane = occupied
                .iter()
                .position(|lane| lane.iter().all(|(l, h)| span.1 < *l || span.0 > *h))
                .unwrap_or(last);
            if let Some(spans) = occupied.get_mut(lane) {
                spans.push(span);
            }
            Arrow { branch, lane }
        })
        .collect()
}

/// How an arrow passes through one listing row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Segment {
    /// Leaves the branch instruction; the line runs up or down from here.
    From { down: bool },
    /// Arrives at the target; the line comes from above or below.
    To { from_above: bool },
    /// Runs through the row.
    Through,
}

/// The arrow's segment in the row at `address..end`, if it touches it.
/// Function headings (`heading`) share their entry's address but sit above
/// it, so an arrow arriving at the entry passes through them only from above.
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
