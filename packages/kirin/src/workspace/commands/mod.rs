//! Commands that act on windows, projects, imports, layout, tabs, and the palette.
//!
//! Panels register their own commands.

pub mod availability;
pub mod dispatch;
pub mod keys;
pub mod menu_trigger;
pub mod menus;
pub mod native_menu;

use crate::state::App;
use crate::state::commands::{CommandState, Invocation};
use kirin_app::commands::{self, Command};
use zgui::prelude::*;

use crate::workspace::dock::workspaces::Workspaces;
use crate::workspace::frame::{Frame, Workspace};

/// Returns the workspace that a command acts on, or `None` if its window has closed.
fn workspace(invocation: &Invocation) -> Option<Workspace> {
    Workspaces::get().workspace_untracked(invocation.window)
}

fn on_workspace(command: &Command, run: impl Fn(Workspace) + 'static) {
    let app = App::get();
    app.commands.register(command, move |invocation| {
        if let Some(workspace) = workspace(invocation) {
            run(workspace);
        }
    });
}

/// Registers a handler that also receives the frame where the command was run.
fn on_frame(command: &Command, run: impl Fn(Frame, Workspace) + 'static) {
    let app = App::get();
    app.commands.register(command, move |invocation| {
        if let (Some(frame), Some(workspace)) = (
            Workspaces::get().asked_in(invocation),
            workspace(invocation),
        ) {
            run(frame, workspace);
        }
    });
}

pub fn register() {
    let app = App::get();
    // Windows and projects.
    on_workspace(&commands::NEW_WINDOW, |_| {
        crate::workspace::session::startup::open_window(None);
    });
    on_frame(&commands::CLOSE_WINDOW, |frame, workspace| {
        if frame.is_detached() {
            crate::workspace::dock::detached::close(frame);
        } else {
            crate::workspace::session::projects::close_window(workspace);
        }
    });
    on_frame(&commands::QUIT, |frame, _| {
        crate::workspace::session::projects::quit(frame)
    });
    on_workspace(&commands::IMPORT, |w| {
        crate::workspace::session::import::choose(w, false)
    });
    on_workspace(&commands::OPEN_PROJECT, choose_project);
    for (id, choose) in [(&commands::SAVE, false), (&commands::SAVE_AS, true)] {
        on_workspace(id, move |workspace| {
            if let Some(image) = workspace.project() {
                crate::workspace::session::projects::save_project(workspace, image, choose, |_| {});
            }
        });
    }
    on_workspace(&commands::EXPORT_PROGRAM, |workspace| {
        if let Some(image) = workspace.active_image_untracked() {
            crate::workspace::session::projects::export_program(workspace, image);
        }
    });
    on_workspace(&commands::CLOSE_PROJECT, |workspace| {
        if let Some(image) = workspace.project() {
            crate::workspace::session::projects::close_project(workspace, image);
        }
    });
    on_workspace(
        &commands::CANCEL_ANALYSIS,
        crate::workspace::session::import::cancel,
    );

    // Layout and tabs.
    on_workspace(
        &commands::RESET_LAYOUT,
        crate::workspace::dock::layout::reset,
    );
    on_workspace(
        &commands::RESTORE_LAYOUT,
        crate::workspace::dock::layout::restore,
    );
    on_workspace(
        &commands::MOVE_PANEL,
        crate::workspace::dock::panel_movement::open,
    );
    on_frame(&commands::DETACH_PANEL, |frame, _| {
        crate::workspace::dock::detached::detach_focused(frame)
    });
    on_frame(&commands::NEXT_TAB, |frame, _| frame.dock.next_tab(true));
    on_frame(&commands::PREVIOUS_TAB, |frame, _| {
        frame.dock.next_tab(false)
    });
    let tabs = [
        &commands::TAB_1,
        &commands::TAB_2,
        &commands::TAB_3,
        &commands::TAB_4,
        &commands::TAB_5,
        &commands::TAB_6,
        &commands::TAB_7,
        &commands::TAB_8,
        &commands::TAB_9,
    ];
    for (index, command) in tabs.into_iter().enumerate() {
        on_frame(command, move |frame, _| frame.dock.tab(index + 1));
    }
    on_frame(&commands::NEW_TAB, |frame, _| frame.dock.open_add_menu());
    on_frame(&commands::CLOSE_TAB, crate::workspace::dock::tabs::close);

    // The palette and finder open in the window where the command was run.
    on_frame(&commands::COMMANDS, |frame, _| {
        crate::workspace::palette::open(frame, false)
    });
    on_frame(&commands::FIND, |frame, _| {
        crate::workspace::palette::open(frame, true)
    });

    on_workspace(&commands::UNDO_KNOWLEDGE, |w| {
        if let Some(context) = w.active_context_untracked() {
            crate::project::knowledge::undo(&context);
        }
    });
    on_workspace(&commands::REDO_KNOWLEDGE, |w| {
        if let Some(context) = w.active_context_untracked() {
            crate::project::knowledge::redo(&context);
        }
    });

    app.commands.register_with_state(
        &commands::TOGGLE_FULLSCREEN,
        |invocation| {
            if let Some(here) = &invocation.here {
                let full = here.fullscreen().get_untracked().is_some();
                here.set_fullscreen((!full).then_some(FullscreenMode::Borderless));
            }
        },
        |invocation| {
            let full = invocation
                .here
                .as_ref()
                .is_some_and(|here| here.fullscreen().get().is_some());
            CommandState::READY.checked(full)
        },
    );
    let clipboard = try_use_clipboard();
    on_workspace(&commands::COPY_ADDRESS, move |workspace| {
        if let (Some(context), Some(clipboard)) = (workspace.active_context_untracked(), &clipboard)
        {
            clipboard.set_text(
                ClipboardKind::Standard,
                format!("0x{:x}", context.address()),
            );
        }
    });
    on_workspace(&commands::SHOW_LOGS, |_| {
        if let Some(folder) = kirin_app::diagnostics::logs_directory() {
            let _ = std::fs::create_dir_all(&folder);
            if let Err(error) = opener::open(&folder) {
                log::warn!(target: "kirin::ui", "Could not open {}: {error}", folder.display());
            }
        }
    });
}

fn choose_project(workspace: Workspace) {
    Workspaces::get().spawn(workspace.key, async move {
        let chosen = crate::widgets::dialogs::pick_file(crate::widgets::dialogs::PickFile {
            title: tr!("project-open-dialog-title"),
            filter: Some((
                tr!("project-file-filter"),
                vec![kirin_app::project::EXTENSION.into()],
            )),
            ..Default::default()
        })
        .await;
        let _zone = zgui::reactive::enter_non_reactive_zone();
        if let Some(path) = chosen.into_iter().next() {
            crate::workspace::session::projects::open_project(workspace, path);
        }
    });
}

#[cfg(test)]
mod tests {
    use zgui::reactive::Owner;

    #[test]
    fn every_builtin_command_has_a_handler() {
        zgui::reactive::install().ok();
        let owner = Owner::new();
        owner.with(|| {
            let app = crate::state::App::provide(
                crate::theme::Fonts::default(),
                Ok(kirin_app::preferences::Preferences::default()),
            );
            crate::register();
            let missing: Vec<_> = kirin_app::commands::BUILTINS
                .iter()
                .filter(|command| app.commands.command(&command.id).is_none())
                .map(|command| &command.id)
                .collect();
            assert!(missing.is_empty(), "no handler for {missing:?}");
        });
    }
}
