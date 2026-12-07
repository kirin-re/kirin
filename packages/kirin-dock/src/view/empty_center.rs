//! Shows the dock while it has no panels.

use zgui::prelude::*;
use zgui::{component, view};

use crate::model::geometry::Rect;
use crate::view::area::{Area, flag};

/// Shows the host's content while the dock has no panels, and takes dropped tabs.
///
/// The content is often a welcome screen. It is always mounted under the groups and fills the
/// area, and shows its content only while the dock is empty.
#[component]
pub fn EmptyCenter(
    area: Area,
    empty: StoredValue<Option<ChildrenFn>, LocalStorage>,
) -> impl IntoView {
    let dock = area.dock;
    let shown = move || dock.state.with(|s| s.root.is_none());
    let size = area.size;
    let rect = Memo::new(move |_| {
        let (w, h) = size.get();
        Rect {
            x: 0.0,
            y: 0.0,
            w,
            h,
        }
        .css()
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
