//! Menubar in the title bar.
//!
//! The menubar in the title bar is built from `kirin_app::commands::MENUS`.
//!
//! When the title bar is too narrow for all the menus, they collapse into a single ☰ button at the
//! start of the bar. The label and state of each item are reactive, so an open menu updates when
//! they change. Shortcuts come from the keymap. A command whose `Requirement::ArmRawImage` does not
//! hold is left out. Other unmet requirements disable the item and show its reason. Separators that
//! end up at either end or next to each other are dropped.

use crate::state::App;
use crate::widgets::{IconProps, icons};
use kirin_app::commands::{self, Command, MENUS, Menu};
use zgui::prelude::*;

use crate::Boxed;
use zgui::reactive::UnsyncCallback;
use zgui_ui::prelude::*;

use crate::workspace::availability;
use crate::workspace::frame::Workspace;
use crate::workspace::menu_trigger::PressTriggerProps;

/// Entry of a menu after the commands that do not apply are left out.
#[derive(Clone, Debug, PartialEq)]
pub enum Entry {
    Separator,
    /// Heading of a submenu where submenus are drawn inline.
    Heading(&'static str),
    Submenu(&'static Menu),
    /// Command. `prefix`, the title of the submenu that contains it, is removed from its label.
    Command {
        command: &'static Command,
        prefix: Option<&'static str>,
    },
}

/// Returns the entries of `menu` as `workspace` shows them now.
///
/// With `nested`, submenus are kept. Otherwise, each submenu is flattened under a heading.
pub fn entries(menu: &'static Menu, workspace: Workspace, nested: bool) -> Vec<Entry> {
    let command = |command: &'static Command, prefix| {
        availability::applies(workspace, &command.id).then_some(Entry::Command { command, prefix })
    };
    let mut out = Vec::new();
    for entry in menu.entries {
        match entry {
            commands::Entry::Separator => out.push(Entry::Separator),
            commands::Entry::Submenu(sub) if nested => out.push(Entry::Submenu(sub)),
            commands::Entry::Submenu(sub) => {
                out.push(Entry::Separator);
                out.push(Entry::Heading(sub.title));
                out.extend(
                    sub.commands()
                        .into_iter()
                        .filter_map(|c| command(c, Some(sub.title))),
                );
                out.push(Entry::Separator);
            }
            commands::Entry::Command(c) => out.extend(command(c, None)),
        }
    }
    tidy(out)
}

/// Removes leading, trailing, and doubled separators.
pub fn tidy(entries: Vec<Entry>) -> Vec<Entry> {
    let mut out: Vec<Entry> = Vec::new();
    for entry in entries {
        if entry == Entry::Separator && out.last().is_none_or(|last| *last == Entry::Separator) {
            continue;
        }
        out.push(entry);
    }
    while out.last() == Some(&Entry::Separator) {
        out.pop();
    }
    out
}

fn label(workspace: Workspace, id: &'static str, prefix: Option<&'static str>) -> String {
    let label = availability::label(workspace, id);
    match prefix {
        Some(prefix) => label
            .strip_prefix(&format!("{prefix} "))
            .map_or_else(|| label.clone(), str::to_owned),
        None => label,
    }
}

fn select(workspace: Workspace, id: &'static str) -> UnsyncCallback<()> {
    UnsyncCallback::new(move |()| crate::workspace::dispatch::run(workspace.frame, id))
}

/// Shows the menubar of the title bar of `workspace`.
#[component]
pub fn MenuBar(workspace: Workspace) -> impl IntoView {
    let menus = MENUS
        .iter()
        .map(|menu| {
            view! {
                MenubarMenu(value = menu.title) {
                    PressTrigger(title = menu.title)
                    MenubarContent(class = "kirin-menu") {
                        {move || bar_items(workspace, menu)}
                    }
                }
            }
            .into_view()
        })
        .collect::<Vec<_>>();
    view! {
        Menubar(label = "Menus", class = "kirin-menubar") {{menus}}
    }
}

fn bar_items(workspace: Workspace, menu: &'static Menu) -> Vec<AnyView> {
    // Items of a submenu have no access to the bar. The bar is passed in here so that choosing an
    // item closes the open menu.
    let bar = MenubarContext::current();
    entries(menu, workspace, true)
        .into_iter()
        .map(|entry| match entry {
            Entry::Separator => view! { MenubarSeparator() }.boxed(),
            Entry::Heading(title) => view! { MenubarLabel {{title}} }.boxed(),
            Entry::Submenu(sub) => {
                let items = move || {
                    sub.commands()
                        .into_iter()
                        .map(|command| &*command.id)
                        .filter(|id| availability::applies(workspace, id))
                        .map(|id| command_item_closing(workspace, id, Some(sub.title), bar))
                        .collect::<Vec<_>>()
                };
                view! {
                    MenuSub {
                        MenuSubTrigger {{sub.title}}
                        MenuSubContent(class = "kirin-menu") {{items}}
                    }
                }
                .boxed()
            }
            Entry::Command { command, prefix } => {
                let id: &'static str = &command.id;
                let disabled = Signal::derive_local(move || {
                    availability::reason(workspace, id, workspace.frame.handle()).is_some()
                });
                let checked = availability::checked(workspace, id, workspace.frame.handle());
                let shortcut = App::get().keymap.label(id);
                let text = move || label(workspace, id, prefix);
                match checked {
                    Some(_) => {
                        let read = Signal::derive_local(move || {
                            availability::checked(workspace, id, workspace.frame.handle())
                                .unwrap_or(false)
                        });
                        let checked = Binding::controlled(read, move |_: bool| {
                            crate::workspace::dispatch::run(workspace.frame, id)
                        });
                        view! {
                            MenubarCheckboxItem(
                                checked = checked,
                                disabled = disabled,
                                close_on_select = true
                            ) {
                                {text}
                                {shortcut.map(|key| view! { MenubarShortcut {{key}} }.into_view())}
                            }
                        }
                        .boxed()
                    }
                    None => view! {
                        MenubarItem(
                            on_select = select(workspace, id),
                            disabled = disabled,
                            shortcut = shortcut.unwrap_or_default()
                        ) {{text}}
                    }
                    .boxed(),
                }
            }
        })
        .collect()
}

/// Shows the ☰ button that contains every menu as a submenu. It is used when the title bar is too
/// narrow for the menubar.
#[component]
pub fn MenuOverflow(workspace: Workspace) -> impl IntoView {
    view! {
        DropdownMenu {
            DropdownMenuTrigger(
                variant = ButtonVariant::Ghost,
                size = ButtonSize::IconSm,
                a11y:label = "Menus"
            ) {
                Icon(icon = icons::MENU)
            }
            DropdownMenuContent(class = "kirin-menu") {
                {MENUS.iter().map(|menu| view! { SubmenuOf(workspace = workspace, menu = menu) }.into_view()).collect::<Vec<_>>()}
            }
        }
    }
}

#[component]
fn SubmenuOf(workspace: Workspace, menu: &'static Menu) -> impl IntoView {
    view! {
        MenuSub {
            MenuSubTrigger {{menu.title}}
            MenuSubContent(class = "kirin-menu") {
                {move || menu_items(workspace, menu)}
            }
        }
    }
}

fn menu_items(workspace: Workspace, menu: &'static Menu) -> Vec<AnyView> {
    entries(menu, workspace, true)
        .into_iter()
        .map(|entry| match entry {
            Entry::Separator => view! { MenuSeparator() }.boxed(),
            Entry::Heading(title) => view! { MenuLabel {{title}} }.boxed(),
            Entry::Submenu(sub) => {
                let items = move || {
                    sub.commands()
                        .into_iter()
                        .map(|command| &*command.id)
                        .filter(|id| availability::applies(workspace, id))
                        .map(|id| command_item(workspace, id, Some(sub.title)))
                        .collect::<Vec<_>>()
                };
                view! {
                    MenuSub {
                        MenuSubTrigger {{sub.title}}
                        MenuSubContent(class = "kirin-menu") {{items}}
                    }
                }
                .boxed()
            }
            Entry::Command { command, prefix } => command_item(workspace, &command.id, prefix),
        })
        .collect()
}

fn command_item(workspace: Workspace, id: &'static str, prefix: Option<&'static str>) -> AnyView {
    command_item_closing(workspace, id, prefix, None)
}

/// Shows the menu item for a command. When `bar` is given, choosing the item closes its open menu.
fn command_item_closing(
    workspace: Workspace,
    id: &'static str,
    prefix: Option<&'static str>,
    bar: Option<MenubarContext>,
) -> AnyView {
    let disabled = Signal::derive_local(move || {
        availability::reason(workspace, id, workspace.frame.handle()).is_some()
    });
    let checked = availability::checked(workspace, id, workspace.frame.handle());
    let shortcut = App::get().keymap.label(id).unwrap_or_default();
    let text = move || {
        let mut text = label(workspace, id, prefix);
        if checked.is_some()
            && availability::checked(workspace, id, workspace.frame.handle()) == Some(true)
        {
            text.insert_str(0, "✓ ");
        }
        text
    };
    view! {
        MenuItem(
            on_select = UnsyncCallback::new(move |()| {
                if let Some(bar) = bar {
                    bar.close();
                }
                crate::workspace::dispatch::run(workspace.frame, id);
            }),
            disabled = disabled,
            shortcut = shortcut
        ) {{text}}
    }
    .boxed()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn command(command: &'static Command) -> Entry {
        Entry::Command {
            command,
            prefix: None,
        }
    }

    #[test]
    fn tidy_drops_leading_trailing_and_doubled_separators() {
        let tidied = tidy(vec![
            Entry::Separator,
            command(&commands::SAVE),
            Entry::Separator,
            Entry::Separator,
            command(&commands::QUIT),
            Entry::Separator,
        ]);
        assert_eq!(
            tidied,
            [
                command(&commands::SAVE),
                Entry::Separator,
                command(&commands::QUIT)
            ]
        );
        assert!(tidy(vec![Entry::Separator, Entry::Separator]).is_empty());
    }

    #[test]
    fn every_menu_fits_without_scrolling() {
        for menu in MENUS {
            let entries = menu.entries.len()
                + menu
                    .entries
                    .iter()
                    .filter_map(|entry| match entry {
                        commands::Entry::Submenu(sub) => Some(sub.entries.len() + 2),
                        _ => None,
                    })
                    .sum::<usize>();
            assert!(entries <= 22, "{} has {entries} entries", menu.title);
        }
    }
}
