//! Titled groups of settings drawn as bordered cards.
//!
//! A settings card is a titled group of settings drawn as a bordered card. Preferences and the
//! Analysis options form both use it.
//!
//! The title is above the card in muted text. The settings rows are inside the card without
//! dividers. A note can follow the card.

use zgui::prelude::*;
use zgui_ui::prelude::*;

/// Shows `children` (usually `SettingsItem` rows) in a bordered card with `title` above it.
///
/// `footer` is a note shown under the card while it is not empty.
#[component]
pub fn SettingsCard(
    #[prop(into)] title: String,
    #[prop(into, default = Signal::stored_local(None))] footer: Signal<
        Option<String>,
        LocalStorage,
    >,
    children: Children,
) -> impl IntoView {
    install_stylesheet("kirin-settings", include_str!("settings.css"));
    view! {
        SettingsGroup(class = "kirin-settings-card") {
            SettingsGroupLabel {{title}}
            column(class = "kirin-settings-card__body") {
                {children.into_view_once()}
            }
            if move || footer.with(Option::is_some) {
                FieldDescription(class = "kirin-settings-card__footer") {{move || footer.get().unwrap_or_default()}}
            } else {}
        }
    }
}
