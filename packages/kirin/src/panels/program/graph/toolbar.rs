//! The graph toolbar has buttons to fit and center the function, to zoom, and to show or hide the
//! overview.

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
            // A key passes through only when the workspace binds it, so that the keys of the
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
                "Fit function"
            }
            Button(
                variant = ButtonVariant::Ghost,
                size = ButtonSize::Xs,
                on:click = move |_| state.center()
            ) {
                Icon(icon = icons::FOCUS)
                "Center selection"
            }
            ToolButton(
                size = ButtonSize::IconXs,
                icon = icons::ZOOM_OUT,
                label = "Zoom out".to_owned(),
                tooltip = format!("Zoom out ({COMMAND_KEY}-)"),
                disabled = Signal::derive_local(move || scale.get() <= MIN_SCALE),
                on_click = UnsyncCallback::new(move |()| state.zoom(Some(1. / 1.2)))
            )
            text(class = "kirin-graph-zoom") {{move || format!("{:.0}%", scale.get() * 100.)}}
            ToolButton(
                size = ButtonSize::IconXs,
                icon = icons::ZOOM_IN,
                label = "Zoom in".to_owned(),
                tooltip = format!("Zoom in ({COMMAND_KEY}+)"),
                disabled = Signal::derive_local(move || scale.get() >= MAX_SCALE),
                on_click = UnsyncCallback::new(move |()| state.zoom(Some(1.2)))
            )
            ToolButton(
                size = ButtonSize::IconXs,
                icon = icons::MAP,
                label = "Toggle graph overview".to_owned(),
                tooltip = "Show or hide the overview. Drag its header to move it".to_owned(),
                on_click = UnsyncCallback::new(move |()| state.overview.update(|o| o.visible = !o.visible))
            )
        }
    }
}
