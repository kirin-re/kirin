//! Shows a tab's title, truncated with an ellipsis when it is too long, and the host's tooltip.

use std::rc::Rc;

use zgui::prelude::*;
use zgui::{component, view};
use zgui_ui::prelude::*;

use crate::PanelId;
use crate::host::DockHost;
use crate::view::area::Area;

/// Shows the title of the tab for `panel`.
///
/// If the host provides a tooltip for the panel, hovering the title shows it, except during a drag,
/// when the tooltip would follow the tab around.
#[component]
pub fn TabTitle(area: Area, panel: PanelId, host: Rc<DockHost>) -> impl IntoView {
    let title = {
        let host = host.clone();
        Signal::derive_local(move || (host.title)(panel))
    };
    let tooltip = Signal::derive_local(move || (host.tooltip)(panel));

    view! {
        if move || tooltip.with(Option::is_some) && area.drag.with(Option::is_none) {
            Tooltip {
                TooltipTrigger(class = "kd-tab__title") {
                    text(class = "kd-tab__text") {{move || title.get()}}
                }
                TooltipContent {
                    text {{move || tooltip.get().unwrap_or_default()}}
                }
            }
        } else {
            text(class = "kd-tab__title kd-tab__text") {{move || title.get()}}
        }
    }
}
