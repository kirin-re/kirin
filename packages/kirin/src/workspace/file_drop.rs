//! Kirin opens or imports the files that the user drops on a main window.
//!
//! When a drop contains a project, the first project opens in this window if the window is free,
//! and in a new window otherwise. Each further project opens in a new window. Binaries in that drop
//! are not imported, because an import opens dialogs of its own. When a drop contains no project,
//! the first binary is imported, and the other binaries are listed in a toast. Drops are ignored
//! while the window waits for the user or the Move panel dialog is open.

use std::path::PathBuf;

use crate::widgets::alerts::Tone;
use kirin_app::project;
use zgui::prelude::*;

use crate::workspace::frame::{Frame, Workspace};

/// Files from one drop sorted by kind.
#[derive(Default, Debug, PartialEq)]
struct Dropped {
    projects: Vec<PathBuf>,
    binaries: Vec<PathBuf>,
    /// Number of folders and paths that are not files.
    other: usize,
}

fn sort(paths: Vec<PathBuf>) -> Dropped {
    let mut dropped = Dropped::default();
    for path in paths {
        if !path.is_file() {
            dropped.other += 1;
        } else if project::is_project(&path) {
            dropped.projects.push(path);
        } else {
            dropped.binaries.push(path);
        }
    }
    dropped
}

/// Opens or imports the files dropped on the window of `workspace`.
pub fn dropped(workspace: Workspace, paths: Vec<PathBuf>) {
    // The window is busy with a question or a dialog, so the drop is ignored.
    if paths.is_empty() || workspace.frame.asking() || workspace.moving.get_untracked() {
        return;
    }
    spawn_local(async move {
        // Sorting reads file headers, so it runs on a blocking worker.
        let dropped = blocking(move || sort(paths)).await;
        let _zone = zgui::reactive::enter_non_reactive_zone();
        open(workspace, dropped);
    });
}

fn open(workspace: Workspace, dropped: Dropped) {
    let Dropped {
        projects,
        binaries,
        other,
    } = dropped;
    if other > 0 && projects.is_empty() && binaries.is_empty() {
        workspace.frame.toast(
            Tone::Info,
            "Folders cannot be opened. Drop a binary or a project file.",
        );
        return;
    }
    let mut skipped: Vec<String> = Vec::new();
    let mut projects = projects.into_iter();
    if let Some(first) = projects.next() {
        // Each further project opens in a window of its own.
        crate::workspace::projects::open_project(workspace, first);
        for path in projects {
            crate::workspace::startup::open_window_then(move |workspace| {
                crate::workspace::projects::open_project(workspace, path)
            });
        }
        // An import opens dialogs of its own, so binaries are not imported next to a project.
        skipped.extend(binaries.iter().map(|path| kirin_app::text::file_name(path)));
    } else {
        let mut binaries = binaries.into_iter();
        if let Some(first) = binaries.next() {
            crate::workspace::import::begin(workspace, first, false);
        }
        skipped.extend(binaries.map(|path| kirin_app::text::file_name(&path)));
    }
    if !skipped.is_empty() {
        workspace.frame.toast(
            Tone::Info,
            format!(
                "Not imported: {}. Binaries import one at a time.",
                skipped.join(", ")
            ),
        );
    }
}

/// Covers the window while files are dragged over it.
#[component]
pub fn DropOverlay(frame: Frame) -> impl IntoView {
    view! {
        if move || frame.dragging.get() {
            box(class = "kirin-drop-overlay") {
                text {"Drop to import a binary or open a project"}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_and_missing_files_are_neither_projects_nor_binaries() {
        let sorted = sort(vec![std::env::temp_dir(), PathBuf::from("/no/such/file")]);
        assert_eq!(sorted.other, 2);
        assert!(sorted.projects.is_empty() && sorted.binaries.is_empty());
    }
}
