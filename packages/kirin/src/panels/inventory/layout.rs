//! Inventory group heights.
//!
//! Kirin computes the heights of the groups of the Inventory itself. With flex layout, opening and
//! closing would animate unpredictably.
//!
//! Every group has a header. An open group with rows also has a list. The lists share the space
//! left over by headers and gaps equally, but no list gets more than its rows need. Space that a
//! short list does not use goes to the others.
//!
//! While a group opens or closes, its height moves linearly from its height in the old layout to
//! its height in the new one. Its list is laid out at full height and clipped so that nothing
//! inside it is squashed. The other groups share the remaining space.

/// Group in the state toward which it is moving.
#[derive(Clone, Debug, Default)]
pub struct Node {
    /// Height needed to show all of the rows of the group. It is zero if the group has no rows.
    pub demand: f32,
    /// If true, the group is open or is opening.
    pub open: bool,
    /// Progress of the animation from 0 at the old layout to 1 at the new one, or `None` if the
    /// group is not animating.
    pub progress: Option<f32>,
}

/// Placement of a group.
#[derive(Clone, Debug, PartialEq)]
pub struct Placed {
    /// Height of the group, including the header. Content past it is clipped.
    pub height: f32,
    /// Height of the list viewport of the group. It is zero if the group has no list.
    pub list: f32,
}

/// Sizes that the layout uses for headers and gaps.
pub struct Metrics {
    /// Height of the header of each group.
    pub header: f32,
    /// Space between groups.
    pub gap: f32,
}

/// Returns the placement of each of `nodes` in `available` height.
pub fn layout(nodes: &[Node], available: f32, metrics: &Metrics) -> Vec<Placed> {
    let before = settle(nodes, available, metrics, false);
    let after = settle(nodes, available, metrics, true);
    let moving = |progress: f32, before: &Placed, after: &Placed| {
        before.height + (after.height - before.height) * progress
    };
    // Animating groups use their interpolated heights. Other open groups share the
    // remaining space.
    let mut space = available - gap_total(nodes, metrics);
    let mut demands = Vec::new();
    for ((node, before), after) in nodes.iter().zip(&before).zip(&after) {
        match node.progress {
            Some(progress) => space -= moving(progress, before, after),
            None => {
                space -= metrics.header;
                if node.open && node.demand > 0. {
                    demands.push(node.demand);
                }
            }
        }
    }
    let mut shares = fill(&demands, space.max(0.)).into_iter();
    nodes
        .iter()
        .zip(before.iter().zip(&after))
        .map(|(node, (before, after))| match node.progress {
            Some(progress) => Placed {
                height: moving(progress, before, after),
                // The list uses its open height while the group moves.
                list: if node.open { after.list } else { before.list },
            },
            None => {
                let list = if node.open && node.demand > 0. {
                    shares.next().unwrap_or(0.)
                } else {
                    0.
                };
                Placed {
                    height: metrics.header + list,
                    list,
                }
            }
        })
        .collect()
}

/// Returns the layout with each animating group at its start (`end` false) or at its end.
fn settle(nodes: &[Node], available: f32, metrics: &Metrics, end: bool) -> Vec<Placed> {
    // An animating group starts in the opposite state.
    let open = |node: &Node| node.demand > 0. && node.open == (end || node.progress.is_none());
    let demands: Vec<f32> = nodes
        .iter()
        .filter(|node| open(node))
        .map(|node| node.demand)
        .collect();
    let space = available - gap_total(nodes, metrics) - nodes.len() as f32 * metrics.header;
    let mut shares = fill(&demands, space.max(0.)).into_iter();
    nodes
        .iter()
        .map(|node| {
            let list = if open(node) {
                shares.next().unwrap_or(0.)
            } else {
                0.
            };
            Placed {
                height: metrics.header + list,
                list,
            }
        })
        .collect()
}

fn gap_total(nodes: &[Node], metrics: &Metrics) -> f32 {
    metrics.gap * nodes.len().saturating_sub(1) as f32
}

/// Returns the share of `available` for each list.
///
/// The lists get equal shares, and no share is larger than its demand. Shares are whole pixels so
/// that rows do not shimmer.
fn fill(demands: &[f32], available: f32) -> Vec<f32> {
    let mut shares = vec![0.; demands.len()];
    let mut order: Vec<usize> = (0..demands.len()).collect();
    order.sort_by(|&a, &b| demands[a].total_cmp(&demands[b]));
    let mut left = available;
    let mut remaining = demands.len();
    for index in order {
        let share = (left / remaining as f32).floor();
        let given = demands[index].min(share).max(0.);
        shares[index] = given;
        left -= given;
        remaining -= 1;
    }
    shares
}

#[cfg(test)]
mod tests {
    use super::*;

    const M: Metrics = Metrics {
        header: 24.,
        gap: 4.,
    };

    fn group(rows: usize, open: bool) -> Node {
        Node {
            demand: rows as f32 * 24.,
            open,
            ..Default::default()
        }
    }

    #[core::prelude::v1::test]
    fn lists_share_equally_up_to_their_rows() {
        // Three headers and two gaps leave 400 - 72 - 8 = 320 for lists.
        let nodes = [group(100, true), group(2, true), group(100, true)];
        let lists: Vec<f32> = layout(&nodes, 400., &M).iter().map(|p| p.list).collect();
        assert_eq!(lists, vec![136., 48., 136.]);
    }

    #[core::prelude::v1::test]
    fn an_animating_group_moves_linearly_and_keeps_its_open_list() {
        let nodes = |progress| {
            let opening = Node {
                progress: Some(progress),
                ..group(100, true)
            };
            [opening, group(100, true)]
        };
        let start = layout(&nodes(0.), 400., &M);
        let middle = layout(&nodes(0.5), 400., &M);
        let end = layout(&nodes(1.), 400., &M);
        assert_eq!(start[0].height, 24.);
        assert_eq!(end[0].height, 24. + 174.);
        assert_eq!(middle[0].height, (start[0].height + end[0].height) / 2.);
        // The list is laid out at its open height throughout and clipped.
        assert_eq!(middle[0].list, 174.);
        // The other group gets the remaining height.
        assert_eq!(middle[0].height + middle[1].height + 4., 400.);
        assert_eq!(end, layout(&[group(100, true), group(100, true)], 400., &M));
    }

    #[core::prelude::v1::test]
    fn a_closing_group_keeps_its_list_until_it_is_closed() {
        let closing = |progress| Node {
            progress: Some(progress),
            ..group(100, false)
        };
        let middle = layout(&[closing(0.5), group(100, true)], 400., &M);
        assert_eq!(middle[0].list, 174.);
        assert!(middle[0].height > 24. && middle[0].height < 198.);
        let end = layout(&[closing(1.), group(100, true)], 400., &M);
        assert_eq!(end[0].height, 24.);
    }

    #[core::prelude::v1::test]
    fn closed_and_empty_groups_are_headers() {
        let placed = layout(&[group(100, false), group(0, true)], 400., &M);
        assert_eq!(placed[0].height, 24.);
        assert_eq!(placed[1].height, 24.);
    }
}
