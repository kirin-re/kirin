//! Spatial index of graph nodes and edges.
//!
//! Kirin indexes the nodes and edges of a graph by their rectangles, so that the graph view can
//! find the ones inside a rectangle.
//!
//! `Graph::layout` builds both indexes off the GUI thread. A built index is never changed, and
//! queries only read it.

/// Axis-aligned rectangle from its low corner to its high corner.
#[derive(Clone, Copy, Debug)]
pub(super) struct Rect(pub [f32; 2], pub [f32; 2]);
impl Rect {
    /// Returns `true` if the rectangles overlap or touch.
    fn intersects(self, other: Self) -> bool {
        (0..2).all(|axis| self.0[axis] <= other.1[axis] && self.1[axis] >= other.0[axis])
    }

    fn union(self, other: Self) -> Self {
        Self(
            std::array::from_fn(|axis| self.0[axis].min(other.0[axis])),
            std::array::from_fn(|axis| self.1[axis].max(other.1[axis])),
        )
    }
}

// Tree node with the bounds of everything below it.
#[derive(Clone, Debug)]
struct Branch {
    bounds: Rect,
    kind: Kind,
}

// Leaves contain one item id each, and splits contain the positions of their two children.
#[derive(Clone, Debug)]
enum Kind {
    Leaf(usize),
    Split(usize, usize),
}

/// Rectangle index of item ids. Queries return the items that intersect a rectangle.
#[derive(Clone, Debug, Default)]
pub(super) struct Index {
    /// Tree nodes in preorder. The root is at index 0.
    branches: Vec<Branch>,
}

impl Index {
    /// Builds an index over `items`. Each item is an id and its bounds.
    pub fn new(mut items: Vec<(usize, Rect)>) -> Self {
        let mut index = Self::default();
        if !items.is_empty() {
            index.build(&mut items);
        }
        index
    }

    fn build(&mut self, items: &mut [(usize, Rect)]) -> usize {
        let bounds = items
            .iter()
            .skip(1)
            .fold(items[0].1, |b, item| b.union(item.1));
        let position = self.branches.len();

        self.branches.push(Branch {
            bounds,
            kind: Kind::Leaf(items[0].0),
        });

        if items.len() > 1 {
            // Splits at the median centre along the longer side of the bounds. Each half has the
            // same number of items, so the tree is balanced.
            let axis = usize::from(bounds.1[1] - bounds.0[1] > bounds.1[0] - bounds.0[0]);
            let mid = items.len() / 2;
            items.select_nth_unstable_by(mid, |a, b| {
                (a.1.0[axis] / 2. + a.1.1[axis] / 2.)
                    .total_cmp(&(b.1.0[axis] / 2. + b.1.1[axis] / 2.))
            });
            let (left, right) = items.split_at_mut(mid);
            let left = self.build(left);
            let right = self.build(right);
            self.branches[position].kind = Kind::Split(left, right);
        }

        position
    }

    /// Returns the ids of the items that intersect `bounds` in ascending order.
    pub fn intersecting(&self, bounds: Rect) -> Vec<usize> {
        let mut found = Vec::new();
        if !self.branches.is_empty() {
            self.visit(0, bounds, &mut found);
        }

        // Sorting restores the painting and hit-testing order of the items.
        found.sort_unstable();
        found
    }

    fn visit(&self, index: usize, bounds: Rect, found: &mut Vec<usize>) {
        let branch = &self.branches[index];
        if !branch.bounds.intersects(bounds) {
            return;
        }
        match branch.kind {
            Kind::Leaf(id) => found.push(id),
            Kind::Split(left, right) => {
                self.visit(left, bounds, found);
                self.visit(right, bounds, found);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn queries_match_exhaustive_intersections_including_crossing_edges() {
        let mut items: Vec<_> = (0..10_000)
            .map(|id| {
                let x = (id % 100) as f32 * 30.;
                let y = (id / 100) as f32 * 40.;
                (id, Rect([x, y], [x + 20., y + 25.]))
            })
            .collect();
        items.push((10_000, Rect([-100., 500.], [4000., 500.])));
        let index = Index::new(items.clone());

        for x in [-200., 0., 20., 300., 2000., 4000.] {
            for y in [-100., 0., 25., 499., 500., 3000., 5000.] {
                let bounds = Rect([x, y], [x + 150., y + 100.]);
                let expected: Vec<_> = items
                    .iter()
                    .filter(|(_, b)| b.intersects(bounds))
                    .map(|(id, _)| *id)
                    .collect();
                assert_eq!(index.intersecting(bounds), expected);
            }
        }

        assert!(
            Index::default()
                .intersecting(Rect([0.; 2], [1.; 2]))
                .is_empty()
        );
    }
}
