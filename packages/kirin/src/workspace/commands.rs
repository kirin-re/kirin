//! Handlers for the commands that act on windows, projects, imports, the layout, tabs and the
//! palette.
//!
//! Panels register their own commands. The Decompiler, Inventory and Context commands are only
//! registered here as a fallback, when the panel module has not registered them.

use crate::state::App;
use crate::state::commands::{CommandState, Invocation};
use zgui::prelude::*;

use crate::workspace::frame::{Frame, Workspace};
use crate::workspace::layout::Role;
use crate::workspace::workspaces::Workspaces;

/// Returns the main window a command acts on.
fn workspace(invocation: &Invocation) -> Option<Workspace> {
    Workspaces::get().workspace_untracked(invocation.window)
}

/// Returns the window a command was asked in.
///
/// That is a detached window of its main window, or the main window itself.
fn frame(invocation: &Invocation) -> Option<Frame> {
    let workspaces = Workspaces::get();
    let here = invocation.here.as_ref().map(WindowHandle::id);
    here.and_then(|id| {
        workspaces
            .frames()
            .into_iter()
            .find(|f| f.window_id() == Some(id))
    })
    .or_else(|| workspace(invocation).map(|w| w.frame))
}

fn on_workspace(app: App, id: &'static str, run: impl Fn(Workspace) + 'static) {
    app.commands.register(id, move |invocation| {
        if let Some(workspace) = workspace(invocation) {
            run(workspace);
        }
    });
}

fn on_frame(app: App, id: &'static str, run: impl Fn(Frame, Workspace) + 'static) {
    app.commands.register(id, move |invocation| {
        if let (Some(frame), Some(workspace)) = (frame(invocation), workspace(invocation)) {
            run(frame, workspace);
        }
    });
}

/// Registers what only a crate might register, unless one did.
fn fallback(app: App, id: &'static str, run: impl Fn(Workspace) + 'static) {
    if !app.commands.exists(id) {
        on_workspace(app, id, run);
    }
}

pub fn register(app: App) {
    // Windows and projects.
    on_workspace(app, "kirin.new-window", |_| {
        crate::workspace::startup::open_window(None);
    });
    on_frame(app, "kirin.close-window", |frame, workspace| {
        if frame.is_detached() {
            crate::workspace::detached::close(frame);
        } else {
            crate::workspace::projects::close_window(workspace);
        }
    });
    on_frame(app, "kirin.quit", |frame, _| {
        crate::workspace::projects::quit(frame)
    });
    on_workspace(app, "kirin.import", |w| {
        crate::workspace::import::choose(w, false)
    });
    fallback(app, "kirin.import-raw", |w| {
        crate::workspace::import::choose(w, true)
    });
    on_workspace(app, "kirin.open-project", choose_project);
    for (id, choose) in [("kirin.save", false), ("kirin.save-as", true)] {
        on_workspace(app, id, move |workspace| {
            if let Some(image) = workspace.project() {
                crate::workspace::projects::save_project(workspace, image, choose, |_| {});
            }
        });
    }
    on_workspace(app, "kirin.close-project", |workspace| {
        if let Some(image) = workspace.project() {
            crate::workspace::projects::close_project(workspace, image);
        }
    });
    on_workspace(
        app,
        "kirin.cancel-analysis",
        crate::workspace::import::cancel,
    );

    // Layout and tabs.
    on_workspace(app, "kirin.reset-layout", crate::workspace::layout::reset);
    on_workspace(
        app,
        "kirin.restore-layout",
        crate::workspace::layout::restore,
    );
    on_workspace(
        app,
        "kirin.move-panel",
        crate::workspace::panel_movement::open,
    );
    on_frame(app, "kirin.detach-panel", |frame, _| {
        crate::workspace::detached::detach_focused(frame)
    });
    on_frame(app, "kirin.next-tab", |frame, _| {
        crate::workspace::tabs::step(frame, true)
    });
    on_frame(app, "kirin.previous-tab", |frame, _| {
        crate::workspace::tabs::step(frame, false)
    });
    for n in 1..=9usize {
        let id: &'static str = match n {
            1 => "kirin.tab-1",
            2 => "kirin.tab-2",
            3 => "kirin.tab-3",
            4 => "kirin.tab-4",
            5 => "kirin.tab-5",
            6 => "kirin.tab-6",
            7 => "kirin.tab-7",
            8 => "kirin.tab-8",
            _ => "kirin.tab-9",
        };
        on_frame(app, id, move |frame, _| {
            crate::workspace::tabs::select(frame, n)
        });
    }
    on_frame(app, "kirin.close-tab", crate::workspace::tabs::close);

    // The palette and the finder open in the window that asked.
    on_frame(app, "kirin.commands", |frame, _| {
        crate::workspace::palette::open(frame, false)
    });
    on_frame(app, "kirin.find", |frame, _| {
        crate::workspace::palette::open(frame, true)
    });

    // Panels added here where their own module does not add them.
    fallback(app, "kirin.inventory", |w| {
        crate::workspace::layout::open_in_sidebar(w, Role::Inventory)
    });
    fallback(app, "kirin.context", |w| {
        crate::workspace::layout::open_in_sidebar(w, Role::Context)
    });
    fallback(app, "kirin.decompiler", |w| {
        crate::workspace::layout::open_in_sidebar(w, Role::Decompiler)
    });
    fallback(app, "kirin.show-decompiler", show_decompiler);
    fallback(app, "kirin.undo-knowledge", |w| {
        if let Some(context) = w.active_context() {
            crate::project::knowledge::undo(&context);
        }
    });
    fallback(app, "kirin.redo-knowledge", |w| {
        if let Some(context) = w.active_context() {
            crate::project::knowledge::redo(&context);
        }
    });

    if !app.commands.exists("kirin.toggle-fullscreen") {
        app.commands.register_with_state(
            "kirin.toggle-fullscreen",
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
    }
    if !app.commands.exists("kirin.copy-address") {
        let clipboard = try_use_clipboard();
        on_workspace(app, "kirin.copy-address", move |workspace| {
            if let (Some(context), Some(clipboard)) = (workspace.active_context(), &clipboard) {
                clipboard.set_text(
                    ClipboardKind::Standard,
                    format!("0x{:x}", context.address()),
                );
            }
        });
    }
    if !app.commands.exists("kirin.show-logs") {
        on_workspace(app, "kirin.show-logs", |_| {
            if let Some(folder) = kirin_app::diagnostics::logs_directory() {
                let _ = std::fs::create_dir_all(&folder);
                crate::desktop::open(&folder);
            }
        });
    }
}

fn choose_project(workspace: Workspace) {
    spawn_local(async move {
        let chosen = crate::widgets::dialogs::pick_file(crate::widgets::dialogs::PickFile {
            title: "Open project".into(),
            filter: Some((
                "Kirin project".into(),
                vec![kirin_app::project::EXTENSION.into()],
            )),
            ..Default::default()
        })
        .await;
        let _zone = zgui::reactive::enter_non_reactive_zone();
        if let Some(path) = chosen.into_iter().next() {
            crate::workspace::projects::open_project(workspace, path);
        }
    });
}

/// Shows and focuses a decompiler in this window, adding one if the window has none.
///
/// The decompiler follows the program view, so it shows the function at the cursor.
fn show_decompiler(workspace: Workspace) {
    let app = App::get();
    let dock = workspace.dock();
    let found = dock
        .panels()
        .into_iter()
        .filter(|id| app.panels.kind(*id) == Some(crate::workspace::panel_kinds::DECOMPILER))
        .min_by_key(|id| match dock.region_of(*id) {
            Some(kirin_dock::Region::Side(kirin_dock::Side::Right)) => 0,
            Some(kirin_dock::Region::Center) => 1,
            Some(kirin_dock::Region::Side(kirin_dock::Side::Left)) => 2,
            _ => 3,
        });
    match found {
        Some(id) => dock.activate(id),
        None => crate::workspace::dispatch::run(workspace.frame, "kirin.decompiler"),
    }
}

/// Returns every command a menu or the command table names that nothing handles.
#[cfg(test)]
pub fn missing_handlers(app: App) -> Vec<String> {
    let mut ids: Vec<String> = crate::workspace::availability::registry()
        .commands
        .keys()
        .cloned()
        .collect();
    for menu in kirin_app::commands::MENUS {
        ids.extend(menu.ids().into_iter().map(str::to_owned));
    }
    ids.sort();
    ids.dedup();
    ids.into_iter()
        .filter(|id| !app.commands.exists(id))
        .collect()
}

#[cfg(test)]
mod tests {
    use zgui::reactive::Owner;

    #[test]
    fn every_command_and_menu_entry_has_a_handler() {
        zgui::reactive::install().ok();
        let owner = Owner::new();
        owner.with(|| {
            let app = crate::state::App::provide(crate::theme::Fonts::default());
            crate::register(app);
            let missing = super::missing_handlers(app);
            assert!(missing.is_empty(), "no handler for {missing:?}");
        });
    }
}
