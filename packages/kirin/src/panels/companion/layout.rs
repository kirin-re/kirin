//! Heights of the Inventory groups.
//!
//! Heights are computed rather than left to flex layout, so opening and closing animate
//! predictably.
//!
//! Every group has a header. An open group with rows also has a list. Each list gets an equal
//! share of the space left after headers and gaps, up to the height its rows need (water
//! filling).
//!
//! While a group opens or closes, its height moves linearly between its heights in the layouts
//! before and after the change. Its list stays laid out at its open height and is clipped, so
//! nothing inside it squashes. The other groups share the remaining space.

/// Layout input for a single group, described in the state it is moving toward.
#[derive(Clone, Debug, Default)]
pub struct Node {
    /// Height of all rows in the group, or 0 if it has none.
    pub demand: f32,

    /// If true, the group is open or opening.
    pub open: bool,

    /// Animation progress toward `open`, from 0 to 1.
    ///
    /// It is `None` when the group is not animating.
    pub progress: Option<f32>,
}

/// Computed size of a single group.
#[derive(Clone, Debug, PartialEq)]
pub struct Placed {
    /// Height of the group including its header. Content beyond it is clipped.
    pub height: f32,

    /// Height of the list viewport, or 0 if the group shows no list.
    pub list: f32,
}

/// Fixed sizes used by `layout`, in pixels.
pub struct Metrics {
    pub header: f32,

    /// Space between groups.
    pub gap: f32,
}

/// Computes the placement of `nodes` within `available` height.
pub fn layout(nodes: &[Node], available: f32, metrics: &Metrics) -> Vec<Placed> {
    let before = settle(nodes, available, metrics, false);
    let after = settle(nodes, available, metrics, true);
    let moving = |progress: f32, before: &Placed, after: &Placed| {
        before.height + (after.height - before.height) * progress
    };

    // Animating groups take their interpolated heights. The lists of open groups that are not
    // animating share the remaining space.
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
                // The list keeps its open height and is clipped by the group.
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

/// Computes the layout with every animating group at its start state.
///
/// If `end` is true, animating groups are placed at their end state instead.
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

/// Splits `available` equally among lists, capping each list at its demand.
///
/// Shares are whole pixels so rows do not shimmer.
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
        // 3 headers and 2 gaps leave 400 - 72 - 8 = 320 for lists.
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

        // Its list is laid out at its open height throughout, and clipped.
        assert_eq!(middle[0].list, 174.);

        // The other group takes what is left.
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
