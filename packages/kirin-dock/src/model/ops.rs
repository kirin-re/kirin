//! Docking operations on a split tree, written as plain transformations of values.
//!
//! The rules, such as what dropping beside a group does and how an empty split folds away, can be
//! read and tested without any view.

use crate::PanelId;
use crate::model::tree::{Group, Node, NodeId, Zone};

/// Where a new group goes beside a node.
///
/// It holds the node, the side, and the share of the room the two groups will have together that
/// the new group takes.
#[derive(Copy, Clone, PartialEq, Debug)]
pub struct Beside {
    pub node: NodeId,
    pub zone: Zone,
    pub share: f64,
}

/// Keeps the panels `keep` accepts and folds away what that empties.
///
/// - A group left empty goes.
/// - A split left with one child is replaced by that child.
/// - A child split running the same way as its parent is merged into it.
///
/// The tree therefore never holds a split that does nothing.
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
            let mut shares = Vec::new();
            for (child, share) in children.into_iter().zip(sizes) {
                match prune(child, keep) {
                    Some(Node::Split {
                        axis: inner,
                        children,
                        sizes,
                        ..
                    }) if inner == axis => {
                        for (child, part) in children.into_iter().zip(sizes) {
                            kept.push(child);
                            shares.push(part * share);
                        }
                    }
                    Some(child) => {
                        kept.push(child);
                        shares.push(share);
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
                    sizes: normalised(&shares),
                }),
            }
        }
    }
}

/// Puts `new` beside a node, on the side and with the share `at` names.
///
/// A split already running that way takes it as one more child, in the node's room. Otherwise the
/// node becomes a split of two. `new` is left in place when there is no such node.
pub fn place_beside(
    node: Node,
    at: Beside,
    new: &mut Option<Group>,
    mint: &mut dyn FnMut() -> NodeId,
) -> Node {
    let Some(axis) = at.zone.axis() else {
        return node;
    };
    let before = at.zone.before();
    if node.id() == at.node
        && let Some(fresh) = new.take()
    {
        let (children, sizes) = if before {
            (
                vec![Node::Group(fresh), node],
                vec![at.share, 1.0 - at.share],
            )
        } else {
            (
                vec![node, Node::Group(fresh)],
                vec![1.0 - at.share, at.share],
            )
        };
        return Node::Split {
            id: mint(),
            axis,
            children,
            sizes,
        };
    }
    let Node::Split {
        id,
        axis: own,
        mut children,
        mut sizes,
    } = node
    else {
        return node;
    };
    let direct = children.iter().position(|c| c.id() == at.node);
    if own == axis
        && let Some(index) = direct
        && let Some(fresh) = new.take()
    {
        let room = sizes[index];
        sizes[index] = room * (1.0 - at.share);
        let index = if before { index } else { index + 1 };
        children.insert(index, Node::Group(fresh));
        sizes.insert(index, room * at.share);
    } else {
        children = children
            .into_iter()
            .map(|c| place_beside(c, at, new, mint))
            .collect();
    }
    Node::Split {
        id,
        axis: own,
        children,
        sizes,
    }
}

/// Shares that add up to one, in the proportions of `shares`.
pub fn normalised(shares: &[f64]) -> Vec<f64> {
    let total: f64 = shares.iter().sum();
    if total <= f64::EPSILON {
        return vec![1.0 / shares.len() as f64; shares.len()];
    }
    shares.iter().map(|s| s / total).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::tree::Axis;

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
            sizes: vec![1.0 / n as f64; n],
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
        assert!((sizes.iter().sum::<f64>() - 1.0).abs() < 1e-9);
        assert!((sizes[0] - 0.5).abs() < 1e-9);
        assert!((sizes[1] - 0.25).abs() < 1e-9);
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
            share: 0.5,
        };
        let tree = place_beside(group(1, &[10]), at, &mut fresh, &mut mint);
        assert!(fresh.is_none());
        let Node::Split {
            id, axis, children, ..
        } = tree
        else {
            panic!("a split")
        };
        assert_eq!((id, axis), (51, Axis::Row));
        assert_eq!(children.iter().map(Node::id).collect::<Vec<_>>(), [2, 1]);
    }

    #[test]
    fn placing_beside_within_a_split_the_same_way_shares_the_room() {
        let mut mint = || 99;
        let tree = split(9, Axis::Row, vec![group(1, &[10]), group(2, &[20])]);
        let mut fresh = Some(Group::new(3, 30));
        let at = Beside {
            node: 2,
            zone: Zone::Right,
            share: 0.5,
        };
        let Node::Split {
            children, sizes, ..
        } = place_beside(tree, at, &mut fresh, &mut mint)
        else {
            panic!("a split")
        };
        assert_eq!(children.iter().map(Node::id).collect::<Vec<_>>(), [1, 2, 3]);
        assert_eq!(sizes, [0.5, 0.25, 0.25]);
    }

    #[test]
    fn placing_beside_across_a_split_nests_one() {
        let mut mint = || 99;
        let tree = split(9, Axis::Row, vec![group(1, &[10]), group(2, &[20])]);
        let mut fresh = Some(Group::new(3, 30));
        let at = Beside {
            node: 2,
            zone: Zone::Bottom,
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
    fn minimum_sizes_follow_the_shares() {
        let tree = Node::Split {
            id: 9,
            axis: Axis::Row,
            children: vec![group(1, &[10]), group(2, &[20])],
            sizes: vec![0.25, 0.75],
        };
        assert!((tree.min_along(Axis::Row) - MIN_WIDE_TIMES_4).abs() < 1e-9);
        assert!((tree.min_along(Axis::Column) - crate::model::tree::MIN_TALL).abs() < 1e-9);
    }

    const MIN_WIDE_TIMES_4: f64 = crate::model::tree::MIN_WIDE * 4.0;

    #[test]
    fn shares_normalise() {
        assert_eq!(normalised(&[1.0, 3.0]), [0.25, 0.75]);
        assert_eq!(normalised(&[0.0, 0.0]), [0.5, 0.5]);
    }
}
