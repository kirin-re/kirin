//! Connection between project files and windows.
//!
//! This module opens, saves, and closes projects. It also closes windows, quits Kirin, and asks
//! about unsaved changes. The file operations themselves are in `crate::project::files`.
//!
//! Kirin maps any image of a project to that project, whether the image is a static library member
//! or a file added to the project. Each main window has at most one project. Edits go to a private
//! working copy as they are made, and only Save writes the project file.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use crate::analysis::runs::Target;
use crate::project::files::{self as core_project, Load, Opening};
use crate::state::App;
use crate::state::hub::WindowKey;
use crate::widgets::notifications::Tone;
use kirin_app::navigation::PanelId;
use kirin_app::project::Orphan;
use zgui::prelude::*;

use crate::widgets::dialogs::{Decision, Prompt};
use crate::workspace::dock::workspaces::Workspaces;
use crate::workspace::frame::{Banner, Frame, Workspace};

//
// MARK: Opening
//

/// Returns `true` if an unsaved decompiler edit blocks closing views.
///
/// In that case, a warning toast appears in `frame`.
pub fn drafts_block(frame: Frame) -> bool {
    let open = App::get()
        .hub
        .annotation_drafts
        .with_untracked(|d| !d.is_empty());
    if open {
        frame.toast(Tone::Warning, tr!("finish-decompiler-edit"));
    }
    open
}

/// Opens a project file.
///
/// A project that is already open is shown where it is. Otherwise, it opens in `workspace`, or in a
/// new window if `workspace` is occupied.
pub fn open_project(workspace: Workspace, file: PathBuf) {
    Workspaces::get().spawn(workspace.key, async move {
        let already = core_project::already_open(file.clone()).await;
        let _zone = zgui::reactive::enter_non_reactive_zone();
        match already {
            Some(image) => show_open_project(workspace, &image, AlreadyOpen::Project),
            None if workspace.occupied() => {
                crate::workspace::session::startup::open_window_then(move |workspace| {
                    load(workspace, Load::File(file))
                });
            }
            None => load(workspace, Load::File(file)),
        }
    });
}

/// Recovers a working copy that a stopped Kirin left.
///
/// The project opens in `workspace` if that window is free. Otherwise, it opens in a new window.
///
/// Calls `then` with whether the project opened.
pub fn recover_project(workspace: Workspace, orphan: Orphan, then: impl FnOnce(bool) + 'static) {
    let recover = move |workspace: Workspace| {
        Workspaces::get().spawn(workspace.key, async move {
            then(open_in(workspace, Load::Recovered(orphan)).await);
        });
    };
    if workspace.occupied() {
        crate::workspace::session::startup::open_window_then(recover);
    } else {
        recover(workspace);
    }
}

/// Kind of file that the user tried to open while the project that contains it was already open.
#[derive(Clone, Copy)]
pub enum AlreadyOpen {
    /// Project file.
    Project,
    /// Binary that an import would have added.
    File,
}

/// Shows the open project that contains `image` in its window and displays a toast.
pub fn show_open_project(workspace: Workspace, image: &str, what: AlreadyOpen) {
    let owner = App::get()
        .hub
        .projects
        .with_untracked(|p| p.get(image).map(|project| project.window));
    let other = owner
        .filter(|owner| *owner != workspace.key)
        .and_then(|owner| Workspaces::get().workspace_untracked(owner));
    match other {
        Some(other) => {
            // The message also appears here, since the compositor may not raise the other window.
            let message = match what {
                AlreadyOpen::Project => tr!("workspace-project-open-in-other-window"),
                AlreadyOpen::File => tr!("workspace-file-open-in-other-window"),
            };
            workspace.frame.toast(Tone::Info, message);
            if let Some(handle) = other.frame.handle() {
                handle.focus();
            }
            reveal_project(image);
        }
        None => {
            reveal_project(image);
            let message = match what {
                AlreadyOpen::Project => tr!("workspace-project-already-open"),
                AlreadyOpen::File => tr!("workspace-file-already-open"),
            };
            workspace.frame.toast(Tone::Info, message);
        }
    }
}

/// Shows a view of the project that contains `image`.
fn reveal_project(image: &str) {
    if let Some(view) = core_project::views_of(image).first() {
        crate::workspace::dock::shell::show_panel(*view);
    }
}

fn load(workspace: Workspace, load: Load) {
    Workspaces::get().spawn(workspace.key, async move {
        open_in(workspace, load).await;
    });
}

/// Opens `load` in `workspace`.
///
/// # Returns
///
/// Returns `true` if the project is shown. Returns `false` in these cases:
///
/// - The project could not be opened. A banner in the window describes the error.
/// - A later open in the same window replaced this one.
async fn open_in(workspace: Workspace, load: Load) -> bool {
    let label = load.label();
    workspace.dismiss_banner("open");
    let (request, generation) = workspace.opening.begin(label.clone());
    let result = core_project::open(load.clone(), request).await;
    let _zone = zgui::reactive::enter_non_reactive_zone();
    if !workspace.opening.finish(generation) {
        if let Ok(Opening::Opened(opened)) = result {
            opened.discard();
        }
        return false;
    }
    match result {
        Ok(Opening::Opened(opened)) => {
            let file = load.file();
            for program in core_project::adopt(&load, *opened, workspace.key) {
                // Analysis that the cache no longer contains runs again in the background with the
                // options stored in the project.
                let target = Target::imported(&program.prepared);
                crate::workspace::dock::views::open(workspace, program.prepared, file.clone());
                if let Some(options) = program.pending {
                    crate::workspace::session::import::analyze_again(target, options);
                }
            }
            crate::extensions::on_program_opened(workspace);
            log::info!(target: "kirin::ui", "Opened project {label}");
            true
        }
        Ok(Opening::AlreadyOpen(image)) => {
            show_open_project(workspace, &image, AlreadyOpen::Project);
            true
        }
        Err(error) => {
            workspace.show_banner(Banner {
                key: "open",
                tone: Tone::Error,
                title: Some(tr!("workspace-open-failed", project = label.as_str())),
                message: error,
                retry: None,
            });
            false
        }
    }
}

//
// MARK: Saving and closing
//

/// Returns the save path from `KIRIN_DEBUG_SAVE_AS`, which skips the file picker in debug builds.
///
/// Release builds always return `None`. The file picker of the desktop cannot be driven in a test
/// compositor, so headless UI checks set the variable instead.
fn debug_save_path() -> Option<PathBuf> {
    if !cfg!(debug_assertions) {
        return None;
    }
    std::env::var_os("KIRIN_DEBUG_SAVE_AS").map(PathBuf::from)
}

/// Saves the project that contains `image`, prompting for a file if needed or if `choose` is set.
///
/// Calls `then` with whether the project was saved.
pub fn save_project(
    workspace: Workspace,
    image: String,
    choose: bool,
    then: impl FnOnce(bool) + 'static,
) {
    let mut choose = choose;
    if let Some(path) = debug_save_path() {
        let path = kirin_app::project::with_extension(&path);
        App::get().hub.projects.update(|p| {
            if let Some(state) = p.get_mut(&image)
                && (choose || state.file.is_none())
            {
                state.file = Some(path);
            }
        });
        choose = false;
    }
    let here = workspace.frame.window_id();
    Workspaces::get().spawn(workspace.key, async move {
        let saved = core_project::save(image, choose, here).await;
        let _zone = zgui::reactive::enter_non_reactive_zone();
        match saved {
            Some(saved) => {
                let workspaces = Workspaces::get();
                workspaces.recent.update(|recent| {
                    recent.opened(saved.file.clone());
                    recent.set_label(saved.file, saved.title, saved.detail);
                });
                workspaces.touch();
                then(true);
            }
            None => then(false),
        }
    });
}

/// Closes every view of the project that contains `image` after prompting about unsaved changes.
pub fn close_project(workspace: Workspace, image: String) {
    if drafts_block(workspace.frame) {
        return;
    }
    let Some((modified, title)) = core_project::modified(&image) else {
        return;
    };
    if !modified {
        remove_project(&image);
        return;
    }
    workspace.frame.ask(Prompt::unsaved(
        tr!("workspace-unsaved-title", project = title.as_str()),
        tr!("workspace-unsaved-body"),
        tr!("save"),
        move |decision| {
            let image = image.clone();
            match decision {
                Decision::Save => save_project(workspace, image.clone(), false, move |saved| {
                    if saved {
                        remove_project(&image);
                    }
                }),
                Decision::Discard => remove_project(&image),
                Decision::Cancel => {}
            }
        },
    ));
}

/// Forgets the project that contains `image` and closes its views without asking.
pub(crate) fn remove_project(image: &str) {
    let views = core_project::views_of(image);
    // The project is forgotten first so that closing its views does not prompt again.
    crate::project::knowledge::close(image);
    for view in views {
        remove_panel(view);
    }
}

//
// MARK: Panels
//

thread_local! {
    /// Panels removed from their dock whose models are not disposed of yet.
    ///
    /// Removed panels no longer count as views of their project.
    static REMOVING: std::cell::RefCell<std::collections::BTreeSet<PanelId>> =
        const { std::cell::RefCell::new(std::collections::BTreeSet::new()) };
}

fn removing(id: PanelId) -> bool {
    REMOVING.with_borrow(|r| r.contains(&id))
}

/// Returns the image and title of `panel`'s project if `panel` is its last view with unsaved
/// changes.
///
/// Removed views do not count as other views of the project.
fn last_view_of_modified(panel: PanelId) -> Option<(String, String)> {
    let image = App::get().hub.image_of_untracked(panel)?;
    let (modified, title) = core_project::modified(&image)?;
    let others = core_project::views_of(&image)
        .into_iter()
        .any(|view| view != panel && !removing(view));
    (modified && !others).then_some((image, title))
}

/// Closes panel `id`, matching its close button.
///
/// If it is the last view of a project with unsaved changes, the user is asked whether to save
/// first.
pub fn close_panel(id: PanelId) {
    if App::get().panels.kind(id) == Some(crate::workspace::dock::panel_kinds::WELCOME) {
        return;
    }
    let workspaces = Workspaces::get();
    let Some(frame) = workspaces.frame_of(id) else {
        remove_panel(id);
        return;
    };
    // Program views and decompilers remain open while they contain an unsaved decompiler edit.
    if blocks_close(id) && drafts_block(frame) {
        return;
    }
    let Some((image, title)) = last_view_of_modified(id) else {
        remove_panel(id);
        return;
    };
    let Some(workspace) = workspaces.workspace_untracked(frame.main) else {
        return;
    };
    frame.ask(Prompt::unsaved(
        tr!("workspace-unsaved-title", project = title.as_str()),
        tr!("workspace-unsaved-last-view"),
        tr!("save"),
        move |decision| {
            let image = image.clone();
            match decision {
                Decision::Save => save_project(workspace, image, false, move |saved| {
                    if saved {
                        remove_panel(id);
                    }
                }),
                Decision::Discard => {
                    // The project is forgotten first so that closing the view does not prompt.
                    crate::project::knowledge::close(&image);
                    remove_panel(id);
                }
                Decision::Cancel => {}
            }
        },
    ));
}

/// Prompts to rename program `image` in its project.
pub fn rename_program(workspace: Workspace, image: String) {
    let app = App::get();
    let info = app.hub.projects.with_untracked(|projects| {
        let state = projects.get(&image)?;
        let blocker = state.blocker();
        let document = state.document.clone();
        let program_name = state
            .program(&image)
            .map(|p| p.name.clone())
            .unwrap_or_else(|| image.clone());
        Some((blocker, document, program_name))
    });
    let Some((blocker, document, program_name)) = info else {
        return;
    };
    if let Some(reason) = blocker {
        workspace.frame.toast(Tone::Error, reason);
        return;
    }
    let Some(document) = document else {
        return;
    };
    // Store the edited text outside the reactive graph because callers such as popovers dispose
    // their owner as soon as they close, before the prompt is submitted.
    let name = Rc::new(RefCell::new(program_name.clone()));
    let body_name = Rc::clone(&name);
    let body = move || {
        use zgui_ui::prelude::*;
        let value = RwSignal::new_local(body_name.borrow().clone());
        let on_change = {
            let body_name = Rc::clone(&body_name);
            UnsyncCallback::new(move |next: String| {
                *body_name.borrow_mut() = next;
            })
        };
        let node = NodeRef::new();
        crate::forms::frame::autofocus(node);
        AnyView::new(view! {
            Input(
                value = value,
                on_change = on_change,
                placeholder = tr!("workspace-rename-program-placeholder"),
                node_ref = node
            )
        })
    };
    let submit_image = image.clone();
    let submit_document = document.clone();
    let submit_name = name;
    let submit = move || {
        let next = submit_name.borrow().clone();
        if next.trim().is_empty() {
            workspace
                .frame
                .toast(Tone::Error, tr!("project-program-name-empty"));
            return;
        }
        let image = submit_image.clone();
        let document = submit_document.clone();
        Workspaces::get().spawn(workspace.key, async move {
            let result = blocking(move || {
                let updated = kirin_app::project::rename_program(&document, &image, &next)?;
                Ok::<_, String>((image, next.trim().to_owned(), updated))
            })
            .await;
            let _zone = zgui::reactive::enter_non_reactive_zone();
            match result {
                Ok((image, name, updated)) => {
                    crate::project::knowledge::rename_program(&image, name, updated);
                }
                Err(error) => workspace.frame.toast(Tone::Error, error),
            }
        });
    };
    workspace.frame.ask(
        Prompt::new(
            tr!(
                "workspace-rename-program-title",
                program = program_name.as_str(),
            ),
            tr!("workspace-rename-program-description"),
        )
        .with_body(body)
        .with_choices([
            crate::widgets::dialogs::Choice::normal(tr!("cancel"), || {}),
            crate::widgets::dialogs::Choice::primary(
                tr!("workspace-rename-program-action"),
                submit,
            ),
        ]),
    );
}

/// Prompts for a destination path and exports the binary bytes of `image` from its project.
pub fn export_program(workspace: Workspace, image: String) {
    let app = App::get();
    let info = app.hub.projects.with_untracked(|projects| {
        let state = projects.get(&image)?;
        let document = state.document.clone()?;
        let program = state.program(&image)?;
        let file_name = kirin_app::project::export_file_name(program);
        Some((document, file_name))
    });
    let Some((document, file_name)) = info else {
        return;
    };
    Workspaces::get().spawn(workspace.key, async move {
        let Some(destination) =
            crate::widgets::dialogs::save_file(crate::widgets::dialogs::SaveFile {
                title: tr!("workspace-export-program-title"),
                name: Some(file_name),
                ..Default::default()
            })
            .await
        else {
            return;
        };
        let display = kirin_app::text::file_name(&destination);
        let result =
            blocking(move || kirin_app::project::export_program(&document, &image, &destination))
                .await;
        let _zone = zgui::reactive::enter_non_reactive_zone();
        match result {
            Ok(()) => workspace.frame.toast(
                Tone::Info,
                tr!("workspace-export-program-done", file = display),
            ),
            Err(error) => workspace.frame.toast(Tone::Error, error),
        }
    });
}

/// Prompts to remove program `image` from its project, closing its views if confirmed.
pub fn remove_program(workspace: Workspace, image: String) {
    let app = App::get();
    let info = app.hub.projects.with_untracked(|projects| {
        let state = projects.get(&image)?;
        if state.programs.len() <= 1 {
            return None;
        }
        let blocker = state.blocker();
        let document = state.document.clone();
        let program_name = state
            .program(&image)
            .map(|p| p.name.clone())
            .unwrap_or_else(|| image.clone());
        let project_title = state.title();
        let file = state.file.clone();
        let remaining = state.programs.iter().find(|p| p.image != image).cloned()?;
        Some((
            blocker,
            document,
            program_name,
            project_title,
            file,
            remaining,
        ))
    });
    let Some((blocker, document, program_name, project_title, file, remaining)) = info else {
        return;
    };
    if let Some(reason) = blocker {
        workspace.frame.toast(Tone::Error, reason);
        return;
    }
    let Some(document) = document else {
        return;
    };
    let open_views: Vec<PanelId> = app.hub.contexts.with_untracked(|ctxs| {
        ctxs.iter()
            .filter(|(_, ctx)| ctx.program.id == image)
            .map(|(id, _)| *id)
            .collect()
    });
    if !open_views.is_empty() && drafts_block(workspace.frame) {
        return;
    }
    workspace.frame.ask(Prompt::confirm(
        tr!(
            "workspace-remove-program-title",
            program = program_name.as_str(),
            project = project_title.as_str(),
        ),
        tr!("workspace-remove-program-description"),
        tr!("workspace-remove-program-action"),
        crate::widgets::dialogs::ButtonStyle::Destructive,
        move || {
            let app = App::get();
            let has_other_open_view = app.hub.contexts.with_untracked(|ctxs| {
                let project_images = app.hub.projects.with_untracked(|projects| {
                    projects.get(&image).map(|s| s.images()).unwrap_or_default()
                });
                ctxs.values()
                    .any(|ctx| ctx.program.id != image && project_images.contains(&ctx.program.id))
            });
            let image = image.clone();
            let document = document.clone();
            let remaining = remaining.clone();
            let file = file.clone();
            Workspaces::get().spawn(workspace.key, async move {
                let result = blocking(move || {
                    let next = kirin_app::project::remove_program(&document, &image)?;
                    let replacement = if has_other_open_view {
                        None
                    } else {
                        let (opened, pending) = kirin_app::analysis::open::OpenRequest::default()
                            .load_program(&remaining)?;
                        Some((opened.prepare()?, pending))
                    };
                    Ok::<_, String>((next, replacement, remaining.image, image))
                })
                .await;
                let _zone = zgui::reactive::enter_non_reactive_zone();
                match result {
                    Ok((next, replacement, remaining_image, removed_image)) => {
                        crate::project::knowledge::remove_program(
                            &remaining_image,
                            &removed_image,
                            next,
                        );
                        if let Some((prepared, pending)) = replacement {
                            let target = crate::analysis::runs::Target::imported(&prepared);
                            crate::workspace::dock::views::open(workspace, prepared, file);
                            if let Some(options) = pending {
                                crate::workspace::session::import::analyze_again(target, options);
                            }
                        }
                        let panels: Vec<PanelId> = App::get().hub.contexts.with_untracked(|ctxs| {
                            ctxs.iter()
                                .filter(|(_, ctx)| ctx.program.id == removed_image)
                                .map(|(id, _)| *id)
                                .collect()
                        });
                        for panel in panels {
                            remove_panel(panel);
                        }
                    }
                    Err(error) => workspace.frame.toast(Tone::Error, error),
                }
            });
        },
    ));
}

/// Returns `true` if panel `id` is a program view or contains an unsaved decompiler edit.
///
/// The caller checks this together with `drafts_block`, so these panels remain open only while an
/// edit is unsaved.
fn blocks_close(id: PanelId) -> bool {
    let app = App::get();
    app.panels.kind(id) == Some(crate::workspace::dock::panel_kinds::PROGRAM)
        || app
            .hub
            .annotation_drafts
            .with_untracked(|d| d.contains(&id))
}

/// Removes panel `id` from its window and disposes of it.
///
/// If `id` is the last view of a project with unsaved changes, the user is asked whether to save
/// first. Choosing Cancel puts the view back.
///
/// A project left without any views closes, and so does a detached window left without panels.
pub fn remove_panel(id: PanelId) {
    let workspaces = Workspaces::get();
    let frame = workspaces.frame_of(id);
    let unsettled = last_view_of_modified(id);
    if let Some(frame) = frame {
        let last_in_workspace = workspaces
            .workspace_untracked(frame.main)
            .filter(|workspace| last_view_in_workspace(*workspace, id));
        if let Some(workspace) = last_in_workspace {
            crate::workspace::dock::layout::stash_project_layout(workspace);
        }
        frame.dock.remove(id);
        if let Some(workspace) = last_in_workspace {
            crate::workspace::dock::layout::enter_welcome_mode(workspace);
        }
    }
    REMOVING.with_borrow_mut(|r| r.insert(id));
    match (unsettled, frame) {
        (Some((image, title)), Some(frame)) => {
            let Some(workspace) = workspaces.workspace_untracked(frame.main) else {
                dispose(id, frame);
                return;
            };
            frame.ask(Prompt::unsaved(
                tr!("workspace-unsaved-title", project = title.as_str()),
                tr!("workspace-unsaved-closed-last-view"),
                tr!("save"),
                move |decision| {
                    let image = image.clone();
                    match decision {
                        Decision::Save => save_project(workspace, image, false, move |saved| {
                            if saved {
                                dispose(id, frame);
                            } else {
                                reopen(id, frame);
                            }
                        }),
                        Decision::Discard => {
                            crate::project::knowledge::close(&image);
                            dispose(id, frame);
                        }
                        Decision::Cancel => reopen(id, frame),
                    }
                },
            ));
        }
        (_, Some(frame)) => dispose(id, frame),
        (_, None) => after_unmount(vec![id], move || {
            forget(id);
            REMOVING.with_borrow_mut(|r| r.remove(&id));
        }),
    }
}

/// Returns `true` if panel `id` is the only program view left in the main dock of `workspace`.
fn last_view_in_workspace(workspace: Workspace, id: PanelId) -> bool {
    App::get().panels.kind(id) == Some(crate::workspace::dock::panel_kinds::PROGRAM)
        && workspace
            .views()
            .into_iter()
            .all(|view| view == id || removing(view))
}

/// Disposes of removed panel `id` once its view has unmounted.
///
/// A project left without views closes, and so does a detached window left without panels.
fn dispose(id: PanelId, frame: Frame) {
    let image = App::get().hub.image_of_untracked(id);
    after_unmount(vec![id], move || {
        forget(id);
        REMOVING.with_borrow_mut(|r| r.remove(&id));
        if let Some(image) = image
            && !core_project::still_open(&image)
            && core_project::modified(&image).is_some_and(|(modified, _)| !modified)
        {
            crate::project::knowledge::close(&image);
        }
    });
    if frame.is_detached() && frame.dock.panels().is_empty() {
        crate::workspace::dock::detached::remove(frame);
    }
}

/// Puts removed panel `id` back into its own window if that window still exists. Otherwise, the
/// panel goes into the main window.
fn reopen(id: PanelId, frame: Frame) {
    REMOVING.with_borrow_mut(|r| r.remove(&id));
    let workspaces = Workspaces::get();
    let target = workspaces
        .frame(frame.own)
        .or_else(|| workspaces.workspace_untracked(frame.main).map(|w| w.frame));
    if let Some(target) = target {
        target.dock.insert(
            id,
            crate::workspace::dock::shell::place_for(target.dock, id),
        );
        crate::workspace::dock::shell::placed(id, target.main);
        // Restore the project layout if cancelling put the last program view back into a welcome dock.
        if let Some(workspace) = workspaces.workspace_untracked(target.main)
            && workspace.has_views()
        {
            crate::workspace::dock::layout::enter_project_mode(workspace, id);
        }
    }
}

/// Runs `then` once the content of every panel in `panels` has unmounted.
///
/// `then` can then dispose of what that content read. A panel that was never mounted (e.g. one
/// already removed from every dock) counts as unmounted.
pub fn after_unmount(panels: Vec<PanelId>, then: impl FnOnce() + 'static) {
    let mounts = crate::workspace::dock::dock_host::Mounts::get();
    crate::state::tasks::run(async move {
        crate::state::tasks::until(move || {
            panels.iter().all(|panel| mounts.content(*panel).is_none())
        })
        .await;
        let _zone = zgui::reactive::enter_non_reactive_zone();
        then();
    });
}

/// Disposes of the model of panel `id` and also of its program source and context, if it has them.
pub fn forget(id: PanelId) {
    let app = App::get();
    if app
        .hub
        .sources
        .with_untracked(|s| s.programs.contains_key(&id))
    {
        app.hub.sources.update(|s| s.close(id));
    }
    app.panels.remove(id);
    if app.hub.contexts.with_untracked(|c| c.contains_key(&id)) {
        app.hub.contexts.update(|c| {
            c.remove(&id);
        });
    }
}

/// Closes the projects of `window` that have no open views and no unsaved changes.
pub fn views_closed(window: WindowKey) {
    let images: Vec<String> = App::get().hub.projects.with_untracked(|p| {
        p.iter()
            .filter(|(_, state)| state.window == window)
            .map(|(image, _)| image.clone())
            .collect()
    });
    for image in images {
        // A project with unsaved changes is asked about when its last view closes, so it remains
        // open here.
        if !core_project::still_open(&image)
            && core_project::modified(&image).is_some_and(|(modified, _)| !modified)
        {
            crate::project::knowledge::close(&image);
        }
    }
}

//
// MARK: Windows and quitting
//

/// Closes `workspace`'s window and its project after prompting about unsaved changes.
///
/// Closing the last window quits instead.
pub fn close_window(workspace: Workspace) {
    let workspaces = Workspaces::get();
    if crate::project::cleanup::quitting() {
        return;
    }
    if drafts_block(workspace.frame) {
        return;
    }
    if workspaces.all().len() <= 1 {
        quit(workspace.frame);
        return;
    }
    let Some(image) = workspace.project() else {
        remove_window(workspace);
        return;
    };
    let Some((modified, title)) = core_project::modified(&image) else {
        remove_window(workspace);
        return;
    };
    if !modified {
        remove_project(&image);
        remove_window(workspace);
        return;
    }
    workspace.frame.ask(Prompt::unsaved(
        tr!("workspace-unsaved-title", project = title.as_str()),
        tr!("workspace-unsaved-body"),
        tr!("save"),
        move |decision| {
            let image = image.clone();
            match decision {
                Decision::Save => save_project(workspace, image.clone(), false, move |saved| {
                    if saved {
                        remove_project(&image);
                        remove_window(workspace);
                    }
                }),
                Decision::Discard => {
                    remove_project(&image);
                    remove_window(workspace);
                }
                Decision::Cancel => {}
            }
        },
    ));
}

/// Removes a main window after its project has closed, together with its detached windows and
/// panels.
fn remove_window(workspace: Workspace) {
    let workspaces = Workspaces::get();
    workspace.opening.cancel();
    for detached in workspaces.detached_of(workspace.key) {
        crate::workspace::dock::detached::remove(detached.frame);
    }
    workspaces.unregister(workspace.key);
    // The panels leave the dock first so that no view reads a model that is being disposed.
    let panels = workspace.dock().panels();
    for panel in &panels {
        workspace.dock().remove(*panel);
    }
    after_unmount(panels.clone(), move || {
        for panel in panels {
            forget(panel);
        }
    });
    workspaces.close_and_dispose(workspace.key, workspace.frame.handle());
}

/// Quits once every modified project is saved or discarded.
///
/// Prompts appear in `frame`'s window.
pub fn quit(frame: Frame) {
    let workspaces = Workspaces::get();
    if crate::project::cleanup::quitting() {
        return;
    }
    let Some(workspace) = workspaces.workspace_untracked(frame.main) else {
        return;
    };
    let modified = core_project::modified_projects();
    let (title, description, save) = match modified.as_slice() {
        [] => {
            finish_quit();
            return;
        }
        [(_, title)] => (
            tr!("workspace-unsaved-quit-title", project = title.as_str()),
            tr!("workspace-unsaved-body"),
            tr!("save"),
        ),
        [(_, first), (_, second)] => (
            tr!("workspace-unsaved-quit-title-many", count = 2),
            tr!(
                "workspace-unsaved-quit-body-two",
                first = first.as_str(),
                second = second.as_str(),
            ),
            tr!("save-all"),
        ),
        [(_, first), (_, second), rest @ ..] => (
            tr!("workspace-unsaved-quit-title-many", count = modified.len()),
            tr!(
                "workspace-unsaved-quit-body-more",
                first = first.as_str(),
                second = second.as_str(),
                others = rest.len(),
            ),
            tr!("save-all"),
        ),
    };
    let images: Rc<Vec<String>> = Rc::new(modified.into_iter().map(|(image, _)| image).collect());
    frame.ask(Prompt::unsaved(
        title,
        description,
        save,
        move |decision| match decision {
            Decision::Save => save_then_quit(workspace, images.to_vec()),
            Decision::Discard => finish_quit(),
            Decision::Cancel => {}
        },
    ));
}

fn save_then_quit(workspace: Workspace, mut images: Vec<String>) {
    let Some(image) = images.pop() else {
        finish_quit();
        return;
    };
    // Each project is saved from the window that contains it.
    let owner = App::get()
        .hub
        .projects
        .with_untracked(|p| p.get(&image).map(|s| s.window))
        .and_then(|key| Workspaces::get().workspace_untracked(key))
        .unwrap_or(workspace);
    save_project(owner, image, false, move |saved| {
        // A cancelled Save As cancels quitting.
        if saved {
            save_then_quit(workspace, images);
        }
    });
}

/// Quits Kirin. Writes the session and recent files and deletes every working copy.
///
/// Untitled projects close first, since a later session could not reopen them.
fn finish_quit() {
    let workspaces = Workspaces::get();
    for workspace in workspaces.all() {
        for image in core_project::untitled_of(workspace.key) {
            remove_project(&image);
        }
    }
    // The session is taken now so that it includes the views that are still open.
    let session = crate::workspace::session::startup::snapshot();
    core_project::finish_quit(move || {
        crate::state::tasks::run(async move {
            workspaces.recent.flush().await;
            workspaces.session.flush(session).await;
            if let Some(windows) = App::get().dialogs.registry() {
                windows.quit();
            }
        });
    });
}
