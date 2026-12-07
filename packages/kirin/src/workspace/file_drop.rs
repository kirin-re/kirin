//! Handles files dropped on a main window.
//!
//! A Kirin project opens in this window if the window is free. Any further projects in the same
//! drop open in new windows. The first file that is not a project is imported, and the user is
//! asked where it should go if the window already holds a project. Any remaining files are listed
//! in a toast. Drops are ignored while the window is showing a dialog.

use std::path::PathBuf;

use crate::widgets::alerts::Tone;
use kirin_app::project;
use zgui::prelude::*;

use crate::workspace::frame::{Frame, Workspace};

/// Files dropped on a window, sorted on a worker since reading headers is file IO.
#[derive(Default, Debug, PartialEq)]
struct Dropped {
    projects: Vec<PathBuf>,
    binaries: Vec<PathBuf>,
    /// Folders and anything else that is not a readable file.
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

/// Files were dropped on `workspace`'s window.
pub fn dropped(workspace: Workspace, paths: Vec<PathBuf>) {
    // A wizard or prompt is open: it holds this window's attention.
    if paths.is_empty() || workspace.frame.asking() || workspace.moving.get_untracked() {
        return;
    }
    spawn_local(async move {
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
        // Each project gets its own window, as Open project gives it.
        crate::workspace::projects::open_project(workspace, first);
        for path in projects {
            crate::workspace::startup::open_window_then(move |workspace| {
                crate::workspace::projects::open_project(workspace, path)
            });
        }
        // Imports ask questions of their own: one thing at a time.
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
