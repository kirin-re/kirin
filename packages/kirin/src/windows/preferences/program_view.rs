//! Program view page of Preferences, which sets what the linear listing shows.

use crate::state::App;
use kirin_app::preferences::Preferences;
use zgui::prelude::*;
use zgui_ui::prelude::*;

use super::parts::*;
use crate::widgets::settings::SettingsCardProps;

/// Switch in the listing settings that reads and writes one preference.
struct Toggle {
    title: fn() -> String,
    description: fn() -> String,
    get: fn(&Preferences) -> bool,
    set: fn(&mut Preferences, bool),
}

const TOGGLES: [Toggle; 4] = [
    Toggle {
        title: || tr!("preferences-show-bytes"),
        description: || tr!("preferences-show-bytes-description"),
        get: |p| p.linear_bytes,
        set: |p, on| p.linear_bytes = on,
    },
    Toggle {
        title: || tr!("preferences-show-comments"),
        description: || tr!("preferences-show-comments-description"),
        get: |p| p.linear_comments,
        set: |p, on| p.linear_comments = on,
    },
    Toggle {
        title: || tr!("preferences-show-minimap"),
        description: || tr!("preferences-show-minimap-description"),
        get: |p| p.linear_minimap,
        set: |p, on| p.linear_minimap = on,
    },
    Toggle {
        title: || tr!("preferences-show-branch-arrows"),
        description: || tr!("preferences-show-branch-arrows-description"),
        get: |p| p.linear_arrows,
        set: |p, on| p.linear_arrows = on,
    },
];

#[component]
pub fn ProgramViewPane() -> impl IntoView {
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
                SettingsItem(label = (toggle.title)(), description = (toggle.description)()) {
                    Switch(checked = checked, size = SwitchSize::Sm, {..use_settings_item_attrs()})
                }
            }
            .into_view()
        })
        .collect();
    view! {
        PaneHeading(title = tr!("panel-program-view"), description = tr!("preferences-program-view-description"))
        SettingsCard(title = tr!("preferences-linear-listing")) {
            {items}
        }
    }
}
