//! Files dropped on a main window: a Kirin project opens as Open project
//! would, anything else imports as Import binary would (asking where it goes
//! when the window has a project).
use crate::{widgets::alerts, workspace::Workspace};
use gpui_kit::{
    component::{ActiveTheme, WindowExt},
    *,
};
use kirin_application::project;
use std::path::PathBuf;

/// The group the drop overlay follows.
pub const GROUP: &str = "workspace-drop";

/// What was dropped, sorted on a worker: reading headers is file IO.
#[derive(Default)]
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

fn file_name(path: &std::path::Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

impl Workspace {
    pub(super) fn drop_files(
        &mut self,
        paths: &ExternalPaths,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A wizard or prompt is open: it holds this window's attention.
        if window.has_active_dialog(cx) {
            return;
        }
        let paths = paths.paths().to_vec();
        let work = cx.background_executor().spawn(async move { sort(paths) });
        cx.spawn_in(window, async move |this, cx| {
            let dropped = work.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.open_dropped(dropped, window, cx)
            });
        })
        .detach();
    }

    fn open_dropped(&mut self, dropped: Dropped, window: &mut Window, cx: &mut Context<Self>) {
        let Dropped {
            projects,
            binaries,
            other,
        } = dropped;
        let mut skipped: Vec<String> = Vec::new();
        if other > 0 && projects.is_empty() && binaries.is_empty() {
            alerts::toast(
                window,
                alerts::Tone::Info,
                "Folders cannot be opened. Drop a binary or a project file.",
                cx,
            );
            return;
        }
        let mut projects = projects.into_iter();
        if let Some(first) = projects.next() {
            // Each project gets its own window, as Open project gives it.
            self.open_project(first, window, cx);
            for path in projects {
                super::workspaces::open_then(cx, move |this, window, cx| {
                    this.open_project(path, window, cx)
                });
            }
            // Imports ask questions of their own: one thing at a time.
            skipped.extend(binaries.iter().map(|path| file_name(path)));
        } else {
            let mut binaries = binaries.into_iter();
            if let Some(first) = binaries.next() {
                self.begin_import(first, false, window, cx);
            }
            skipped.extend(binaries.map(|path| file_name(&path)));
        }
        if !skipped.is_empty() {
            alerts::toast(
                window,
                alerts::Tone::Info,
                format!(
                    "Not imported: {}. Binaries import one at a time.",
                    skipped.join(", ")
                ),
                cx,
            );
        }
    }
}

/// Covers the window while files are dragged over it.
pub fn overlay(cx: &App) -> impl IntoElement {
    let theme = cx.theme();
    div()
        .absolute()
        .inset_0()
        .invisible()
        .group_drag_over::<ExternalPaths>(GROUP, |style| style.visible())
        .flex()
        .items_center()
        .justify_center()
        .bg(theme.background.opacity(0.8))
        .border_2()
        .border_color(theme.primary)
        .child(
            div()
                .text_color(theme.foreground)
                .text_size(px(15.))
                .font_weight(FontWeight::MEDIUM)
                .child("Drop to import a binary or open a project"),
        )
}
