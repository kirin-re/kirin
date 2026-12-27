//! Menubar in the title bar and extension menu-place rendering (RFC 0008).
//!
//! The menubar is built from `kirin_app::commands::MENUS`, and the Extensions menu appends
//! reactive contributions from [`App::menus`](crate::state::App::menus) for
//! [`MenuPlace::Extensions`]. Context menus use [`extension_context_items`] to render their own
//! [`MenuPlace`] contributions with an explicit [`Subject`].
//!
//! When the title bar is too narrow for all the menus, they collapse into a single ☰ button at the
//! start of the bar. The label and state of each item are reactive, so an open menu updates when
//! they change. Shortcuts come from the keymap. A command whose `Requirement::ArmRawImage` does not
//! hold is left out. Other unmet requirements disable the item and show its reason. Separators that
//! end up at either end or next to each other are dropped.

use crate::state::App;
use crate::state::menus::PlaceEntry;
use crate::widgets::{IconProps, icons};
use kirin_app::commands::{self, Command, MENUS, Menu};
use kirin_app::extensions::{InvocationSource, MenuPlace, Subject};
use zgui::prelude::*;

use crate::Boxed;
use zgui::reactive::UnsyncCallback;
use zgui_ui::prelude::*;

use std::path::{Path, PathBuf};

use crate::workspace::commands::availability;
use crate::workspace::commands::menu_trigger::PressTriggerProps;
use crate::workspace::dock::workspaces::Workspaces;
use crate::workspace::frame::Workspace;

/// Entry of a menu after the commands that do not apply are left out.
#[derive(Clone, Debug, PartialEq)]
pub enum Entry {
    Separator,
    /// Heading of a submenu where submenus are drawn inline.
    Heading(&'static Menu),
    Submenu(&'static Menu),
    /// Submenu listing recently opened projects.
    Recent,
    /// Submenu listing each program in the current project to export its binary.
    ExportPrograms,
    /// Command. In a submenu, it shows [`Command::submenu_label`].
    Command {
        command: &'static Command,
        in_submenu: bool,
    },
}

/// Returns the entries of `menu` as `workspace` shows them now.
///
/// With `nested`, submenus are kept. Otherwise, each submenu is flattened under a heading.
pub fn entries(menu: &'static Menu, workspace: Workspace, nested: bool) -> Vec<Entry> {
    let command = |command: &'static Command, in_submenu| {
        availability::applies(workspace, &command.id).then_some(Entry::Command {
            command,
            in_submenu,
        })
    };
    let mut out = Vec::new();
    for entry in menu.entries {
        match entry {
            commands::Entry::Separator => out.push(Entry::Separator),
            commands::Entry::Submenu(sub) if nested => out.push(Entry::Submenu(sub)),
            commands::Entry::Submenu(sub) => {
                out.push(Entry::Separator);
                out.push(Entry::Heading(sub));
                out.extend(sub.commands().into_iter().filter_map(|c| command(c, true)));
                out.push(Entry::Separator);
            }
            commands::Entry::Recent => out.push(Entry::Recent),
            commands::Entry::ExportPrograms => out.push(Entry::ExportPrograms),
            commands::Entry::Command(c) => out.extend(command(c, false)),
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

fn label(workspace: Workspace, command: &'static Command, in_submenu: bool) -> String {
    if in_submenu {
        command.submenu_label()
    } else {
        availability::label(workspace, &command.id)
    }
}

fn select(workspace: Workspace, id: &'static str) -> UnsyncCallback<()> {
    UnsyncCallback::new(move |()| crate::workspace::commands::dispatch::run(workspace.frame, id))
}

/// Shows the menubar in `workspace`'s title bar.
#[component]
pub fn MenuBar(workspace: Workspace) -> impl IntoView {
    let menus = MENUS
        .iter()
        .map(|menu| {
            view! {
                MenubarMenu(value = menu.title) {
                    PressTrigger(title = menu.title())
                    MenubarContent(class = "kirin-menu") {
                        {move || bar_items(workspace, menu)}
                    }
                }
            }
            .into_view()
        })
        .collect::<Vec<_>>();
    view! {
        Menubar(label = tr!("workspace-menus"), class = "kirin-menubar") {{menus}}
    }
}

fn bar_items(workspace: Workspace, menu: &'static Menu) -> Vec<AnyView> {
    // Items of a submenu have no access to the bar. The bar is passed in here so that choosing an
    // item closes the open menu.
    let bar = MenubarContext::current();
    let mut views: Vec<AnyView> = entries(menu, workspace, true)
        .into_iter()
        .map(|entry| match entry {
            Entry::Separator => view! { MenubarSeparator() }.boxed(),
            Entry::Heading(sub) => view! { MenubarLabel {{sub.title()}} }.boxed(),
            Entry::Submenu(sub) => {
                let items = move || submenu_items(workspace, sub, bar);
                view! {
                    MenuSub {
                        MenuSubTrigger {{sub.title()}}
                        MenuSubContent(class = "kirin-menu") {{items}}
                    }
                }
                .boxed()
            }
            Entry::Recent => recent_submenu(workspace, bar),
            Entry::ExportPrograms => export_programs_submenu(workspace, bar),
            Entry::Command {
                command,
                in_submenu,
            } => {
                let id: &'static str = &command.id;
                let disabled = Signal::derive_local(move || {
                    availability::reason(workspace, id, workspace.frame.handle()).is_some()
                });
                let checked = availability::checked(workspace, id, workspace.frame.handle());
                let shortcut = App::get().keymap.label(id);
                let text = move || label(workspace, command, in_submenu);
                match checked {
                    Some(_) => {
                        let read = Signal::derive_local(move || {
                            availability::checked(workspace, id, workspace.frame.handle())
                                .unwrap_or(false)
                        });
                        let checked = Binding::controlled(read, move |_: bool| {
                            crate::workspace::commands::dispatch::run(workspace.frame, id)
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
        .collect();

    if menu.title == "menu-extensions" {
        let ext_entries = App::get().menus.for_place(MenuPlace::Extensions);
        if !ext_entries.is_empty() {
            views.push(view! { MenubarSeparator() }.boxed());
            for entry in ext_entries {
                match entry {
                    PlaceEntry::Command { command_id, label } => {
                        let id_disabled = command_id.clone();
                        let disabled = Signal::derive_local(move || {
                            availability::reason(workspace, &id_disabled, workspace.frame.handle())
                                .is_some()
                        });
                        let shortcut = App::get().keymap.label(&command_id).unwrap_or_default();
                        let id_run = command_id;
                        views.push(
                            view! {
                                MenubarItem(
                                    on_select = UnsyncCallback::new(move |()| {
                                        crate::workspace::commands::dispatch::run_with(
                                            workspace.frame,
                                            &id_run,
                                            None,
                                            InvocationSource::MainMenu,
                                        );
                                    }),
                                    disabled = disabled,
                                    shortcut = shortcut
                                ) {{label}}
                            }
                            .boxed(),
                        );
                    }
                    PlaceEntry::Submenu { title, items } => {
                        let items = StoredValue::new_local(items);
                        let sub_items = move || {
                            items.with_value(|list| {
                                list.iter()
                                    .map(|(command_id, item_label)| {
                                        dynamic_menu_item(
                                            workspace,
                                            command_id.clone(),
                                            item_label.clone(),
                                            None,
                                            InvocationSource::MainMenu,
                                            bar,
                                        )
                                    })
                                    .collect::<Vec<_>>()
                            })
                        };
                        views.push(
                            view! {
                                MenuSub {
                                    MenuSubTrigger {{title}}
                                    MenuSubContent(class = "kirin-menu") {{sub_items}}
                                }
                            }
                            .boxed(),
                        );
                    }
                }
            }
        }
    }

    views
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
                a11y:label = tr!("workspace-menus")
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
            MenuSubTrigger {{menu.title()}}
            MenuSubContent(class = "kirin-menu") {
                {move || menu_items(workspace, menu)}
            }
        }
    }
}

fn menu_items(workspace: Workspace, menu: &'static Menu) -> Vec<AnyView> {
    let mut views: Vec<AnyView> = entries(menu, workspace, true)
        .into_iter()
        .map(|entry| match entry {
            Entry::Separator => view! { MenuSeparator() }.boxed(),
            Entry::Heading(sub) => view! { MenuLabel {{sub.title()}} }.boxed(),
            Entry::Submenu(sub) => {
                let items = move || submenu_items(workspace, sub, None);
                view! {
                    MenuSub {
                        MenuSubTrigger {{sub.title()}}
                        MenuSubContent(class = "kirin-menu") {{items}}
                    }
                }
                .boxed()
            }
            Entry::Recent => recent_submenu(workspace, None),
            Entry::ExportPrograms => export_programs_submenu(workspace, None),
            Entry::Command {
                command,
                in_submenu,
            } => command_item(workspace, command, in_submenu),
        })
        .collect();

    if menu.title == "menu-extensions" {
        let ext_entries = App::get().menus.for_place(MenuPlace::Extensions);
        if !ext_entries.is_empty() {
            views.push(view! { MenuSeparator() }.boxed());
            views.extend(render_place_entries(
                workspace,
                ext_entries,
                None,
                InvocationSource::MainMenu,
                None,
            ));
        }
    }

    views
}

/// Renders the extension contributions for one or more context-menu `(place, subject)` pairs,
/// prefixed by a separator when at least one contribution is present (RFC 0008).
pub fn extension_context_items(
    workspace: Workspace,
    places: &[(MenuPlace, Subject)],
) -> Vec<AnyView> {
    let menus = App::get().menus;
    let mut views = Vec::new();
    for (place, subject) in places {
        let entries = menus.for_place(*place);
        if entries.is_empty() {
            continue;
        }
        views.extend(render_place_entries(
            workspace,
            entries,
            Some(subject.clone()),
            InvocationSource::ContextMenu,
            None,
        ));
    }
    if !views.is_empty() {
        views.insert(0, view! { MenuSeparator() }.boxed());
    }
    views
}

fn render_place_entries(
    workspace: Workspace,
    entries: Vec<PlaceEntry>,
    subject: Option<Subject>,
    source: InvocationSource,
    bar: Option<MenubarContext>,
) -> Vec<AnyView> {
    entries
        .into_iter()
        .map(|entry| match entry {
            PlaceEntry::Command { command_id, label } => {
                dynamic_menu_item(workspace, command_id, label, subject.clone(), source, bar)
            }
            PlaceEntry::Submenu { title, items } => {
                let items = StoredValue::new_local(items);
                let subject = StoredValue::new_local(subject.clone());
                let sub_items = move || {
                    let subj = subject.get_value();
                    items.with_value(|list| {
                        list.iter()
                            .map(|(command_id, item_label)| {
                                dynamic_menu_item(
                                    workspace,
                                    command_id.clone(),
                                    item_label.clone(),
                                    subj.clone(),
                                    source,
                                    bar,
                                )
                            })
                            .collect::<Vec<_>>()
                    })
                };
                view! {
                    MenuSub {
                        MenuSubTrigger {{title}}
                        MenuSubContent(class = "kirin-menu") {{sub_items}}
                    }
                }
                .boxed()
            }
        })
        .collect()
}

fn dynamic_menu_item(
    workspace: Workspace,
    command_id: String,
    label: String,
    subject: Option<Subject>,
    source: InvocationSource,
    bar: Option<MenubarContext>,
) -> AnyView {
    let id_disabled = command_id.clone();
    let subject_disabled = subject.clone();
    let disabled = Signal::derive_local(move || {
        availability::reason_for(
            workspace,
            &id_disabled,
            workspace.frame.handle(),
            subject_disabled.as_ref(),
            source,
        )
        .is_some()
    });
    let shortcut = App::get().keymap.label(&command_id).unwrap_or_default();
    view! {
        MenuItem(
            on_select = UnsyncCallback::new(move |()| {
                if let Some(bar) = bar {
                    bar.close();
                }
                crate::workspace::commands::dispatch::run_with(
                    workspace.frame,
                    &command_id,
                    subject.clone(),
                    source,
                );
            }),
            disabled = disabled,
            shortcut = shortcut
        ) {{label}}
    }
    .boxed()
}

fn command_item(workspace: Workspace, command: &'static Command, in_submenu: bool) -> AnyView {
    command_item_closing(workspace, command, in_submenu, None)
}

/// Shows the menu item for a command. When `bar` is given, choosing the item closes its open menu.
fn command_item_closing(
    workspace: Workspace,
    command: &'static Command,
    in_submenu: bool,
    bar: Option<MenubarContext>,
) -> AnyView {
    let id: &'static str = &command.id;
    let disabled = Signal::derive_local(move || {
        availability::reason(workspace, id, workspace.frame.handle()).is_some()
    });
    let checked = availability::checked(workspace, id, workspace.frame.handle());
    let shortcut = App::get().keymap.label(id).unwrap_or_default();
    let text = move || {
        let mut text = label(workspace, command, in_submenu);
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
                crate::workspace::commands::dispatch::run(workspace.frame, id);
            }),
            disabled = disabled,
            shortcut = shortcut
        ) {{text}}
    }
    .boxed()
}

fn submenu_items(
    workspace: Workspace,
    sub: &'static Menu,
    bar: Option<MenubarContext>,
) -> Vec<AnyView> {
    entries(sub, workspace, true)
        .into_iter()
        .map(|entry| match entry {
            Entry::Separator => view! { MenuSeparator() }.boxed(),
            Entry::Heading(inner) => view! { MenuLabel {{inner.title()}} }.boxed(),
            Entry::Submenu(inner) => {
                let items = move || submenu_items(workspace, inner, bar);
                view! {
                    MenuSub {
                        MenuSubTrigger {{inner.title()}}
                        MenuSubContent(class = "kirin-menu") {{items}}
                    }
                }
                .boxed()
            }
            Entry::Recent => recent_submenu(workspace, bar),
            Entry::ExportPrograms => export_programs_submenu(workspace, bar),
            Entry::Command { command, .. } => command_item_closing(workspace, command, true, bar),
        })
        .collect()
}

/// Returns `(image, name)` pairs for each program in `workspace`'s project.
pub(crate) fn project_programs(workspace: Workspace) -> Vec<(String, String)> {
    let Some(project) = workspace.project() else {
        return Vec::new();
    };
    App::get().hub.projects.with(|projects| {
        projects
            .get(&project)
            .map(|state| {
                state
                    .programs
                    .iter()
                    .map(|p| (p.image.clone(), p.name.clone()))
                    .collect()
            })
            .unwrap_or_default()
    })
}

fn export_programs_submenu(workspace: Workspace, bar: Option<MenubarContext>) -> AnyView {
    let disabled = Signal::derive_local(move || project_programs(workspace).is_empty());
    view! {
        MenuSub {
            MenuSubTrigger(disabled = disabled) {{tr!("workspace-menu-export-binary")}}
            MenuSubContent(class = "kirin-menu") {
                {move || export_program_items(workspace, bar)}
            }
        }
    }
    .boxed()
}

fn export_program_items(workspace: Workspace, bar: Option<MenubarContext>) -> Vec<AnyView> {
    project_programs(workspace)
        .into_iter()
        .map(|(image, name)| {
            view! {
                MenuItem(
                    on_select = UnsyncCallback::new(move |()| {
                        if let Some(bar) = bar {
                            bar.close();
                        }
                        crate::workspace::session::projects::export_program(
                            workspace,
                            image.clone(),
                        );
                    })
                ) {{name}}
            }
            .boxed()
        })
        .collect()
}

/// Returns recent project paths with display labels, disambiguating duplicate names with their
/// parent folder.
pub(crate) fn recent_entries() -> Vec<(PathBuf, String)> {
    Workspaces::get().recent.files.with(|recent| {
        let base: Vec<(PathBuf, String)> = recent
            .files()
            .iter()
            .map(|path| {
                let title = recent
                    .label(path)
                    .map(|(title, _)| title.clone())
                    .filter(|title| !title.is_empty())
                    .unwrap_or_else(|| fallback_title(path));
                (path.clone(), title)
            })
            .collect();
        disambiguate_recent(base)
    })
}

fn fallback_title(path: &Path) -> String {
    path.file_stem()
        .or_else(|| path.file_name())
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

fn disambiguate_recent(entries: Vec<(PathBuf, String)>) -> Vec<(PathBuf, String)> {
    let mut counts = std::collections::HashMap::<String, usize>::new();
    for (_, title) in &entries {
        *counts.entry(title.clone()).or_default() += 1;
    }
    entries
        .into_iter()
        .map(|(path, title)| {
            let label = if counts.get(&title).copied().unwrap_or(0) > 1 {
                match path.parent().and_then(Path::file_name) {
                    Some(parent) => format!("{title} ({})", parent.to_string_lossy()),
                    None => title,
                }
            } else {
                title
            };
            (path, label)
        })
        .collect()
}

fn recent_submenu(workspace: Workspace, bar: Option<MenubarContext>) -> AnyView {
    let disabled = Signal::derive_local(move || {
        Workspaces::get()
            .recent
            .files
            .with(|r| r.files().is_empty())
    });
    view! {
        MenuSub {
            MenuSubTrigger(disabled = disabled) {{tr!("workspace-menu-open-recent")}}
            MenuSubContent(class = "kirin-menu") {
                {move || recent_items(workspace, bar)}
            }
        }
    }
    .boxed()
}

fn recent_items(workspace: Workspace, bar: Option<MenubarContext>) -> Vec<AnyView> {
    let entries = recent_entries();
    if entries.is_empty() {
        return Vec::new();
    }
    let mut items: Vec<AnyView> = entries
        .into_iter()
        .map(|(path, label)| {
            view! {
                MenuItem(
                    on_select = UnsyncCallback::new(move |()| {
                        if let Some(bar) = bar {
                            bar.close();
                        }
                        crate::workspace::session::projects::open_project(workspace, path.clone());
                    })
                ) {{label}}
            }
            .boxed()
        })
        .collect();
    items.push(view! { MenuSeparator() }.boxed());
    items.push(
        view! {
            MenuItem(
                on_select = UnsyncCallback::new(move |()| {
                    if let Some(bar) = bar {
                        bar.close();
                    }
                    Workspaces::get().recent.update(|r| r.clear());
                })
            ) {{tr!("workspace-clear-recent")}}
        }
        .boxed(),
    );
    items
}

#[cfg(test)]
mod tests {
    use super::*;

    fn command(command: &'static Command) -> Entry {
        Entry::Command {
            command,
            in_submenu: false,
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
    fn duplicate_recent_titles_show_parent_folder() {
        let entries = disambiguate_recent(vec![
            (PathBuf::from("/work/v1/firmware.kirin"), "firmware".into()),
            (PathBuf::from("/work/v2/firmware.kirin"), "firmware".into()),
            (PathBuf::from("/work/app.kirin"), "app".into()),
        ]);
        let labels: Vec<&str> = entries.iter().map(|(_, label)| label.as_str()).collect();
        assert_eq!(labels, ["firmware (v1)", "firmware (v2)", "app"]);
    }
}
