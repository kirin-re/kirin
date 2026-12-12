//! Memory map step of the raw-import wizard.
//!
//! On the second step of the raw-import wizard, the user sets where each part of the file is
//! loaded. The step also offers the guessed load address.

use crate::widgets::alerts::{AlertStripProps, Density, Tone};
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
                Evidence::Calls => format!("{} calls there land just after a return.", found.matches),
                Evidence::Strings => format!(
                    "{} pointers there lead to the start of a string.",
                    found.matches
                ),
                Evidence::VectorTable { handlers } => format!(
                    "{} of {handlers} vector table handlers start with an instruction there.",
                    found.matches
                ),
            };
            let address = found.address;
            // While a region is open, its fields contain an unsaved edit, so the Use button is
            // hidden.
            let offer = move || !wizard.regions.editing() && !wizard.placed_at(address);
            view! {
                AlertStrip(
                    tone = Tone::Info,
                    title = format!("Likely loaded at 0x{address:x}"),
                    message = evidence,
                    density = Density::Compact
                ) {
                    if move || offer() {
                        Button(
                            variant = ButtonVariant::Outline,
                            size = ButtonSize::Xs,
                            on:click = move |_| wizard.use_guess(address)
                        ) {"Use"}
                    } else {}
                }
            }
            .into_view()
        })}
    }
}
