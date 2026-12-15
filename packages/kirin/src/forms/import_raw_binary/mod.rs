//! Wizard that imports images without a header.
//!
//! On the first step, the user chooses the processor. On the second step, the user lays out the
//! memory map, which sets where each part of the file is loaded. Finishing the wizard passes a
//! `RawImage` to the import. The Analysis options dialog then lets the user choose where analysis
//! starts.

mod memory;
mod processor;
mod settings;
mod steps;
mod view;
mod wizard;

use std::path::PathBuf;

use crate::state::App;
use crate::widgets::notifications::Tone;
use crate::widgets::dialogs::pick_file;
use crate::widgets::dialogs::{PickFile, show_modal};
use kirin_core::raw_image::RawImage;
use zgui::prelude::*;

use view::RawWizardProps;
use wizard::Wizard;

/// Opens the wizard for the file at `path` over `window`.
///
/// `detected` is true when the wizard opened because the file has no executable header. `on_import`
/// is called with the raw image that the user chose after validation. Cancelling calls nothing. A
/// file that cannot be read is reported in a toast.
pub fn open(
    window: Option<WindowId>,
    path: PathBuf,
    detected: bool,
    on_import: impl Fn(RawImage) + 'static,
) {
    let app = App::get();
    let length = match std::fs::metadata(&path) {
        Ok(meta) => meta.len(),
        Err(error) => {
            let name = kirin_app::text::file_name(&path);
            app.notifications.show(
                window,
                Tone::Error,
                tr!(
                    "form-raw-import-failed",
                    file = name,
                    error = error.to_string()
                ),
            );
            return;
        }
    };
    show_modal(window, move |modal| {
        let wizard = Wizard::new(path, length, detected, modal, on_import);
        view! { RawWizard(wizard) }
    });
}

/// Prompts for a file to import as a raw binary and passes the first file picked to `then`.
///
/// The Import as raw binary command uses this.
pub fn choose(then: impl FnOnce(PathBuf) + 'static) {
    zgui::reactive::spawn_detached(async move {
        let picked = pick_file(PickFile {
            title: tr!("import-raw-title"),
            ..PickFile::default()
        })
        .await;
        let _zone = zgui::reactive::enter_non_reactive_zone();
        if let Some(path) = picked.into_iter().next() {
            then(path);
        }
    });
}
