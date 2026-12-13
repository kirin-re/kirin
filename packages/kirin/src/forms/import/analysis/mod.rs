//! Analysis options dialog for configuring program analysis.
//!
//! Importing only loads a program. The dialog lets the user choose which debug information,
//! signature files, and discovery lanes to use. For a raw image, it also lets the user set where
//! analysis starts.
//!
//! [`crate::analysis::runs`] carries out the choice in the background through `start` or `apply`.
//! That module also opens the dialog through `prompt` and `after_import`.

mod form;
mod view;

use crate::analysis::runs::Target;
use crate::state::App;
use crate::widgets::dialogs::show_modal;
use kirin_core::analysis::AnalysisOptions;
use zgui::prelude::*;

use form::Form;
use view::AnalysisDialogProps;

/// Opens the Analysis options dialog for `targets` over `window`.
pub fn ask(window: Option<WindowId>, targets: Vec<Target>) {
    let app = App::get();
    if targets.is_empty() {
        return;
    }
    // An analyzed program starts from its own options. Signature files in the signature folder are
    // left out, because the dialog reads that folder itself.
    let current = match targets.as_slice() {
        [one] => crate::analysis::runs::baseline(&one.image)
            .and_then(|program| program.analysis.clone())
            .or_else(|| one.program.analysis.clone()),
        _ => None,
    };
    let start = match &current {
        Some(options) => {
            let folder = kirin_app::preferences::signature_folder();
            AnalysisOptions {
                signatures: options
                    .signatures
                    .iter()
                    .filter(|file| !file.starts_with(&folder))
                    .cloned()
                    .collect(),
                ..options.clone()
            }
        }
        None => AnalysisOptions {
            signatures: Vec::new(),
            entry: None,
            ..app.prefs.values.with_untracked(|p| p.analysis.clone())
        },
    };
    let title = match targets.as_slice() {
        [one] if current.is_some() => {
            tr!("form-analysis-options-title", program = one.name.as_str())
        }
        [one] => tr!("form-analyze-title", program = one.name.as_str()),
        many => tr!("form-analyze-many-title", count = many.len()),
    };
    show_modal(window, move |modal| {
        let form = Form::new(targets, start, current, modal);
        view! { AnalysisDialog(form, title) }
    });
}
