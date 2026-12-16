//! Shared graph zoom and overview controls.

use kirin_app::keybindings::COMMAND_KEY;
use zgui::prelude::*;
use zgui::reactive::UnsyncCallback;
use zgui_ui::prelude::*;

use super::camera::{MAX_SCALE, MIN_SCALE};
use super::viewport::GraphViewport;
use crate::widgets::controls::ToolButtonProps;
use crate::widgets::{IconProps, icons};

/// Shared fit, center, zoom, and overview buttons for a graph toolbar.
#[component]
pub fn GraphToolbar(
    viewport: GraphViewport,
    #[prop(into)] fit_label: String,
    #[prop(into)] center_label: String,
    on_fit: UnsyncCallback<()>,
    on_center: UnsyncCallback<()>,
) -> impl IntoView {
    let scale = Memo::new(move |_| viewport.camera.with(|c| c.zoom()));
    view! {
        Button(
            variant = ButtonVariant::Ghost,
            size = ButtonSize::Xs,
            on:click = move |_| on_fit.run(())
        ) {
            Icon(icon = icons::SCAN)
            text {{fit_label.clone()}}
        }
        Button(
            variant = ButtonVariant::Ghost,
            size = ButtonSize::Xs,
            on:click = move |_| on_center.run(())
        ) {
            Icon(icon = icons::FOCUS)
            text {{center_label.clone()}}
        }
        ToolButton(
            size = ButtonSize::IconXs,
            icon = icons::ZOOM_OUT,
            label = tr!("zoom-out"),
            tooltip = tr!("label-with-shortcut", label = tr!("zoom-out"), shortcut = format!("{COMMAND_KEY}-")),
            disabled = Signal::derive_local(move || scale.get() <= MIN_SCALE),
            on_click = UnsyncCallback::new(move |()| viewport.zoom(Some(1. / 1.2)))
        )
        text(class = "kirin-graph-zoom") {{move || format!("{:.0}%", scale.get() * 100.)}}
        ToolButton(
            size = ButtonSize::IconXs,
            icon = icons::ZOOM_IN,
            label = tr!("zoom-in"),
            tooltip = tr!("label-with-shortcut", label = tr!("zoom-in"), shortcut = format!("{COMMAND_KEY}+")),
            disabled = Signal::derive_local(move || scale.get() >= MAX_SCALE),
            on_click = UnsyncCallback::new(move |()| viewport.zoom(Some(1.2)))
        )
        ToolButton(
            size = ButtonSize::IconXs,
            icon = icons::MAP,
            label = tr!("graph-toggle-overview"),
            tooltip = tr!("graph-toggle-overview-tooltip"),
            on_click = UnsyncCallback::new(move |()| viewport.overview.update(|o| o.visible = !o.visible))
        )
    }
}
