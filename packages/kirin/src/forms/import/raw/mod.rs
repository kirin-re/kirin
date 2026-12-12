//! The import wizard for images without a header.
//!
//! The first step chooses the processor, and the second lays out the memory map, which says where
//! each part of the file is loaded. The result is stored as the image's loader interpretation. The
//! Analysis options dialog asks where analysis starts.

mod memory;
mod processor;
mod settings;
mod steps;
mod view;
mod wizard;

use std::path::PathBuf;

use crate::state::App;
use crate::widgets::alerts::Tone;
use crate::widgets::dialogs::pick_file;
use crate::widgets::dialogs::{PickFile, show_modal};
use kirin_core::raw_image::RawImage;
use zgui::prelude::*;

use view::RawWizardProps;
use wizard::Wizard;

/// Opens the wizard for the file at `path` over `window`.
///
/// `detected` says it opened because the file has no executable header. `on_import` hears the raw
/// image the user chose, validated. Cancel calls nothing. A file that cannot be read is reported
/// in a toast.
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
            app.toasts.show(
                window,
                Tone::Error,
                format!("Could not import {name}: {error}"),
            );
            return;
        }
    };
    show_modal(window, move |modal| {
        let wizard = Wizard::new(path, length, detected, modal, on_import);
        view! { RawWizard(wizard) }
    });
}

/// Asks for a file to import as a raw binary and passes it to `then`. Import as raw binary… uses
/// this.
pub fn choose(then: impl FnOnce(PathBuf) + 'static) {
    spawn_local(async move {
        let picked = pick_file(PickFile {
            title: "Import as raw binary".into(),
            ..PickFile::default()
        })
        .await;
        let _zone = zgui::reactive::enter_non_reactive_zone();
        if let Some(path) = picked.into_iter().next() {
            then(path);
        }
    });
}
