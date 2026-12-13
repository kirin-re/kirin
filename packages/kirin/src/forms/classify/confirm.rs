//! "Replace code with data?" confirmation before data is defined over decoded instructions.
//!
//! The confirmation appears as a modal dialog over the window where the edit started. Escape cancels.

use crate::widgets::dialogs::show_modal;
use zgui::prelude::*;
use zgui_ui::prelude::*;

/// Shows a confirmation dialog over window `at` before defining data over `count` instructions.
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
                    AlertDialogTitle {{tr!("form-replace-code-title")}}
                    AlertDialogDescription {{tr!("form-replace-code-description", count = count)}}
                }
                AlertDialogFooter {
                    AlertDialogCancel {{tr!("cancel")}}
                    Button(variant = ButtonVariant::Destructive, on:click = accept) {{tr!("define-data")}}
                }
            }
        }
    });
    if shown.is_none() {
        log::warn!(target: "kirin::ui", "No window can show the question to replace code with data");
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_question_counts_instructions() {
        assert_eq!(
            tr!("form-replace-code-description", count = 1),
            "The selection covers 1 instruction. Defining data removes it. You can undo this."
        );
        assert!(
            tr!("form-replace-code-description", count = 3)
                .starts_with("The selection covers 3 instructions.")
        );
    }
}
