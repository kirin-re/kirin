//! Toolbar controls that every bound panel can show.

use crate::state::App;
use crate::widgets::source_menu::SourceToggleProps;
use crate::widgets::{IconProps, icons};
use kirin_app::context::ProgramContext;
use zgui::prelude::*;
use zgui::reactive::UnsyncCallback;
use zgui_ui::prelude::*;

use super::binding::Bound;

/// Shows the toolbar toggle that links or unlinks the panel of `bound`.
#[component]
pub fn BoundToggle(bound: Bound) -> impl IntoView {
    view! {
        SourceToggle(
            state = Signal::derive_local(move || bound.source_state()),
            on_change = UnsyncCallback::new(move |mode| bound.apply(mode))
        )
    }
}

/// Shows the toolbar button that undoes the last edit of the project of `context`.
///
/// The button is disabled while `enabled` is false or the project has nothing to undo. Its tooltip
/// names the edit that it undoes.
#[component]
pub fn UndoButton(
    context: StoredValue<ProgramContext, LocalStorage>,
    #[prop(into)] enabled: Signal<bool, LocalStorage>,
) -> impl IntoView {
    let app = App::get();
    let label = move || {
        let image = context.with_value(|c| c.program.image.clone());
        app.hub.knowledge(&image).and_then(|d| d.undo_label())
    };
    view! {
        Tooltip {
            TooltipTrigger {
                Button(
                    variant = ButtonVariant::Ghost,
                    size = ButtonSize::IconXs,
                    disabled = Signal::derive_local(move || !enabled.get() || label().is_none()),
                    a11y:label = tr!("undo"),
                    on:click = move |_| context.with_value(crate::project::knowledge::undo)
                ) {
                    Icon(icon = icons::UNDO_2)
                }
            }
            TooltipContent {
                {move || label().map_or_else(|| tr!("undo"), |action| tr!("undo-action", action = action))}
            }
        }
    }
}
