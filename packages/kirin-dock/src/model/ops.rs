//! Docking operations on a split tree, written as plain transformations of values.
//!
//! The rules, such as what dropping beside a group does and how an empty split folds away, can be
//! read and tested without any view.

use crate::PanelId;
use crate::model::tree::{Group, Node, NodeId, Zone, fit};

/// Where a new group goes beside a node.
///
/// It holds the node, the side, the node's length in CSS pixels along the new split, and the share
/// of that length the new group takes.
#[derive(Copy, Clone, PartialEq, Debug)]
pub struct Beside {
    pub node: NodeId,
    pub zone: Zone,
    pub room: f64,
    pub share: f64,
}

/// Keeps the panels `keep` accepts and folds away what that empties.
///
/// - A group left empty goes.
/// - A split left with one child is replaced by that child.
/// - A child split running the same way as its parent is merged into it.
///
/// The tree therefore never holds a split that does nothing. A merged split's children are fitted
/// to its length. The room of a child that goes is given out when the layout is next fitted to the
/// dock's size.
pub fn prune(node: Node, keep: &impl Fn(PanelId) -> bool) -> Option<Node> {
    match node {
        Node::Group(mut group) => {
            group.retain(keep);
            (!group.tabs.is_empty()).then_some(Node::Group(group))
        }
        Node::Split {
            id,
            axis,
            children,
            sizes,
        } => {
            let mut kept = Vec::new();
            let mut lengths = Vec::new();
            for (child, length) in children.into_iter().zip(sizes) {
                match prune(child, keep) {
                    Some(Node::Split {
                        axis: inner,
                        children,
                        sizes,
                        ..
                    }) if inner == axis => {
                        let mins: Vec<f64> = children.iter().map(|c| c.min_along(axis)).collect();
                        lengths.extend(fit(&sizes, &mins, length));
                        kept.extend(children);
                    }
                    Some(child) => {
                        kept.push(child);
                        lengths.push(length);
                    }
                    None => {}
                }
            }
            match kept.len() {
                0 => None,
                1 => kept.pop(),
                _ => Some(Node::Split {
                    id,
                    axis,
                    children: kept,
                    sizes: lengths,
                }),
            }
        }
    }
}

/// Replaces the node that `at` names with a split of it and `new`, on the side `at` names.
///
/// `new` is left in place when there is no such node. The result may hold a split inside one
/// running the same way, which [`prune`] merges.
pub fn place_beside(
    node: Node,
    at: Beside,
    new: &mut Option<Group>,
    mint: &mut dyn FnMut() -> NodeId,
) -> Node {
    let Some(axis) = at.zone.axis() else {
        return node;
    };
    if node.id() == at.node
        && let Some(fresh) = new.take()
    {
        let (theirs, ours) = (at.room * at.share, at.room * (1.0 - at.share));
        let (children, sizes) = if at.zone.before() {
            (vec![Node::Group(fresh), node], vec![theirs, ours])
        } else {
            (vec![node, Node::Group(fresh)], vec![ours, theirs])
        };
        return Node::Split {
            id: mint(),
            axis,
            children,
            sizes,
        };
    }
    match node {
        Node::Split {
            id,
            axis,
            children,
            sizes,
        } => Node::Split {
            id,
            axis,
            children: children
                .into_iter()
                .map(|c| place_beside(c, at, new, mint))
                .collect(),
            sizes,
        },
        group => group,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::tree::{Axis, MIN_TALL, MIN_WIDE};

    fn group(id: NodeId, tabs: &[PanelId]) -> Node {
        Node::Group(Group {
            id,
            tabs: tabs.to_vec(),
            active: tabs[0],
        })
    }

    fn split(id: NodeId, axis: Axis, children: Vec<Node>) -> Node {
        let n = children.len();
        Node::Split {
            id,
            axis,
            children,
            sizes: vec![100.0; n],
        }
    }

    #[test]
    fn prune_drops_empty_groups_and_folds_single_children() {
        let tree = split(9, Axis::Row, vec![group(1, &[10]), group(2, &[20, 21])]);
        let pruned = prune(tree, &|p| p != 10).unwrap();
        assert_eq!(pruned, group(2, &[20, 21]));
    }

    #[test]
    fn prune_merges_a_child_split_running_the_same_way() {
        let inner = split(
            8,
            Axis::Column,
            vec![
                group(2, &[20]),
                split(7, Axis::Row, vec![group(3, &[30]), group(4, &[40])]),
            ],
        );
        let tree = split(9, Axis::Row, vec![group(1, &[10]), inner]);
        // Removing 20 leaves the inner column with one child, the row 7, which joins row 9.
        let pruned = prune(tree, &|p| p != 20).unwrap();
        let Node::Split {
            id,
            children,
            sizes,
            ..
        } = pruned
        else {
            panic!("a split")
        };
        assert_eq!(id, 9);
        assert_eq!(children.iter().map(Node::id).collect::<Vec<_>>(), [1, 3, 4]);
        assert_eq!(sizes, [100.0, 100.0, 100.0]);
    }

    #[test]
    fn prune_of_everything_is_none() {
        assert_eq!(prune(group(1, &[10]), &|_| false), None);
    }

    #[test]
    fn active_tab_falls_to_its_neighbour() {
        let mut g = Group {
            id: 1,
            tabs: vec![1, 2, 3],
            active: 3,
        };
        g.retain(&|p| p != 3);
        assert_eq!(g.active, 2);
        g.insert(7, Some(0));
        assert_eq!((g.tabs.as_slice(), g.active), ([7, 1, 2].as_slice(), 7));
        g.insert(1, None);
        assert_eq!(g.tabs, [7, 2, 1]);
    }

    #[test]
    fn placing_beside_a_lone_group_makes_a_split() {
        let mut next = 50;
        let mut mint = || {
            next += 1;
            next
        };
        let mut fresh = Some(Group::new(2, 20));
        let at = Beside {
            node: 1,
            zone: Zone::Left,
            room: 400.0,
            share: 0.25,
        };
        let tree = place_beside(group(1, &[10]), at, &mut fresh, &mut mint);
        assert!(fresh.is_none());
        let Node::Split {
            id,
            axis,
            children,
            sizes,
        } = tree
        else {
            panic!("a split")
        };
        assert_eq!((id, axis), (51, Axis::Row));
        assert_eq!(children.iter().map(Node::id).collect::<Vec<_>>(), [2, 1]);
        assert_eq!(sizes, [100.0, 300.0]);
    }

    #[test]
    fn placing_beside_within_a_split_the_same_way_shares_the_room_once_pruned() {
        let mut mint = || 99;
        let tree = split(9, Axis::Row, vec![group(1, &[10]), group(2, &[20])]);
        let mut fresh = Some(Group::new(3, 30));
        let at = Beside {
            node: 2,
            zone: Zone::Right,
            room: 100.0,
            share: 0.5,
        };
        let placed = place_beside(tree, at, &mut fresh, &mut mint);
        let Some(Node::Split {
            children, sizes, ..
        }) = prune(placed, &|_| true)
        else {
            panic!("a split")
        };
        assert_eq!(children.iter().map(Node::id).collect::<Vec<_>>(), [1, 2, 3]);
        assert_eq!(sizes, [100.0, 50.0, 50.0]);
    }

    #[test]
    fn placing_beside_across_a_split_nests_one() {
        let mut mint = || 99;
        let tree = split(9, Axis::Row, vec![group(1, &[10]), group(2, &[20])]);
        let mut fresh = Some(Group::new(3, 30));
        let at = Beside {
            node: 2,
            zone: Zone::Bottom,
            room: 600.0,
            share: 0.5,
        };
        let Node::Split { children, .. } = place_beside(tree, at, &mut fresh, &mut mint) else {
            panic!("a split")
        };
        assert!(matches!(
            &children[1],
            Node::Split {
                id: 99,
                axis: Axis::Column,
                ..
            }
        ));
    }

    #[test]
    fn a_split_needs_the_minimums_of_its_children_together() {
        let tree = split(9, Axis::Row, vec![group(1, &[10]), group(2, &[20])]);
        assert_eq!(tree.min_along(Axis::Row), 2.0 * MIN_WIDE);
        assert_eq!(tree.min_along(Axis::Column), MIN_TALL);
    }

    #[test]
    fn the_longest_child_takes_growth_and_gives_up_room_first() {
        let mins = [100.0, 100.0, 100.0];
        assert_eq!(
            fit(&[200.0, 600.0, 400.0], &mins, 1400.0),
            [200.0, 800.0, 400.0]
        );
        assert_eq!(
            fit(&[200.0, 600.0, 400.0], &mins, 900.0),
            [200.0, 300.0, 400.0]
        );
        // The longest stops at its minimum and the next longest gives up the rest.
        assert_eq!(
            fit(&[200.0, 600.0, 400.0], &mins, 500.0),
            [200.0, 100.0, 200.0]
        );
        // Too small for every minimum: each child keeps its minimum.
        assert_eq!(
            fit(&[200.0, 600.0, 400.0], &mins, 200.0),
            [100.0, 100.0, 100.0]
        );
    }

    #[test]
    fn fitting_reaches_into_nested_splits() {
        let mut tree = Node::Split {
            id: 9,
            axis: Axis::Row,
            children: vec![
                group(1, &[10]),
                Node::Split {
                    id: 8,
                    axis: Axis::Column,
                    children: vec![group(2, &[20]), group(3, &[30])],
                    sizes: vec![500.0, 300.0],
                },
            ],
            sizes: vec![300.0, 900.0],
        };
        tree.fit((1000.0, 1000.0));
        let Node::Split {
            children, sizes, ..
        } = &tree
        else {
            panic!("a split")
        };
        assert_eq!(sizes, &[300.0, 700.0]);
        assert!(matches!(&children[1], Node::Split { sizes, .. } if sizes == &[700.0, 300.0]));
    }
}
