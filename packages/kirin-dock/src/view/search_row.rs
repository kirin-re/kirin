//! Shows one tab in a group's tab search.

use zgui::prelude::*;
use zgui::reactive::UnsyncCallback;
use zgui::{component, view};
use zgui_ui::prelude::*;
use zgui_ui_icons::prelude::*;
use zgui_ui_icons::set::mark::{CHECK, CROSS};

use crate::PanelId;
use crate::model::tree::NodeId;
use crate::view::area::{Area, flag};

/// Shows the row of `panel` in the tab search of group `group`.
///
/// The row has the title and detail, a check on the shown tab, and a close button shown on hover.
/// Choosing it shows the tab and closes `open`.
#[component]
pub fn SearchRow(
    area: Area,
    group: NodeId,
    panel: PanelId,
    open: RwSignal<bool, LocalStorage>,
) -> impl IntoView {
    let dock = area.dock;
    let host = dock.host().expect("a dock area has a host");
    let title = (host.title)(panel);
    let detail = (host.detail)(panel);
    let words = match &detail {
        Some(detail) => format!("{title} {detail}"),
        None => title.clone(),
    };
    let shown = move || {
        dock.arranged
            .with(|a| a.group(group).is_some_and(|g| g.active == panel))
    };
    let pick = UnsyncCallback::new(move |()| {
        open.set(false);
        dock.activate(panel);
    });
    let close_label = "Close tab".to_owned();

    view! {
        CommandItem(value = panel.to_string(), text = words, on_select = pick, class = "kd-row") {
            box(class = "kd-row__check", attr:data-shown = move || flag(shown())) {
                Icon(icon = CHECK, size = IconSize::Sm)
            }
            column(class = "kd-row__text") {
                text(class = "kd-row__title") {{title.clone()}}
                {detail.clone().map(|d| view! { text(class = "kd-row__detail") {{d}} })}
            }
            control(
                class = "kd-row__close",
                tabindex = Focus::Programmatic,
                a11y:role = {Role::Button},
                a11y:label = close_label.clone(),
                on:pointer_down = move |ev| ev.stop_propagation(),
                on:click = move |ev| {
                    ev.stop_propagation();
                    open.set(false);
                    dock.request_close(panel);
                }
            ) {
                Icon(icon = CROSS, size = IconSize::Sm)
            }
        }
    }
}
