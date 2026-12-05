//! Tab search for a tab group, like the tab search in a browser.
//!
//! A chevron at the end of the tab bar opens a search over the tabs of the group, most
//! recently used first. Each tab can be closed from its row.

use crate::widgets::search_popover::{self, Entry};
use gpui_kit::{
    component::{
        IconName, Sizable,
        button::{Button, ButtonVariants},
        dock::*,
    },
    *,
};

/// Creates the chevron button and its tab search for a group of at least two tabs.
pub fn button(group: &TabGroupContext, window: &mut Window, cx: &mut App) -> AnyElement {
    let shown: Vec<usize> = group
        .panels()
        .iter()
        .enumerate()
        .filter(|(_, p)| p.visible(cx))
        .map(|(ix, _)| ix)
        .collect();
    // Lists recently used tabs first, like the tab search in a browser.
    let recent = super::tabs::recent(cx);
    let id_of = |ix: usize| group.panels()[ix].panel_id(cx);
    let mut order: Vec<usize> = recent
        .iter()
        .filter_map(|id| shown.iter().copied().find(|&ix| id_of(ix) == *id))
        .collect();
    let rest: Vec<usize> = shown
        .iter()
        .copied()
        .filter(|ix| !order.contains(ix))
        .collect();
    order.extend(rest);
    let entries = order
        .into_iter()
        .map(|index| {
            let panel = &group.panels()[index];
            let id = panel.panel_id(cx);
            let pick_group = group.clone();
            Entry::new(
                id.as_u64(),
                super::tabs::label(panel, cx),
                move |window, cx| super::tabs::activate(&pick_group, index, window, cx),
            )
            .detail(super::tabs::detail(panel, cx))
            .checked(index == group.active_ix())
            .close(move |window, cx| super::tabs::close(id, window, cx))
        })
        .collect();
    let node = group.node().as_u64();
    search_popover::render(
        search_popover::Options {
            id: ("tab-search", node).into(),
            anchor: Anchor::TopRight,
            placeholder: "Search tabs",
            empty: "No tab matches this search.",
            close_label: "Close tab",
        },
        Button::new(("tab-search-button", node))
            .xsmall()
            .ghost()
            .icon(IconName::ChevronDown)
            .tab_stop(false)
            .accessibility_label("Search tabs")
            .tooltip("Search tabs"),
        entries,
        window,
        cx,
    )
}
