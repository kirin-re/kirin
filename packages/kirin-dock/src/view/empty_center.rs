//! Shows the center while it has no panels.

use zgui::prelude::*;
use zgui::{component, view};

use crate::view::area::{Area, flag};

/// Shows the host's content in the center while it has no panels, and takes dropped tabs.
///
/// The content is often a welcome screen. It is always mounted under the groups, and shows its
/// content only while the center is empty.
#[component]
pub fn EmptyCenter(
    area: Area,
    empty: StoredValue<Option<ChildrenFn>, LocalStorage>,
) -> impl IntoView {
    let dock = area.dock;
    let shown = move || dock.state.with(|s| s.center.is_none());
    let size = area.size;
    let rect = Memo::new(move |_| {
        let size = size.get();
        dock.arranged.with(|a| a.center.css(size))
    });
    let side = move |edge: usize| Some(rect.with(|r| r[edge].clone()));
    let content = move || {
        shown()
            .then(|| empty.with_value(|e| e.as_ref().map(ChildrenFn::view)))
            .flatten()
    };

    view! {
        column(
            node_ref = area.empty,
            class = "kd-empty",
            attr:data-shown = move || flag(shown()),
            style:left = move || side(0),
            style:top = move || side(1),
            style:width = move || side(2),
            style:height = move || side(3)
        ) {
            {content}
        }
    }
}
