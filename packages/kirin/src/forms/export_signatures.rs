//! Form that exports FLIRT signatures and Function ID databases from File ▸ Export.
//!
//! The named functions of the active program are written to a signature file. By default, the file
//! is saved in the signatures folder, where later analyses find it.

use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::state::App;
use crate::state::commands::Invocation;
use crate::widgets::notifications::Tone;
use crate::widgets::dialogs::SaveFile;
use crate::widgets::dialogs::save_file;
use kirin_app::analysis::signatures;
use kirin_core::analysis::SignatureKind;
use zgui::prelude::*;

/// Owner IDs for export activity in the status bar. They start at 2^62 so that they do not collide
/// with the IDs of panels.
static NEXT_OWNER: AtomicU64 = AtomicU64::new(1 << 62);

/// Exports the named functions of the active program to a `kind` file that the user chooses.
pub fn export(invocation: &Invocation, kind: SignatureKind) {
    let app = App::get();
    let here = invocation.here.as_ref().map(WindowHandle::id);
    let Some(panel) = App::get().hub.active_panel(invocation.window) else {
        return;
    };
    let Some(program) = app
        .hub
        .contexts
        .with_untracked(|c| c.get(&panel).map(|c| c.program.clone()))
    else {
        return;
    };
    let Some(source) = crate::panels::program::source(panel) else {
        return;
    };
    let knowledge = app.hub.projects.with_untracked(|p| {
        p.get(&program.image)
            .and_then(|state| state.document.clone())
    });
    let extension = match kind {
        SignatureKind::Flirt => "sig",
        SignatureKind::Fid => "fid",
    };
    let stem = Path::new(&program.name).file_stem().map_or_else(
        || "signatures".into(),
        |stem| stem.to_string_lossy().into_owned(),
    );
    let title = match kind {
        SignatureKind::Flirt => tr!("form-export-flirt-title"),
        SignatureKind::Fid => tr!("form-export-fid-title"),
    };
    spawn_local(async move {
        // The functions that have names of their own are found. The signatures folder is created
        // on first use. Both steps run off the UI thread.
        let named = std::sync::Arc::clone(&program);
        let (functions, folder) = zgui::reactive::blocking(move || {
            let functions = signatures::exportable(&named, knowledge.as_deref());
            let folder = kirin_app::preferences::signature_folder();
            let _ = std::fs::create_dir_all(&folder);
            (functions, folder)
        })
        .await;
        if functions.is_empty() {
            app.notifications
                .show(here, Tone::Warning, tr!("form-export-no-named-functions"));
            return;
        }
        let Some(path) = save_file(SaveFile {
            title,
            directory: Some(folder.clone()),
            name: Some(format!("{stem}.{extension}")),
            filter: None,
        })
        .await
        else {
            return;
        };
        let path = if path.extension().is_none() {
            path.with_extension(extension)
        } else {
            path
        };
        let file = path
            .file_name()
            .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
        let owner = NEXT_OWNER.fetch_add(1, Ordering::Relaxed);
        app.hub.set_progress(
            owner,
            Some(tr!("form-export-running", file = file.as_str())),
        );
        let written = path.clone();
        let result = zgui::reactive::blocking(move || {
            signatures::export(&program, &functions, &source, kind, &written)
        })
        .await;
        let in_folder = path
            .parent()
            .is_some_and(|parent| parent.starts_with(&folder));
        app.hub.set_progress(owner, None);
        match result {
            Ok(exported) => {
                app.notifications
                    .show(here, Tone::Info, summary(&exported, kind, &file, in_folder))
            }
            Err(error) => app.notifications.show(
                here,
                Tone::Error,
                tr!("form-export-failed", file = file, error = error),
            ),
        }
    });
}

/// Returns the summary of an export (e.g. "Exported 212 functions to libfoo.sig. 9 functions
/// were too short.").
///
/// When the file is in the signatures folder, the summary also notes that later analyses match
/// against it.
fn summary(
    exported: &signatures::Exported,
    kind: SignatureKind,
    file: &str,
    in_folder: bool,
) -> String {
    let kind = match kind {
        SignatureKind::Flirt => "flirt",
        SignatureKind::Fid => "fid",
    };
    tr!(
        "form-export-done",
        written = exported.written,
        file = file,
        skipped = exported.skipped.len(),
        kind = kind,
        alike = exported.collisions.iter().map(Vec::len).sum::<usize>(),
        folder = if in_folder { "yes" } else { "no" },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summary_says_what_was_left_out() {
        let exported = signatures::Exported {
            written: 1,
            skipped: vec!["tiny".into(), "stub".into()],
            collisions: vec![vec!["a".into(), "b".into()]],
        };
        assert_eq!(
            summary(&exported, SignatureKind::Flirt, "mine.sig", true),
            "Exported 1 function to mine.sig. 2 functions were too short or too variable. \
             2 functions were left out as identical. Later analyses match against it."
        );
        let complete = signatures::Exported {
            written: 3,
            skipped: Vec::new(),
            collisions: Vec::new(),
        };
        assert_eq!(
            summary(&complete, SignatureKind::Fid, "mine.fid", false),
            "Exported 3 functions to mine.fid"
        );
    }
}
