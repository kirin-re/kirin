//! Program view preferences.
//!
//! On the Program view page of Preferences, the user sets what the linear listing shows.

use crate::state::App;
use kirin_app::preferences::Preferences;
use zgui::prelude::*;
use zgui_ui::prelude::*;

use super::parts::*;
use crate::widgets::settings::SettingsCardProps;

/// Switch in the listing settings that reads and writes one preference.
struct Toggle {
    title: &'static str,
    description: &'static str,
    get: fn(&Preferences) -> bool,
    set: fn(&mut Preferences, bool),
}

const TOGGLES: [Toggle; 4] = [
    Toggle {
        title: "Show bytes",
        description: "Instruction and data byte previews.",
        get: |p| p.linear_bytes,
        set: |p, on| p.linear_bytes = on,
    },
    Toggle {
        title: "Show comments",
        description: "Comment previews in the listing.",
        get: |p| p.linear_comments,
        set: |p, on| p.linear_comments = on,
    },
    Toggle {
        title: "Show minimap",
        description: "Overview and scrollbar for the listing.",
        get: |p| p.linear_minimap,
        set: |p, on| p.linear_minimap = on,
    },
    Toggle {
        title: "Show branch arrows",
        description: "Jumps within a function, drawn beside the addresses. Hidden in narrow views.",
        get: |p| p.linear_arrows,
        set: |p, on| p.linear_arrows = on,
    },
];

#[component]
pub fn ListingPane() -> impl IntoView {
    let app = App::get();
    let items: Vec<_> = TOGGLES
        .iter()
        .map(|toggle| {
            let (get, set) = (toggle.get, toggle.set);
            let checked = Binding::controlled(
                Signal::derive_local(move || app.prefs.values.with(get)),
                move |on: bool| app.prefs.edit(|values| set(values, on)),
            );
            view! {
                SettingsItem(label = toggle.title, description = toggle.description) {
                    Switch(checked = checked, size = SwitchSize::Sm, {..use_settings_item_attrs()})
                }
            }
            .into_view()
        })
        .collect();
    view! {
        PaneHeading(title = "Program view", description = "Changes apply immediately to all program views.")
        SettingsCard(title = "Linear listing") {
            {items}
        }
    }
}
