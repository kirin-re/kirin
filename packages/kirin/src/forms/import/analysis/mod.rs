//! The Analysis options dialog, which asks how to analyze a program.
//!
//! Importing only loads a program. The dialog then asks which debug information and signature files
//! to use, how many discovery lanes to run, and, for a raw image, where analysis starts.
//!
//! The choice is carried out in the background by `start` or `apply` in [`crate::analysis::runs`].
//! The dialog is opened from there too, through `prompt` and `after_import`.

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
    // A program already analyzed starts from its own options, its own signature files being
    // those outside the folder.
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
        [one] if current.is_some() => format!("Analysis of {}", one.name),
        [one] => format!("Analyze {}", one.name),
        many => format!("Analyze {} programs", many.len()),
    };
    show_modal(window, move |modal| {
        let form = Form::new(targets, start, current, modal);
        view! { AnalysisDialog(form, title) }
    });
}
