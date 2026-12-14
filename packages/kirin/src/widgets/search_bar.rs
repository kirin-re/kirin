//! Compact search bar with a search icon.
//!
//! Toolbars and lists use it.

use crate::widgets::{IconProps, icons};
use zgui::prelude::*;
use zgui::reactive::UnsyncCallback;
use zgui_ui::prelude::*;

#[component]
pub fn SearchBar(
    value: RwSignal<String, LocalStorage>,
    #[prop(into)] placeholder: String,
    #[prop(optional)] node_ref: Option<NodeRef>,
    /// Callback that runs on every change after `value` is updated.
    #[prop(optional)]
    on_change: Option<UnsyncCallback<String>>,
    /// Attributes passed on to the input (e.g. key handlers and accessibility attributes).
    #[prop(attrs)]
    attrs: Attrs,
) -> impl IntoView {
    install_stylesheet("kirin-search-bar", include_str!("search_bar.css"));
    let field = node_ref.unwrap_or_default();
    view! {
        InputGroup(class = "kirin-search-bar") {
            InputGroupAddon {
                Icon(icon = icons::SEARCH)
            }
            InputGroupInput(
                value = value,
                on_change = on_change,
                placeholder = placeholder.clone(),
                node_ref = field,
                a11y:label = placeholder.trim_end_matches('…').to_owned(),
                {..attrs}
            )
        }
    }
}
