//! A compact filter field with a search icon at its start, for toolbars and lists.

use crate::widgets::{IconProps, icons};
use zgui::prelude::*;
use zgui::reactive::UnsyncCallback;
use zgui_ui::prelude::*;

#[component]
pub fn Filter(
    value: RwSignal<String, LocalStorage>,
    #[prop(into)] placeholder: String,
    #[prop(optional)] node_ref: Option<NodeRef>,
    /// Runs on every change, after `value` is updated.
    #[prop(optional)]
    on_change: Option<UnsyncCallback<String>>,
    /// Attributes passed on to the input, such as key handlers and accessibility attributes.
    #[prop(attrs)]
    attrs: Attrs,
) -> impl IntoView {
    install_stylesheet("kirin-filter", include_str!("filter.css"));
    let field = node_ref.unwrap_or_default();
    view! {
        InputGroup(class = "kirin-filter") {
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
