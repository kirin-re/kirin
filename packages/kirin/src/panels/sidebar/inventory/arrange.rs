//! Inventory group arrangement.
//!
//! For the current frame, Kirin computes the layout of the groups of the Inventory. Each group gets
//! the rows of its list and a height.

use std::rc::Rc;

use kirin_app::inventory::Category;
use zgui::prelude::*;

use super::grouped::{GROUPS, SYMBOLS};
use super::items::{Item, Items};
use super::layout::{self, Metrics, Node, Placed};
use super::model::{GAP, Inventory, ROW};

/// Layout of the groups in [`GROUPS`] order.
#[derive(PartialEq)]
pub struct Arranged {
    /// Rows of the list of each group. The rows of Symbols include its subgroup headers.
    pub items: [Rc<Items>; 4],
    /// Height that the rows of each group need.
    pub demand: [f32; 4],
    /// Placement of each group.
    pub placed: Vec<Placed>,
    /// Count that each header shows. Symbols counts each address once.
    pub totals: [usize; 4],
}

/// Returns the layout of the groups for the current frame.
///
/// While a group opens or closes, the layout changes every frame.
pub fn arrange(inventory: Inventory) -> Arranged {
    let grouped = inventory.grouped.get();
    let available = inventory.available.get();
    // Symbols is one list. The header of each subgroup is followed by its entries, unless the
    // subgroup is collapsed. The rows have one height. While a subgroup opens or closes, it shows
    // as many of its rows as fit in the available height. The last shown row is partly visible. The
    // rows after it move up by the hidden part of that row.
    let reach = (available / ROW).ceil().max(0.) as usize + 1;
    let mut symbols = Items::new(grouped.0.clone());
    let mut shift = 0.;
    for &(category, title) in &SYMBOLS {
        let entries = grouped.entries(category);
        let (closed, openness) = inventory.state(category);
        let (shown, hidden) = match openness {
            Some(open) => {
                let rows = open * entries.len().min(reach) as f32;
                let whole = rows.ceil();
                (whole as usize, (whole - rows) * ROW)
            }
            None if closed => (0, 0.),
            None => (entries.len(), 0.),
        };
        symbols.push(
            category,
            Some(Item::Header {
                category,
                title,
                count: entries.len(),
                closed,
            }),
            shown.min(entries.len()),
            shift,
        );
        shift += hidden;
    }
    let symbol_hidden = shift;
    // The end of the list is offset by the total shift of the subgroups.
    symbols.finish(shift);
    let mut symbols = Some(symbols);
    let items: [Rc<Items>; 4] = GROUPS.map(|(category, _)| {
        Rc::new(if category == Category::Symbols {
            symbols.take().expect("Symbols is listed once")
        } else {
            let mut items = Items::new(grouped.0.clone());
            items.push(category, None, grouped.entries(category).len(), 0.);
            items
        })
    });
    let nodes: Vec<Node> = GROUPS
        .iter()
        .zip(&items)
        .map(|(&(category, _), items)| {
            let (closed, openness) = inventory.state(category);
            let hidden = if category == Category::Symbols {
                symbol_hidden
            } else {
                0.
            };
            Node {
                demand: items.len() as f32 * ROW - hidden,
                open: !closed,
                // Openness is how far the group is open. Progress runs from 0 at the old layout to
                // 1 at the layout to which the group moves.
                progress: openness.map(|open| if closed { 1. - open } else { open }),
            }
        })
        .collect();
    let placed = layout::layout(
        &nodes,
        available,
        &Metrics {
            header: ROW,
            gap: GAP,
        },
    );
    let totals = GROUPS.map(|(category, _)| {
        if category == Category::Symbols {
            grouped.symbols
        } else {
            grouped.entries(category).len()
        }
    });
    Arranged {
        demand: [0, 1, 2, 3].map(|i| nodes[i].demand),
        items,
        placed,
        totals,
    }
}
