//! The tab search of a tab group, like a browser's: a chevron at the end of
//! the bar opens a search over the group's tabs, most recently used first,
//! each closable from its row.
use crate::widgets::search_popover::{self, Entry};
use gpui_kit::{
    component::{
        IconName, Sizable,
        button::{Button, ButtonVariants},
        dock::*,
    },
    *,
};

/// The chevron and its search, for a group of at least two tabs.
pub fn button(group: &TabGroupContext, window: &mut Window, cx: &mut App) -> AnyElement {
    let shown: Vec<usize> = group
        .panels()
        .iter()
        .enumerate()
        .filter(|(_, p)| p.visible(cx))
        .map(|(ix, _)| ix)
        .collect();
    // Recently used first, as a browser's tab search lists them.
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
