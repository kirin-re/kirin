//! Confirmation before data replaces decoded instructions.
//!
//! Kirin asks "Replace code with data?" before data is defined over decoded instructions.
//!
//! The question appears as a modal dialog over the window from which the edit came. Escape cancels.

use crate::widgets::dialogs::show_modal;
use zgui::prelude::*;
use zgui_ui::prelude::*;

const TITLE: &str = "Replace code with data?";

/// Returns the text of the question for `count` instructions.
fn description(count: usize) -> String {
    format!(
        "The selection covers {count} instruction{}. Defining data removes them; you can undo this.",
        if count == 1 { "" } else { "s" }
    )
}

/// Shows the question over window `at` and asks whether to define data over `count` instructions.
///
/// `confirmed` runs once, when the user chooses Define data.
pub(super) fn replace_code(at: Option<WindowId>, count: usize, confirmed: impl FnOnce() + 'static) {
    let shown = show_modal(at, move |modal| {
        let confirmed = StoredValue::new_local(Some(Box::new(confirmed) as Box<dyn FnOnce()>));
        let accept = move |_: &mut EventCx<'_, events::Click>| {
            modal.close();
            if let Some(confirmed) = confirmed.try_update_value(Option::take).flatten() {
                confirmed();
            }
        };
        view! {
            AlertDialogContent {
                AlertDialogHeader {
                    AlertDialogTitle {{TITLE}}
                    AlertDialogDescription {{description(count)}}
                }
                AlertDialogFooter {
                    AlertDialogCancel {"Cancel"}
                    Button(variant = ButtonVariant::Destructive, on:click = accept) {"Define data"}
                }
            }
        }
    });
    if shown.is_none() {
        log::warn!(target: "kirin::ui", "No window can show {TITLE}");
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_question_counts_instructions() {
        assert_eq!(
            super::description(1),
            "The selection covers 1 instruction. Defining data removes them; you can undo this."
        );
        assert!(super::description(3).starts_with("The selection covers 3 instructions."));
    }
}
