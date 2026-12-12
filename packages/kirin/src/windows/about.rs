//! The About Kirin window shows the version of Kirin and the version of the analysis engine that
//! this build supports.

use crate::state::App;
use zgui::prelude::*;
use zgui_ui::prelude::*;

use crate::forms::frame::*;

/// Opens About Kirin, or raises it if it is already open.
pub fn open() {
    let app = App::get();
    let options = crate::widgets::window::options("About Kirin")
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
        FormFrame(title = "About Kirin".to_owned(), focus_window = true, resizable = false) {
            column(class = "kirin-about") {
                row(class = "kirin-about__name") {
                    text(class = "kirin-about__wordmark") {"KIRIN"}
                    text(class = "kirin-hint") {{format!("Version {}", env!("CARGO_PKG_VERSION"))}}
                }
                text {"Graphical static analysis & reverse-engineering workbench."}
                Separator()
                text(class = "kirin-subject") {
                    {format!("Powered by Kuna ({})", kirin_app::analysis::open::SUPPORTED_ENGINE_VERSION)}
                }
            }
        }
    }
}
