//! The tab search of a group, which works like a browser's: a chevron opens a search over the
//! group's tabs.
//!
//! Tabs are listed with the most recently used first, and each can be closed from its row.

use zgui::prelude::*;
use zgui::{component, view};
use zgui_ui::prelude::*;
use zgui_ui_icons::prelude::*;
use zgui_ui_icons::set::chevron::CHEVRON_DOWN;

use crate::PanelId;
use crate::dock::Dock;
use crate::model::tree::NodeId;
use crate::view::area::Area;
use crate::view::search_row::SearchRowProps;

/// Shows the chevron of group `id` and the search it opens.
#[component]
pub fn TabSearch(area: Area, id: NodeId) -> impl IntoView {
    let dock = area.dock;
    let open = RwSignal::new_local(false);

    view! {
        Popover(open = open) {
            PopoverTrigger(
                variant = ButtonVariant::Ghost,
                size = ButtonSize::IconXs,
                class = "kd-control",
                a11y:label = "Search tabs"
            ) {
                Icon(icon = CHEVRON_DOWN, size = IconSize::Sm)
            }
            PopoverContent(class = "kd-search") {
                Command {
                    CommandInput(placeholder = "Search tabs", label = "Search tabs")
                    CommandList {
                        for panel in move || ordered(dock, id), key = |p: &PanelId| *p {
                            SearchRow(area = area, group = id, panel = panel, open = open)
                        }
                        CommandEmpty {"No tab matches this search."}
                    }
                }
            }
        }
    }
}

/// Returns the tabs of group `id` in the order the search lists them.
///
/// The shown tab comes first, followed by the others in order of recent use, and then any remaining
/// tabs in tab bar order.
fn ordered(dock: Dock, id: NodeId) -> Vec<PanelId> {
    let tabs = dock.tabs_in(id);
    let shown = dock.arranged.with(|a| a.group(id).map(|g| g.active));
    let mut out: Vec<PanelId> = Vec::new();
    for panel in shown.into_iter().chain(dock.recent()) {
        if tabs.contains(&panel) && !out.contains(&panel) {
            out.push(panel);
        }
    }
    let rest: Vec<PanelId> = tabs.into_iter().filter(|p| !out.contains(p)).collect();
    out.extend(rest);
    out
}
