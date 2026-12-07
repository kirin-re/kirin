//! Works out where the Inventory's groups go in the current frame: the rows of each group's list
//! and the group's height.

use std::rc::Rc;

use kirin_app::inventory::Category;
use zgui::prelude::*;

use super::grouped::{GROUPS, SYMBOLS};
use super::items::{Item, Items};
use super::layout::{self, Metrics, Node, Placed};
use super::model::{GAP, Inventory, ROW};

/// The groups, in [`GROUPS`] order.
#[derive(PartialEq)]
pub struct Arranged {
    /// Each group's list: Symbols' with its subgroup headers.
    pub items: [Rc<Items>; 4],
    /// The height each group's rows need.
    pub demand: [f32; 4],
    pub placed: Vec<Placed>,
    /// The count each header shows: Symbols counts each address once.
    pub totals: [usize; 4],
}

/// Returns the current layout of the groups.
///
/// While a group opens or closes, the result changes every frame.
pub fn arrange(inventory: Inventory) -> Arranged {
    let grouped = inventory.grouped.get();
    let available = inventory.available.get();
    // Symbols is one list: each subgroup's header, then its entries unless it is collapsed. Its
    // rows share one height, so a subgroup opening or closing shows its first rows (no more than
    // fit), the last one partly, and what follows is drawn that much higher.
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
    // One more, for the end of the list.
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
                // Openness is how open it is; progress is toward its state.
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
