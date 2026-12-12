//! The welcome screen is shown instead of the dock while a window has no program view.
//!
//! It offers import and open, lists recent projects, and shows a few shortcuts.

use kirin_app::commands::{self, Command};
use std::path::PathBuf;

use crate::state::App;
use crate::widgets::{IconProps, icons};
use zgui::prelude::*;

use crate::Boxed;
use zgui::reactive::UnsyncCallback;
use zgui_ui::prelude::*;

use crate::workspace::frame::Workspace;
use crate::workspace::workspaces::Workspaces;

mod sky;

/// Label of the menu item that reveals a file. It is named after the file manager of this platform.
const SHOW_IN_FOLDER: &str = if cfg!(target_os = "macos") {
    "Show in Finder"
} else if cfg!(target_os = "windows") {
    "Show in File Explorer"
} else {
    "Show in file manager"
};

/// Commands whose shortcuts the welcome screen teaches and the description of each.
const TIPS: &[(&Command, &str)] = &[
    (&commands::FIND, "Go to or find in program"),
    (&commands::FOLLOW_TARGET, "Follow the selected reference"),
    (&commands::BACK, "Go back"),
    (&commands::REFERENCES, "Show references"),
    (&commands::COMMANDS, "Run a command"),
];

/// Shows the welcome screen of the window of `workspace`.
#[component]
pub fn Welcome(workspace: Workspace) -> impl IntoView {
    let (sky, handle) = sky::sky();
    let content = NodeRef::new();
    let height = content.observe_border_size();
    let (moved, left, pressed) = (handle.clone(), handle.clone(), handle.clone());
    let measure = zgui::reactive::RenderEffect::new(move |_| {
        if let Some(size) = height.get() {
            handle.content_height(size.height.0);
        }
    });
    on_cleanup_local(move || drop(measure));
    view! {
        box(
            class = "kirin-welcome",
            on:pointer_move = move |ev| moved.moved(ev.position),
            on:pointer_leave = move |_| left.left(),
            on:pointer_down = move |ev| pressed.pressed(ev.position)
        ) {
            {sky}
            box(class = "kirin-welcome__scroll") {
                column(class = "kirin-welcome__content", node_ref = content) {
                    Heading(workspace = workspace)
                    row(class = "kirin-welcome__actions") {
                        ActionCard(
                            workspace = workspace,
                            command = &commands::IMPORT.id,
                            icon = icons::FILE_PLUS,
                            title = "Import binary…",
                            description = "Import executables, object files, and raw binaries for analysis."
                        )
                        ActionCard(
                            workspace = workspace,
                            command = &commands::OPEN_PROJECT.id,
                            icon = icons::FOLDER_OPEN,
                            title = "Open project…",
                            description = "Continue your work on a previously saved Kirin project."
                        )
                    }
                    row(class = "kirin-welcome__columns") {
                        RecentProjects(workspace = workspace)
                        Shortcuts(workspace = workspace)
                    }
                }
            }
        }
    }
}

/// Returns the welcome screen as the view of the `kirin.welcome` panel for the focused window.
///
/// Returns an empty view when no window is focused.
pub fn panel_view() -> AnyView {
    let workspace = Workspaces::get()
        .focused
        .get_untracked()
        .and_then(|key| Workspaces::get().workspace_untracked(key));
    match workspace {
        Some(workspace) => view! { Welcome(workspace = workspace) }.boxed(),
        None => ().boxed(),
    }
}

#[component]
fn Heading(workspace: Workspace) -> impl IntoView {
    let app = App::get();
    let preferences = move || match app.keymap.label(&commands::PREFERENCES.id) {
        Some(key) => format!("Preferences ({key})"),
        None => "Preferences".into(),
    };
    view! {
        row(class = "kirin-welcome__heading") {
            column(class = "kirin-welcome__title") {
                text(class = "kirin-welcome__headline") {"Welcome to Kirin"}
                text(class = "kirin-welcome__lede") {"Import a binary or open a project to get started."}
            }
            Button(
                variant = ButtonVariant::Ghost,
                size = ButtonSize::Sm,
                attr:title = move || Some(preferences()),
                on:click = move |_| crate::workspace::dispatch::run(workspace.frame, &commands::PREFERENCES.id)
            ) {
                Icon(icon = icons::SETTINGS)
                "Preferences"
            }
        }
    }
}

#[component]
fn ActionCard(
    workspace: Workspace,
    command: &'static str,
    icon: &'static str,
    title: &'static str,
    description: &'static str,
) -> impl IntoView {
    let app = App::get();
    let key = move || app.keymap.label(command);
    view! {
        control(
            class = "kirin-welcome__card",
            tabindex = Focus::Sequential,
            a11y:label = title,
            on:click = move |_| crate::workspace::dispatch::run(workspace.frame, command)
        ) {
            Icon(icon = icon, class = "kirin-welcome__card-icon")
            column(class = "kirin-welcome__card-text") {
                row(class = "kirin-welcome__card-title") {
                    text {{title}}
                    {move || key().map(|key| view! { Kbd {{key}} }.into_view())}
                }
                text(class = "kirin-welcome__card-body") {{description}}
            }
        }
    }
}

#[component]
fn RecentProjects(workspace: Workspace) -> impl IntoView {
    let recent = Workspaces::get().recent;
    let files = Memo::new(move |_| recent.files.with(|r| r.files().to_vec()));
    view! {
        column(class = "kirin-welcome__section kirin-welcome__recent") {
            row(class = "kirin-welcome__section-head") {
                text(class = "kirin-welcome__section-title") {"Recent projects"}
                if move || !files.with(Vec::is_empty) {
                    Button(
                        variant = ButtonVariant::Ghost,
                        size = ButtonSize::Xs,
                        attr:title = "Clear this list; the project files are kept",
                        on:click = move |_| recent.update(|r| r.clear())
                    ) {"Clear"}
                }
            }
            if move || files.with(Vec::is_empty) {
                column(class = "kirin-welcome__empty") {
                    Icon(icon = icons::INBOX, class = "kirin-welcome__empty-icon")
                    text {"No recent projects"}
                    text(class = "kirin-muted") {"Projects you save or open appear here."}
                }
            } else {
                column(class = "kirin-welcome__list") {
                    for path in move || files.get(), key = |path: &PathBuf| path.clone() {
                        RecentRow(workspace = workspace, path = path)
                    }
                }
            }
        }
    }
}

#[component]
fn RecentRow(workspace: Workspace, path: PathBuf) -> impl IntoView {
    let recent = Workspaces::get().recent;
    let label = {
        let path = path.clone();
        move || {
            recent
                .files
                .with(|r| r.label(&path).cloned())
                .unwrap_or_else(|| {
                    (
                        path.file_name()
                            .unwrap_or(path.as_os_str())
                            .to_string_lossy()
                            .into_owned(),
                        path.parent()
                            .map(|p| p.to_string_lossy().into_owned())
                            .unwrap_or_default(),
                    )
                })
        }
    };
    let (title, detail) = (
        {
            let label = label.clone();
            move || label().0
        },
        move || label().1,
    );
    let open = {
        let path = path.clone();
        move |_: &mut EventCx<'_, events::Click>| {
            crate::workspace::projects::open_project(workspace, path.clone())
        }
    };
    let menu = recent_menu(workspace, path.clone());
    view! {
        ContextMenu {
            ContextMenuTrigger {
                control(
                    class = "kirin-list-row kirin-welcome__row",
                    tabindex = Focus::Sequential,
                    a11y:label = format!("Open {}", path.display()),
                    attr:title = path.to_string_lossy().into_owned(),
                    on:click = open
                ) {
                    ItemMedia { Icon(icon = icons::FILE, class = "kirin-muted") }
                    ItemContent(class = "kirin-item-text") {
                        ItemTitle {{title}}
                        ItemDescription {{detail}}
                    }
                }
            }
            ContextMenuContent(class = "kirin-menu") {{menu()}}
        }
    }
}

fn recent_menu(workspace: Workspace, path: PathBuf) -> impl Fn() -> AnyView + 'static {
    move || {
        let recent = Workspaces::get().recent;
        let clipboard = try_use_clipboard();
        let (open, new_window, show, copy, remove) = (
            path.clone(),
            path.clone(),
            path.clone(),
            path.clone(),
            path.clone(),
        );
        view! {
            MenuItem(on_select = UnsyncCallback::new(move |()| crate::workspace::projects::open_project(workspace, open.clone()))) {"Open"}
            MenuItem(on_select = UnsyncCallback::new(move |()| {
                let path = new_window.clone();
                crate::workspace::startup::open_window_then(move |workspace| crate::workspace::projects::open_project(workspace, path));
            })) {"Open in new window"}
            MenuSeparator()
            MenuItem(on_select = UnsyncCallback::new(move |()| crate::desktop::reveal(&show))) {{SHOW_IN_FOLDER}}
            MenuItem(on_select = UnsyncCallback::new(move |()| {
                if let Some(clipboard) = &clipboard {
                    clipboard.set_text(ClipboardKind::Standard, copy.to_string_lossy().into_owned());
                }
            })) {"Copy path"}
            MenuSeparator()
            MenuItem(on_select = UnsyncCallback::new(move |()| {
                let path = remove.clone();
                recent.update(move |r| r.remove(&path));
            })) {"Remove from recent projects"}
        }
        .boxed()
    }
}

#[component]
fn Shortcuts(workspace: Workspace) -> impl IntoView {
    let app = App::get();
    let rows = TIPS
        .iter()
        .map(|(command, label)| {
            let key = move || app.keymap.label(&command.id);
            view! {
                row(class = "kirin-welcome__tip") {
                    box(class = "kirin-welcome__tip-key") {
                        {{move || key().map(|key| {
                        view! { Kbd {{key}} }.into_view()
                    })}}
                    }
                    text {{*label}}
                }
            }
            .into_view()
        })
        .collect::<Vec<_>>();
    view! {
        column(class = "kirin-welcome__section kirin-welcome__shortcuts") {
            row(class = "kirin-welcome__section-head") {
                text(class = "kirin-welcome__section-title") {"Shortcuts"}
                Button(
                    variant = ButtonVariant::Ghost,
                    size = ButtonSize::Xs,
                    attr:title = "Show and edit every keyboard shortcut",
                    on:click = move |_| crate::workspace::dispatch::run(workspace.frame, &commands::SHORTCUTS.id)
                ) {"All shortcuts"}
            }
            {rows}
        }
    }
}
