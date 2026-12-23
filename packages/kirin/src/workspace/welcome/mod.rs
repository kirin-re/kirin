//! Welcome screen shown while a window has no program view.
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

use crate::workspace::dock::workspaces::Workspaces;
use crate::workspace::frame::Workspace;

mod sky;

/// Returns the label of the menu item that reveals a file, using the platform's file manager
/// name.
pub(crate) fn show_in_folder() -> String {
    if cfg!(target_os = "macos") {
        tr!("welcome-show-in-finder")
    } else if cfg!(target_os = "windows") {
        tr!("welcome-show-in-explorer")
    } else {
        tr!("welcome-show-in-file-manager")
    }
}

/// Commands whose shortcuts the welcome screen teaches.
const TIPS: &[&Command] = &[
    &commands::FIND,
    &commands::FOLLOW_TARGET,
    &commands::BACK,
    &commands::REFERENCES,
    &commands::COMMANDS,
];

/// Panel width in CSS pixels below which the welcome screen stacks its cards and columns.
const NARROW_WIDTH: f32 = 720.0;

fn is_narrow(width: Option<f32>) -> bool {
    matches!(width, Some(width) if width > 0.0 && width < NARROW_WIDTH)
}

/// Shows the welcome screen for `workspace`'s window.
#[component]
pub fn Welcome(workspace: Workspace) -> impl IntoView {
    let (sky, handle) = sky::sky();
    let panel = NodeRef::new();
    let panel_size = panel.observe_border_size();
    let narrow = Memo::new(move |_| is_narrow(panel_size.get().map(|size| size.width.0)));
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
            class:narrow = move || narrow.get(),
            node_ref = panel,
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
                            command = &commands::IMPORT,
                            icon = icons::FILE_PLUS,
                            description = tr!("welcome-import-description")
                        )
                        ActionCard(
                            workspace = workspace,
                            command = &commands::OPEN_PROJECT,
                            icon = icons::FOLDER_OPEN,
                            description = tr!("welcome-open-description")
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

/// Returns the welcome screen as the view of the `kirin.welcome` panel `id`.
pub fn panel_view(id: kirin_app::navigation::PanelId) -> AnyView {
    let workspaces = Workspaces::get();
    let workspace = workspaces
        .frame_of(id)
        .and_then(|frame| workspaces.workspace_untracked(frame.main))
        .or_else(|| {
            workspaces
                .focused
                .get_untracked()
                .and_then(|key| workspaces.workspace_untracked(key))
        });
    match workspace {
        Some(workspace) => view! { Welcome(workspace = workspace) }.boxed(),
        None => ().boxed(),
    }
}

#[component]
fn Heading(workspace: Workspace) -> impl IntoView {
    let app = App::get();
    let preferences = move || match app.keymap.label(&commands::PREFERENCES.id) {
        Some(key) => tr!(
            "label-with-shortcut",
            label = commands::PREFERENCES.label(),
            shortcut = key,
        ),
        None => commands::PREFERENCES.label(),
    };
    view! {
        row(class = "kirin-welcome__heading") {
            column(class = "kirin-welcome__title") {
                text(class = "kirin-welcome__headline") {{tr!("welcome-title")}}
                text(class = "kirin-welcome__lede") {{tr!("welcome-lede")}}
            }
            Button(
                variant = ButtonVariant::Ghost,
                size = ButtonSize::Sm,
                attr:title = move || Some(preferences()),
                on:click = move |_| crate::workspace::commands::dispatch::run(workspace.frame, &commands::PREFERENCES.id)
            ) {
                Icon(icon = icons::SETTINGS)
                text {{commands::PREFERENCES.label()}}
            }
        }
    }
}

#[component]
fn ActionCard(
    workspace: Workspace,
    command: &'static Command,
    icon: &'static str,
    description: String,
) -> impl IntoView {
    let app = App::get();
    let key = move || app.keymap.label(&command.id);
    let title = command.label();
    view! {
        control(
            class = "kirin-welcome__card",
            tabindex = Focus::Sequential,
            a11y:label = title.clone(),
            on:click = move |_| crate::workspace::commands::dispatch::run(workspace.frame, &command.id)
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
                text(class = "kirin-welcome__section-title") {{tr!("welcome-recent-projects")}}
                if move || !files.with(Vec::is_empty) {
                    Button(
                        variant = ButtonVariant::Ghost,
                        size = ButtonSize::Xs,
                        attr:title = tr!("welcome-clear-recent-tooltip"),
                        on:click = move |_| recent.update(|r| r.clear())
                    ) {{tr!("clear")}}
                }
            }
            if move || files.with(Vec::is_empty) {
                column(class = "kirin-welcome__empty") {
                    Icon(icon = icons::INBOX, class = "kirin-welcome__empty-icon")
                    text {{tr!("welcome-no-recent-projects")}}
                    text(class = "kirin-muted") {{tr!("welcome-no-recent-projects-hint")}}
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
            crate::workspace::session::projects::open_project(workspace, path.clone())
        }
    };
    let menu = recent_menu(workspace, path.clone());
    view! {
        ContextMenu {
            ContextMenuTrigger {
                control(
                    class = "kirin-list-row kirin-welcome__row",
                    tabindex = Focus::Sequential,
                    a11y:label = tr!("welcome-open-recent", path = path.display().to_string()),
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
            MenuItem(on_select = UnsyncCallback::new(move |()| crate::workspace::session::projects::open_project(workspace, open.clone()))) {{tr!("open")}}
            MenuItem(on_select = UnsyncCallback::new(move |()| {
                let path = new_window.clone();
                crate::workspace::session::startup::open_window_then(move |workspace| crate::workspace::session::projects::open_project(workspace, path));
            })) {{tr!("open-in-new-window")}}
            MenuSeparator()
            MenuItem(on_select = UnsyncCallback::new(move |()| {
                let path = show.clone();
                crate::state::tasks::run(async move {
                    let _ = zgui::reactive::blocking(move || {
                        if opener::reveal(&path).is_err()
                            && let Err(error) = opener::open(path.parent().unwrap_or(&path))
                        {
                            log::warn!(target: "kirin::ui", "Could not open {}: {error}", path.display());
                        }
                    })
                    .await;
                });
            })) {{show_in_folder()}}
            MenuItem(on_select = UnsyncCallback::new(move |()| {
                if let Some(clipboard) = &clipboard {
                    clipboard.set_text(ClipboardKind::Standard, copy.to_string_lossy().into_owned());
                }
            })) {{tr!("copy-path")}}
            MenuSeparator()
            MenuItem(on_select = UnsyncCallback::new(move |()| {
                let path = remove.clone();
                recent.update(move |r| r.remove(&path));
            })) {{tr!("welcome-remove-recent")}}
        }
        .boxed()
    }
}

#[component]
fn Shortcuts(workspace: Workspace) -> impl IntoView {
    let app = App::get();
    let rows = TIPS
        .iter()
        .map(|command| {
            let key = move || app.keymap.label(&command.id);
            view! {
                row(class = "kirin-welcome__tip") {
                    box(class = "kirin-welcome__tip-key") {
                        {{move || key().map(|key| {
                        view! { Kbd {{key}} }.into_view()
                    })}}
                    }
                    text {{command.label()}}
                }
            }
            .into_view()
        })
        .collect::<Vec<_>>();
    view! {
        column(class = "kirin-welcome__section kirin-welcome__shortcuts") {
            row(class = "kirin-welcome__section-head") {
                text(class = "kirin-welcome__section-title") {{tr!("welcome-shortcuts")}}
                Button(
                    variant = ButtonVariant::Ghost,
                    size = ButtonSize::Xs,
                    attr:title = tr!("welcome-all-shortcuts-tooltip"),
                    on:click = move |_| crate::workspace::commands::dispatch::run(workspace.frame, &commands::SHORTCUTS.id)
                ) {{tr!("welcome-all-shortcuts")}}
            }
            {rows}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{NARROW_WIDTH, is_narrow};

    #[test]
    fn narrow_layout_tracks_measured_panel_width() {
        assert!(!is_narrow(None));
        assert!(!is_narrow(Some(0.0)));
        assert!(is_narrow(Some(NARROW_WIDTH - 1.0)));
        assert!(!is_narrow(Some(NARROW_WIDTH)));
        assert!(!is_narrow(Some(940.0)));
    }
}
