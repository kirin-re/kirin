//! Inventory groups at their laid-out heights.
//!
//! The Inventory shows its groups at the heights that the layout gives them. Opening and closing a
//! group is animated frame by frame.

use zgui::prelude::*;
use zgui::reactive::RenderEffect;
use zgui::view::FrameHandle;

use super::group::GroupProps;
use super::model::Inventory;
use super::tip::TipBubbleProps;
use super::view::Context;

#[component]
pub fn Sections(context: Context) -> impl IntoView {
    let inventory = context.inventory;
    let area = NodeRef::new();
    // The layout follows the size of the space that the groups share.
    let size = area.observe_content_size();
    let measure = RenderEffect::new(move |_| {
        let scale = area.scale();
        let height = size.get().height.0 / if scale > 0. { scale } else { 1. };
        if (inventory.available.get_untracked() - height).abs() > 0.5 {
            inventory.available.set(height);
        }
    });
    // While a group moves, the layout advances every frame.
    let timers = Timers::current();
    let frame = StoredValue::new_local(None::<FrameHandle>);
    let motion = RenderEffect::new(move |_| {
        let moving = inventory.motion.with(|m| !m.is_empty());
        if moving && let Some(timers) = timers.clone() {
            animate(timers, inventory, frame);
        }
    });
    on_cleanup_local(move || {
        drop(measure);
        drop(motion);
        frame.try_set_value(None);
    });
    view! {
        box(node_ref = context.tip.area, class = "kirin-inventory__area") {
            column(node_ref = area, class = "kirin-inventory__sections") {
                Group(context = context, index = 0_usize)
                Group(context = context, index = 1_usize)
                Group(context = context, index = 2_usize)
                Group(context = context, index = 3_usize)
            }
            TipBubble(tip = context.tip)
        }
    }
}

/// Requests the next frame, unless one is already requested.
///
/// Each frame advances the layout and requests another frame while a group still moves.
fn animate(
    timers: Timers,
    inventory: Inventory,
    frame: StoredValue<Option<FrameHandle>, LocalStorage>,
) {
    if frame.try_with_value(Option::is_some).unwrap_or(true) {
        return;
    }
    let next = timers.clone();
    let handle = timers.request_frame(move |_| {
        if frame.try_set_value(None).is_some() {
            return;
        }
        inventory.tick.update(|t| *t = t.wrapping_add(1));
        if inventory.settle() {
            animate(next, inventory, frame);
        }
    });
    frame.set_value(Some(handle));
}
