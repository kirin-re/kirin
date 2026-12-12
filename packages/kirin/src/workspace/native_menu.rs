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
use zgui::desktop::{AppMenu, MenuAction, MenuRole, Submenu};
use zgui::prelude::*;

use crate::workspace::availability;
use crate::workspace::frame::Workspace;
use crate::workspace::menus::{Entry, entries};
use crate::workspace::workspaces::Workspaces;

/// If true, the system draws the menubar. This is the case on macOS.
pub const NATIVE: bool = cfg!(target_os = "macos");

/// Commands that the application menu shows instead of at their place in `MENUS`.
const APPLICATION_MENU: [&Command; 3] = [&commands::ABOUT, &commands::PREFERENCES, &commands::QUIT];

fn action(workspace: Workspace, id: &'static str, label: String) -> MenuAction {
    let here = workspace.frame.handle();
    let mut action = MenuAction::new(id, label)
        .with_enabled(availability::reason(workspace, id, here.clone()).is_none());
    if let Some(checked) = availability::checked(workspace, id, here) {
        action = action.with_checked(checked);
    }
    action
}

fn submenu(workspace: Workspace, menu: &'static Menu) -> Submenu {
    let mut out = Submenu::new(menu.title);
    for entry in entries(menu, workspace, true) {
        out = match entry {
            Entry::Separator => out.separator(),
            Entry::Heading(_) => out,
            Entry::Submenu(sub) => {
                let mut inner = Submenu::new(sub.title);
                for command in sub.commands() {
                    let id: &'static str = &command.id;
                    let label = availability::label(workspace, id);
                    let label = label
                        .strip_prefix(&format!("{} ", sub.title))
                        .map_or(label.clone(), str::to_owned);
                    inner = inner.with(action(workspace, id, label));
                }
                out.with(inner)
            }
            Entry::Command { command, .. } if APPLICATION_MENU.contains(&command) => out,
            Entry::Command { command, .. } => out.with(action(
                workspace,
                &command.id,
                availability::label(workspace, &command.id),
            )),
        };
    }
    out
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
        .with(action(workspace, &commands::ABOUT.id, "About Kirin".into()))
        .separator()
        .with(action(
            workspace,
            &commands::PREFERENCES.id,
            "Preferences".into(),
        ))
        .separator()
        .with(MenuRole::Services)
        .separator()
        .with(MenuRole::Hide)
        .with(MenuRole::HideOthers)
        .with(MenuRole::ShowAll)
        .separator()
        .with(action(workspace, &commands::QUIT.id, "Quit Kirin".into()));
    let mut menu = AppMenu::new().with(application);
    for (index, kirin_menu) in MENUS.iter().enumerate() {
        // macOS places the Window menu before Help, which is the last menu in `MENUS`.
        if index + 1 == MENUS.len() {
            menu = menu.with(
                Submenu::new("Window")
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
    if let Some(workspace) = workspaces.frontmost() {
        crate::workspace::dispatch::run(workspace.frame, id.as_str());
    }
}
