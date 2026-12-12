//! Interval index of branches.
//!
//! The reference index builds an interval index over the branches of a program once per snapshot.

use super::{Branch, Program, ReferenceKind};

/// Interval index over the branches of a program.
#[derive(Default)]
pub struct Index {
    /// Branches sorted by low endpoint, then high endpoint.
    branches: Vec<Branch>,

    /// Segment tree over `branches`. Each node contains the highest endpoint under it. The root
    /// is at index 1.
    reach: Vec<u64>,
}

impl Index {
    /// Indexes the branches whose endpoints both lie in one function.
    ///
    /// A branch whose endpoints are not in one function has no entry. Neither does a jump to its
    /// own address.
    pub fn new(program: &Program) -> Self {
        // A branch needs one function that contains both endpoints. Each end is replaced by the
        // largest end so far. A search then finds an outer function even when a nested function
        // starts later.
        let mut functions: Vec<_> = program.functions.iter().map(|f| (f.start, f.end)).collect();
        functions.sort_unstable();
        let mut reach = 0;

        for (_, end) in &mut functions {
            reach = reach.max(*end);
            *end = reach;
        }

        let branches = program
            .instructions
            .iter()
            .filter_map(|instruction| {
                let conditional = match instruction.reference_kind {
                    ReferenceKind::Branch => false,
                    ReferenceKind::ConditionalBranch => true,
                    _ => return None,
                };
                let branch = Branch {
                    from: instruction.address,
                    to: instruction.target?,
                    conditional,
                };
                if branch.from == branch.to {
                    return None;
                }
                let end = functions.partition_point(|f| f.0 <= branch.low());
                functions[..end]
                    .last()
                    .filter(|f| f.1 > branch.high())
                    .map(|_| branch)
            })
            .collect();

        Self::build(branches)
    }

    fn build(mut branches: Vec<Branch>) -> Self {
        branches.sort_unstable_by_key(|branch| (branch.low(), branch.high(), branch.from));
        branches.dedup();
        let mut index = Self {
            reach: vec![0; branches.len().saturating_mul(4)],
            branches,
        };
        if !index.branches.is_empty() {
            index.fill(1, 0, index.branches.len());
        }
        index
    }

    fn fill(&mut self, node: usize, start: usize, end: usize) -> u64 {
        let reach = if end - start == 1 {
            self.branches[start].high()
        } else {
            let middle = start + (end - start) / 2;
            self.fill(node * 2, start, middle)
                .max(self.fill(node * 2 + 1, middle, end))
        };
        self.reach[node] = reach;
        reach
    }

    /// Returns the branches whose extents intersect `low..=high` in index order.
    ///
    /// Returns an empty list when `low` is greater than `high`.
    pub fn crossing(&self, low: u64, high: u64) -> Vec<Branch> {
        let mut found = Vec::new();
        if low <= high && !self.branches.is_empty() {
            self.query(1, 0, self.branches.len(), low, high, &mut found);
        }
        found
    }

    fn query(
        &self,
        node: usize,
        start: usize,
        end: usize,
        low: u64,
        high: u64,
        found: &mut Vec<Branch>,
    ) {
        if self.reach[node] < low || self.branches[start].low() > high {
            return;
        }
        if end - start == 1 {
            found.push(self.branches[start]);
            return;
        }
        let middle = start + (end - start) / 2;
        self.query(node * 2, start, middle, low, high, found);
        self.query(node * 2 + 1, middle, end, low, high, found);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn crossing_matches_exhaustive_lookup_with_long_and_backward_branches() {
        let mut branches: Vec<_> = (0..100_000)
            .map(|i| Branch {
                from: i * 10,
                to: i * 10 + 4,
                conditional: false,
            })
            .collect();
        branches.push(Branch {
            from: 999_999,
            to: 0,
            conditional: true,
        });

        branches.push(Branch {
            from: u64::MAX,
            to: u64::MAX - 10,
            conditional: false,
        });

        let index = Index::build(branches);

        for low in [0, 4, 5, 500_000, 999_999, 1_000_000, u64::MAX - 5] {
            let high = low.saturating_add(3);
            let expected: Vec<_> = index
                .branches
                .iter()
                .copied()
                .filter(|b| b.low() <= high && b.high() >= low)
                .collect();
            assert_eq!(index.crossing(low, high), expected);
        }

        assert!(Index::default().crossing(0, 10).is_empty());
        assert!(index.crossing(10, 0).is_empty());
    }

    #[test]
    fn collected_branches_match_function_ownership_without_duplicates() {
        let mut program = kirin_core::program::sample();
        let outer = program.functions[0].clone();
        program.functions.push(outer.clone());
        program.functions.reverse();
        let mut expected: Vec<_> = program
            .functions
            .iter()
            .flat_map(|f| super::super::function_branches(&program, f))
            .collect();
        expected.sort_unstable_by_key(|b| (b.low(), b.high(), b.from));
        expected.dedup();
        assert_eq!(Index::new(&program).crossing(0, u64::MAX), expected);
    }
}
