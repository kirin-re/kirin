//! Content of a sidebar list row, shared by the Inventory and the Types window.
//!
//! The row lays out an optional colored icon, an optional muted kind, and the name. A muted value
//! ends the row, such as an address or a size.

use crate::widgets::IconProps;
use zgui::prelude::*;

/// Shows the content of a sidebar row, which is an optional icon and kind, a name, and a trailing
/// value.
///
/// `icon` pairs an icon with a CSS class that colors it. The caller's stylesheet sets that class's
/// `color` from a theme token. `mono_name` sets the name in the code font.
#[component]
pub fn SidebarRow(
    #[prop(optional)] icon: Option<(&'static str, &'static str)>,
    #[prop(into, optional)] kind: Option<Signal<String, LocalStorage>>,
    #[prop(into)] name: Signal<String, LocalStorage>,
    #[prop(default = false)] mono_name: bool,
    #[prop(into)] trailing: Signal<String, LocalStorage>,
) -> impl IntoView {
    install_stylesheet("kirin-sidebar-row", include_str!("sidebar_row.css"));
    view! {
        row(class = "kirin-sidebar-row") {
            {icon.map(|(icon, class)| AnyView::new(view! {
                Icon(icon = icon, class = format!("kirin-sidebar-row-icon {class}"))
            }))}
            {kind.map(|kind| AnyView::new(view! { text(class = "kirin-sidebar-row-kind") {{move || kind.get()}} }))}
            text(class = "kirin-sidebar-row-name kirin-ellipsis", class:kirin-mono = mono_name) {{move || name.get()}}
            text(class = "kirin-sidebar-row-trailing kirin-mono kirin-ellipsis") {{move || trailing.get()}}
        }
    }
}
