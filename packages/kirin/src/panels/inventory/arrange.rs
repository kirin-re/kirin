//! Layout of the Inventory groups for the current frame.
//!
//! Each group is assigned the rows of its list and a height.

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
    /// List rows for each group. The rows for Symbols include its subgroup headers.
    pub items: [Rc<Items>; 4],
    /// Height needed by each group's rows.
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
    // Symbols is a single list. Each subgroup's header is followed by its entries unless the
    // subgroup is collapsed. All rows share one height. While a subgroup opens or closes, it shows
    // as many rows as fit in the available height; the last shown row is partly visible, and rows
    // below it shift up by the hidden portion of that row.
    let reach = (available / ROW).ceil().max(0.) as usize + 1;
    let mut symbols = Items::new(grouped.0.clone());
    let mut shift = 0.;
    for category in SYMBOLS {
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
                count: entries.len(),
                closed,
            }),
            shown.min(entries.len()),
            shift,
        );
        shift += hidden;
    }
    let symbol_hidden = shift;
    // Offset the end of the list by the total subgroup shift.
    symbols.finish(shift);
    let mut symbols = Some(symbols);
    let items: [Rc<Items>; 4] = GROUPS.map(|category| {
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
        .map(|(&category, items)| {
            let (closed, openness) = inventory.state(category);
            let hidden = if category == Category::Symbols {
                symbol_hidden
            } else {
                0.
            };
            Node {
                demand: items.len() as f32 * ROW - hidden,
                open: !closed,
                // Openness is how far open the group is. Progress runs from 0 at the old layout to 1 at
                // the target layout.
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
    let totals = GROUPS.map(|category| {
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
