//! Graph toolbar with fit, center, zoom, and overview buttons.

use crate::widgets::{IconProps, icons};
use kirin_app::keybindings::COMMAND_KEY;
use zgui::prelude::*;
use zgui::reactive::UnsyncCallback;
use zgui_ui::prelude::*;

use crate::panels::program::graph::camera::{MAX_SCALE, MIN_SCALE};
use crate::panels::program::graph::context::{Request, Requests};
use crate::panels::program::graph::state::GraphState;
use crate::widgets::controls::ToolButtonProps;

#[component]
pub(crate) fn Toolbar(state: GraphState, requests: Requests) -> impl IntoView {
    let app = crate::state::App::get();
    let scale = Memo::new(move |_| state.camera.with(|c| c.zoom()));
    view! {
        row(
            class = "kirin-toolbar kirin-graph-toolbar",
            attr:data-key-context = "ProgramControls",
            on:pointer_up = move |_| requests(Request::Focus),
            // A key passes through only when the workspace binds it so that the keys of the
            // program view are inactive on these controls. Enter and Space still press the focused
            // button.
            on:key_down = move |ev| {
                let chords = crate::state::keys::chords(ev);
                let workspace = crate::state::keys::Scopes { workspace: true, program: false };
                if app.keymap.resolve(&chords, workspace).is_none() {
                    ev.stop_propagation();
                }
            }
        ) {
            Button(
                variant = ButtonVariant::Ghost,
                size = ButtonSize::Xs,
                on:click = move |_| state.fit()
            ) {
                Icon(icon = icons::SCAN)
                text {{tr!("graph-fit-function")}}
            }
            Button(
                variant = ButtonVariant::Ghost,
                size = ButtonSize::Xs,
                on:click = move |_| state.center()
            ) {
                Icon(icon = icons::FOCUS)
                text {{tr!("graph-center-selection")}}
            }
            ToolButton(
                size = ButtonSize::IconXs,
                icon = icons::ZOOM_OUT,
                label = tr!("zoom-out"),
                tooltip = tr!("label-with-shortcut", label = tr!("zoom-out"), shortcut = format!("{COMMAND_KEY}-")),
                disabled = Signal::derive_local(move || scale.get() <= MIN_SCALE),
                on_click = UnsyncCallback::new(move |()| state.zoom(Some(1. / 1.2)))
            )
            text(class = "kirin-graph-zoom") {{move || format!("{:.0}%", scale.get() * 100.)}}
            ToolButton(
                size = ButtonSize::IconXs,
                icon = icons::ZOOM_IN,
                label = tr!("zoom-in"),
                tooltip = tr!("label-with-shortcut", label = tr!("zoom-in"), shortcut = format!("{COMMAND_KEY}+")),
                disabled = Signal::derive_local(move || scale.get() >= MAX_SCALE),
                on_click = UnsyncCallback::new(move |()| state.zoom(Some(1.2)))
            )
            ToolButton(
                size = ButtonSize::IconXs,
                icon = icons::MAP,
                label = tr!("graph-toggle-overview"),
                tooltip = tr!("graph-toggle-overview-tooltip"),
                on_click = UnsyncCallback::new(move |()| state.overview.update(|o| o.visible = !o.visible))
            )
        }
    }
}
