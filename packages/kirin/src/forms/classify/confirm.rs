//! "Replace code with data?" confirmation before data is defined over decoded instructions.
//!
//! The confirmation appears as a modal dialog over the window where the edit started. Escape cancels.

use crate::widgets::dialogs::{ButtonStyle, Prompt, show_prompt};
use zgui::prelude::*;

/// Shows a confirmation dialog over window `at` before defining data over `count` instructions.
///
/// `confirmed` runs once, when the user chooses Define data.
pub(super) fn replace_code(at: Option<WindowId>, count: usize, confirmed: impl FnOnce() + 'static) {
    let prompt = Prompt::confirm(
        tr!("form-replace-code-title"),
        tr!("form-replace-code-description", count = count),
        tr!("define-data"),
        ButtonStyle::Destructive,
        confirmed,
    );
    if show_prompt(at, prompt).is_none() {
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
