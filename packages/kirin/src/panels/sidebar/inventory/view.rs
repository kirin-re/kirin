//! Inventory panel view.
//!
//! The Inventory panel shows the filter and then either the groups or a message that explains why
//! there are none.

use std::rc::Rc;

use crate::widgets::icons;
use crate::widgets::panel_state::{EmptyStateProps, LoadingProps};
use crate::widgets::source_menu::SourceToggleProps;
use zgui::prelude::*;
use zgui::reactive::UnsyncCallback;

use super::arrange::{Arranged, arrange};
use super::model::Inventory;
use super::sections::SectionsProps;
use super::tip::Tip;
use crate::panels::sidebar::actions;
use crate::panels::sidebar::companion::Companion;
use crate::state::reactive::local_memo;
use crate::widgets::filter::FilterProps;

/// Row or subgroup header whose context menu is open.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MenuTarget {
    Entry {
        category: kirin_app::inventory::Category,
        address: u64,
        function: bool,
    },
    Subgroup {
        category: kirin_app::inventory::Category,
    },
}

/// State that the parts of the Inventory view read.
#[derive(Copy, Clone)]
pub struct Context {
    pub companion: Companion,
    pub inventory: Inventory,
    /// Layout of the groups. It is computed again every frame while a group moves.
    pub arranged: ReadSignal<Rc<Arranged>, LocalStorage>,
    /// Window that contains the panel. Forms and toasts use it.
    pub here: StoredValue<Option<WindowHandle>, LocalStorage>,
    /// Row or header whose context menu is open, or `None` if no menu is open.
    pub menu: RwSignal<Option<MenuTarget>, LocalStorage>,
    /// Tooltip that all rows use.
    pub tip: Tip,
}

impl Context {
    pub fn here(self) -> Option<WindowHandle> {
        self.here.get_value()
    }

    /// Goes to `address` in the followed view. If `function` is true, the whole function is
    /// selected.
    pub fn navigate(self, address: u64, function: bool) {
        if let Some(context) = self.companion.bound.context() {
            actions::go(&context, address, function);
        }
    }
}

/// Body that the panel shows.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Body {
    Indexing,
    NoMatches,
    Groups,
}

#[component]
pub fn InventoryView(companion: Companion) -> impl IntoView {
    let inventory = companion
        .inventory
        .expect("the Inventory panel has an Inventory model");
    let arranged = local_memo(move || Rc::new(arrange(inventory)));
    let context = Context {
        companion,
        inventory,
        arranged,
        here: StoredValue::new_local(try_use_window()),
        menu: RwSignal::new_local(None),
        tip: Tip::new(),
    };
    let body = local_memo(move || {
        let indexed = inventory.grouped.with(|g| !g.entries.is_empty());
        if inventory.loading.get() && !indexed {
            Body::Indexing
        } else if !indexed && inventory.filtering() {
            Body::NoMatches
        } else {
            Body::Groups
        }
    });
    // Enter in the filter navigates to the first visible entry. Enter does nothing while a rebuild
    // runs so that the rows match the filter.
    let on_key = move |ev: &mut EventCx<'_, events::KeyDown>| {
        if ev.key != Key::Named(NamedKey::Enter) || !ev.modifiers.is_empty() {
            return;
        }
        if inventory.loading.get_untracked() {
            return;
        }
        let collapsed = inventory.active_collapsed_untracked().get_untracked();
        let first = inventory
            .grouped
            .with_untracked(|g| g.first_navigation(&collapsed));
        if let Some((address, function)) = first {
            ev.prevent_default();
            context.navigate(address, function);
        }
    };
    let bound = companion.bound;
    let source = Signal::derive_local(move || bound.source_state());
    view! {
        row(class = "kirin-companion__bar") {
            Filter(value = inventory.query, placeholder = "Filter Inventory…", on:key_down = on_key)
            SourceToggle(state = source, on_change = UnsyncCallback::new(move |mode| bound.apply(mode)))
        }
        {move || match body.get() {
            Body::Indexing => AnyView::new(view! { Loading(title = "Indexing program…".to_owned()) }),
            Body::NoMatches => AnyView::new(view! {
                EmptyState(
                    icon = icons::SEARCH,
                    title = "No matches".to_owned(),
                    detail = Signal::stored_local("Try a different name or address.".to_owned())
                )
            }),
            Body::Groups => AnyView::new(view! { Sections(context = context) }),
        }}
    }
}
