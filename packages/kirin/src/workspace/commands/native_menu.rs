//! Native macOS menus.
//!
//! On macOS, the menus go to the system menubar instead of the title bar.
//!
//! macOS also expects an application menu and a Window menu. The application menu lists About,
//! Preferences, and Quit Kirin from Kirin's own menus and adds Services, Hide, and Show All. The
//! Window menu is placed before Help and contains Minimize and Zoom. Items show no keys, because
//! the window itself handles shortcuts.
//!
//! This code compiles on every platform but runs only on macOS ([`NATIVE`]). It has not been run on
//! a Mac.

use kirin_app::commands::{self, Command, MENUS, Menu};
use kirin_app::extensions::MenuPlace;
use zgui::desktop::{AppMenu, MenuAction, MenuRole, Submenu};
use zgui::prelude::*;

use crate::state::App;
use crate::state::menus::PlaceEntry;
use crate::workspace::commands::availability;
use crate::workspace::commands::menus::{Entry, entries, project_programs, recent_entries};

const RECENT_ITEM_PREFIX: &str = "kirin.recent.open:";
const RECENT_CLEAR_ID: &str = "kirin.recent.clear";
const EXPORT_PROGRAM_PREFIX: &str = "kirin.export.program:";
use crate::workspace::dock::workspaces::Workspaces;
use crate::workspace::frame::Workspace;

/// If true, the system draws the menubar. This is the case on macOS.
pub const NATIVE: bool = cfg!(target_os = "macos");

/// Commands that the application menu shows instead of at their place in `MENUS`.
const APPLICATION_MENU: [&Command; 3] = [&commands::ABOUT, &commands::PREFERENCES, &commands::QUIT];

fn action(workspace: Workspace, id: &str, label: String) -> MenuAction {
    let here = workspace.frame.handle();
    let mut action = MenuAction::new(id, label)
        .with_enabled(availability::reason(workspace, id, here.clone()).is_none());
    if let Some(checked) = availability::checked(workspace, id, here) {
        action = action.with_checked(checked);
    }
    action
}

fn submenu(workspace: Workspace, menu: &'static Menu) -> Submenu {
    let mut out = Submenu::new(menu.title());
    for entry in entries(menu, workspace, true) {
        out = append_entry(out, workspace, entry, false);
    }
    if menu.title == "menu-extensions" {
        let ext_entries = App::get().menus.for_place(MenuPlace::Extensions);
        if !ext_entries.is_empty() {
            out = out.separator();
            for entry in ext_entries {
                out = match entry {
                    PlaceEntry::Command { command_id, label } => {
                        out.with(action(workspace, &command_id, label))
                    }
                    PlaceEntry::Submenu { title, items } => {
                        let mut inner = Submenu::new(title);
                        for (command_id, item_label) in items {
                            inner = inner.with(action(workspace, &command_id, item_label));
                        }
                        out.with(inner)
                    }
                };
            }
        }
    }
    out
}

fn append_entry(mut out: Submenu, workspace: Workspace, entry: Entry, in_submenu: bool) -> Submenu {
    match entry {
        Entry::Separator => out.separator(),
        Entry::Heading(_) => out,
        Entry::Submenu(sub) => {
            let mut inner = Submenu::new(sub.title());
            for child in entries(sub, workspace, true) {
                inner = append_entry(inner, workspace, child, true);
            }
            out.with(inner)
        }
        Entry::Recent => {
            let recent = recent_entries();
            if recent.is_empty() {
                out.with(
                    MenuAction::new("kirin.recent.empty", tr!("workspace-menu-open-recent"))
                        .with_enabled(false),
                )
            } else {
                let mut inner = Submenu::new(tr!("workspace-menu-open-recent"));
                for (index, (_, label)) in recent.into_iter().enumerate() {
                    inner = inner.with(MenuAction::new(
                        format!("{RECENT_ITEM_PREFIX}{index}"),
                        label,
                    ));
                }
                inner = inner.separator().with(MenuAction::new(
                    RECENT_CLEAR_ID,
                    tr!("workspace-clear-recent"),
                ));
                out.with(inner)
            }
        }
        Entry::ExportPrograms => {
            let programs = project_programs(workspace);
            if programs.is_empty() {
                out.with(
                    MenuAction::new(
                        "kirin.export.program.empty",
                        tr!("workspace-menu-export-binary"),
                    )
                    .with_enabled(false),
                )
            } else {
                let mut inner = Submenu::new(tr!("workspace-menu-export-binary"));
                for (index, (_, name)) in programs.into_iter().enumerate() {
                    inner = inner.with(MenuAction::new(
                        format!("{EXPORT_PROGRAM_PREFIX}{index}"),
                        name,
                    ));
                }
                out.with(inner)
            }
        }
        Entry::Command { command, .. } if APPLICATION_MENU.contains(&command) => out,
        Entry::Command { command, .. } => {
            let label = if in_submenu {
                command.submenu_label()
            } else {
                availability::label(workspace, &command.id)
            };
            out = out.with(action(workspace, &command.id, label));
            out
        }
    }
}

/// Returns the menus for the main window that was focused last.
pub fn menus() -> AppMenu {
    let Some(workspace) = Workspaces::get()
        .focused
        .get()
        .and_then(|key| Workspaces::get().workspace(key))
    else {
        return AppMenu::new();
    };
    let application = Submenu::new("Kirin")
        .with(action(
            workspace,
            &commands::ABOUT.id,
            commands::ABOUT.label(),
        ))
        .separator()
        .with(action(
            workspace,
            &commands::PREFERENCES.id,
            commands::PREFERENCES.label(),
        ))
        .separator()
        .with(MenuRole::Services)
        .separator()
        .with(MenuRole::Hide)
        .with(MenuRole::HideOthers)
        .with(MenuRole::ShowAll)
        .separator()
        .with(action(
            workspace,
            &commands::QUIT.id,
            tr!("workspace-quit-kirin"),
        ));
    let mut menu = AppMenu::new().with(application);
    for (index, kirin_menu) in MENUS.iter().enumerate() {
        // macOS places the Window menu before Help, which is the last menu in `MENUS`.
        if index + 1 == MENUS.len() {
            menu = menu.with(
                Submenu::new(tr!("workspace-menu-window"))
                    .with(MenuRole::Minimize)
                    .with(MenuRole::Zoom),
            );
        }
        menu = menu.with(submenu(workspace, kirin_menu));
    }
    menu
}

/// Runs an item picked from the system menubar in the main window that was focused last.
pub fn picked(workspaces: Workspaces, id: &zgui::desktop::MenuId) {
    if id.as_str() == RECENT_CLEAR_ID {
        workspaces.recent.update(|r| r.clear());
        return;
    }
    if let Some(workspace) = workspaces.frontmost() {
        if let Some(index) = id
            .as_str()
            .strip_prefix(RECENT_ITEM_PREFIX)
            .and_then(|s| s.parse::<usize>().ok())
        {
            if let Some(path) = workspaces
                .recent
                .files
                .with_untracked(|r| r.files().get(index).cloned())
            {
                crate::workspace::session::projects::open_project(workspace, path);
            }
            return;
        }
        if let Some(index) = id
            .as_str()
            .strip_prefix(EXPORT_PROGRAM_PREFIX)
            .and_then(|s| s.parse::<usize>().ok())
        {
            let image = workspace.project().and_then(|project| {
                App::get().hub.projects.with_untracked(|projects| {
                    projects
                        .get(&project)?
                        .programs
                        .get(index)
                        .map(|p| p.image.clone())
                })
            });
            if let Some(image) = image {
                crate::workspace::session::projects::export_program(workspace, image);
            }
            return;
        }
        crate::workspace::commands::dispatch::run(workspace.frame, id.as_str());
    }
}
