//! Memory map step of the raw-import wizard, where the user places the parts of the file.
//!
//! The step also offers the guessed load address.

use crate::widgets::alert_strip::{AlertStripProps, Density, Tone};
use kirin_app::raw_guess::Evidence;
use zgui::prelude::*;
use zgui_ui::prelude::*;

use super::wizard::Wizard;
use crate::widgets::region_editor::RegionEditorViewProps;

#[component]
pub fn MemoryStep(wizard: Wizard) -> impl IntoView {
    let regions = wizard.regions;
    view! {
        column(class = "ki-wizard__step") {
            column(class = "ki-panel") {
                GuessBanner(wizard)
                RegionEditorView(editor = regions)
            }
        }
    }
}

/// Shows the guessed load address as a banner with a button to use it.
///
/// Shows nothing while guessing, or when no address stands out.
#[component]
fn GuessBanner(wizard: Wizard) -> impl IntoView {
    view! {
        {move || wizard.current_guess().map(|found| {
            let evidence = match found.evidence {
                Evidence::Calls => tr!("form-raw-guess-calls", count = found.matches),
                Evidence::Strings => tr!("form-raw-guess-strings", count = found.matches),
                Evidence::VectorTable { handlers } => tr!(
                    "form-raw-guess-vectors",
                    count = found.matches,
                    handlers = handlers,
                ),
            };
            let address = found.address;
            // While a region is open, its fields contain an unsaved edit, so the Use button is
            // hidden.
            let offer = move || !wizard.regions.editing() && !wizard.placed_at(address);
            view! {
                AlertStrip(
                    tone = Tone::Info,
                    title = tr!("form-raw-guess-title", address = format!("0x{address:x}")),
                    message = evidence,
                    density = Density::Compact
                ) {
                    if move || offer() {
                        Button(
                            variant = ButtonVariant::Outline,
                            size = ButtonSize::Xs,
                            on:click = move |_| wizard.use_guess(address)
                        ) {{tr!("form-raw-guess-use")}}
                    } else {}
                }
            }
            .into_view()
        })}
    }
}
