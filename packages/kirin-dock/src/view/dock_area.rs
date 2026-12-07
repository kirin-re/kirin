//! Shows a dock.

use std::rc::Rc;

use zgui::prelude::*;
use zgui::reactive::RenderEffect;
use zgui::{component, view};

use crate::PanelId;
use crate::dock::Dock;
use crate::host::DockHost;
use crate::model::geometry::DividerKey;
use crate::model::tree::NodeId;
use crate::view::area::{Area, flag};
use crate::view::body::PanelBodyProps;
use crate::view::drag_ghost::DragGhostProps;
use crate::view::drop_overlay::DropOverlayProps;
use crate::view::empty_center::EmptyCenterProps;
use crate::view::frame::GroupFrameProps;
use crate::view::splitter::SplitterProps;

/// Name under which the area's style rules are installed.
const SHEET: &str = "kirin-dock";

/// Shows `dock` with its group frames, panel content, dividers and drag feedback.
///
/// Everything is positioned absolutely from the layout, in flat keyed lists. A layout change moves
/// elements rather than rebuilding them, so a panel moved to another group or side dock keeps its
/// view and slides into place.
///
/// The area fills its container, which must give it a size. `empty` fills the center while it has
/// no panels. When `responsive` is true, which is the default, the side docks collapse as the
/// window gets narrower (see [`Dock::adapt`]). A detached window's dock may want to turn this off.
#[component]
pub fn DockArea(
    /// The dock to show.
    dock: Dock,
    /// Supplies the names, views and actions of the dock's panels.
    host: Rc<DockHost>,
    /// Controls whether the side docks collapse as the window narrows.
    #[prop(default = true)]
    responsive: bool,
    /// Content shown in the center while it has no panels.
    #[prop(optional)]
    empty: Option<ChildrenFn>,
    /// Classes merged after the area's own.
    #[prop(into, optional)]
    class: Classes,
    /// Anything else the caller forwarded.
    #[prop(attrs)]
    attrs: Attrs,
) -> impl IntoView {
    install_stylesheet(SHEET, include_str!("../dock.css"));
    dock.set_host(host);
    let area = Area::new(dock);
    dock.set_area(Some(area));
    on_cleanup_local(move || {
        if dock.area().is_some_and(|a| a.field == area.field) {
            dock.set_area(None);
        }
    });
    let empty = StoredValue::new_local(empty);

    if responsive && let Some(size) = area.window {
        let adapt = RenderEffect::new(move |_| dock.adapt(size.get().0));
        on_cleanup_local(move || drop(adapt));
    }

    // Placed elements glide when the layout changes, and follow a resize at once.
    let glide_on = RenderEffect::new(move |seen: Option<()>| {
        dock.state.with(|_| ());
        if seen.is_some() && !area.glide.get_untracked() {
            area.glide.set(true);
        }
    });
    let glide_off = RenderEffect::new(move |seen: Option<()>| {
        area.size.with(|_| ());
        if seen.is_some() && area.glide.get_untracked() {
            area.glide.set(false);
        }
    });
    on_cleanup_local(move || drop((glide_on, glide_off)));

    // Escape reaches the area during a drag wherever the focus is, also with none.
    let field = area.field;
    let shortcut = RenderEffect::new(move |previous: Option<Option<WindowShortcut>>| {
        drop(previous);
        field.get();
        area.drag
            .with(Option::is_some)
            .then(|| field.window_shortcut())
            .flatten()
    });
    on_cleanup_local(move || drop(shortcut));

    let dragging = move || flag(area.drag.with(Option::is_some));

    view! {
        box(
            node_ref = area.field,
            class = "kd-area",
            attr:data-glide = move || flag(area.glide.get() && !area.gesture.get()),
            attr:data-dragging = dragging,
            on:key_down = move |ev| {
                if ev.key == Key::Named(NamedKey::Escape) && area.cancel_drag() {
                    ev.prevent_default();
                    ev.stop_propagation();
                }
            },
            {..attrs},
            class = class
        ) {
            EmptyCenter(area = area, empty = empty)
            for item in move || items(dock), key = |item: &Item| *item {
                {match item {
                    Item::Frame(id) => AnyView::new(view! { GroupFrame(area = area, id = id) }),
                    Item::Body(panel) => AnyView::new(view! { PanelBody(area = area, panel = panel) }),
                }}
            }
            for key in move || dividers(dock), key = |key: &DividerKey| *key {
                Splitter(area = area, key = key)
            }
            DropOverlay(area = area)
            DragGhost(area = area)
        }
    }
}

/// Returns each group's frame followed by its panel bodies, in reading order.
///
/// This makes Tab move through one group's tab bar and panel before going to the next group.
fn items(dock: Dock) -> Vec<Item> {
    dock.arranged.with(|a| {
        let mut out = Vec::new();
        for group in &a.groups {
            out.push(Item::Frame(group.id));
            out.extend(group.tabs.iter().map(|p| Item::Body(*p)));
        }
        out
    })
}

/// Returns every divider.
fn dividers(dock: Dock) -> Vec<DividerKey> {
    dock.arranged
        .with(|a| a.dividers.iter().map(|d| d.key).collect())
}

#[derive(Copy, Clone, PartialEq, Eq, Hash, Debug)]
enum Item {
    Frame(NodeId),
    Body(PanelId),
}
