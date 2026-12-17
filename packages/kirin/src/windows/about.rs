//! About Kirin window with the versions of Kirin and the engine.

use crate::state::App;
use zgui::prelude::*;
use zgui_ui::prelude::*;

use crate::forms::frame::*;

/// Opens About Kirin, or raises it if it is already open.
pub fn open() {
    let app = App::get();
    let options = crate::widgets::window::options(kirin_app::commands::ABOUT.label())
        .with_size(360.0, 210.0)
        .with_min_size(360.0, 210.0)
        .with_resizable(false);
    if app
        .dialogs
        .open("about", options, || view! { About() })
        .is_none()
    {
        log::warn!(target: "kirin::ui", "Could not open About Kirin: no window is open yet");
    }
}

#[component]
fn About() -> impl IntoView {
    crate::forms::style::install();
    view! {
        FormFrame(title = kirin_app::commands::ABOUT.label(), focus_window = true, resizable = false) {
            column(class = "kirin-about") {
                row(class = "kirin-about__name") {
                    text(class = "kirin-about__wordmark") {"KIRIN"}
                    Badge(variant = BadgeVariant::Secondary) {{tr!("about-version", version = env!("CARGO_PKG_VERSION"))}}
                }
                text {{tr!("about-description")}}
                Separator()
                text(class = "kirin-subject") {
                    {tr!("about-engine", version = kirin_app::analysis::open::SUPPORTED_ENGINE_VERSION)}
                }
            }
        }
    }
}
