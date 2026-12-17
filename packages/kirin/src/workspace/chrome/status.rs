//! Status bar of a main window.
//!
//! It shows the active program, its architecture, and the cursor address on the left.
//!
//! In a multi-file project, the program name is a menu for switching files. The Notification
//! Center sits on the right. Empty slots use no space.

use crate::state::App;
use crate::widgets::{IconProps, icons};
use kirin_app::commands;
use kirin_app::navigation::PanelId;
use zgui::prelude::*;
use zgui_ui::prelude::*;

use super::notifications::NotificationCenterStatusProps;
use crate::widgets::search_popover::{Entry, Options, SearchPopoverProps};
use crate::workspace::frame::Workspace;

/// Which side of the status bar a [`StatusSegment`] sits on, determining where its divider draws.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum StatusSide {
    #[default]
    Left,
    Right,
}

/// Standardized full-height segment in the status bar.
///
/// Pass `interactive = true` when wrapping a clickable `zgui_ui` ghost button or popover trigger
/// so the button fills the segment edge-to-edge.
#[component]
pub fn StatusSegment(
    #[prop(default = StatusSide::Left)] side: StatusSide,
    #[prop(default = false)] interactive: bool,
    #[prop(default = false)] fixed: bool,
    #[prop(into, optional)] class: Classes,
    children: Children,
) -> impl IntoView {
    let base = match (side, interactive, fixed) {
        (StatusSide::Left, false, false) => "kirin-status-segment",
        (StatusSide::Left, false, true) => "kirin-status-segment kirin-status-segment--fixed",
        (StatusSide::Left, true, false) => "kirin-status-segment kirin-status-segment--interactive",
        (StatusSide::Left, true, true) => {
            "kirin-status-segment kirin-status-segment--interactive kirin-status-segment--fixed"
        }
        (StatusSide::Right, false, false) => "kirin-status-segment kirin-status-segment--right",
        (StatusSide::Right, false, true) => {
            "kirin-status-segment kirin-status-segment--right kirin-status-segment--fixed"
        }
        (StatusSide::Right, true, false) => {
            "kirin-status-segment kirin-status-segment--right kirin-status-segment--interactive"
        }
        (StatusSide::Right, true, true) => {
            "kirin-status-segment kirin-status-segment--right kirin-status-segment--interactive kirin-status-segment--fixed"
        }
    };
    view! {
        row(class = base, class = class) {
            {children.into_view_once()}
        }
    }
}

/// Content of the left segments of the status bar for the active program view.
#[derive(Clone, PartialEq)]
struct Shown {
    view: PanelId,
    image: String,
    name: String,
    architecture: String,
    address: u64,
    selected: Option<u64>,
}

fn address_text(address: u64, selected: Option<u64>) -> String {
    match selected {
        Some(length) => tr!(
            "status-address-selection",
            address = format!("{address:#x}"),
            count = length,
        ),
        None => format!("0x{address:x}"),
    }
}

#[component]
pub fn StatusBar(workspace: Workspace) -> impl IntoView {
    let app = App::get();
    let shown = Memo::new(move |_| {
        let context = workspace.active_context()?;
        let name = app
            .hub
            .projects
            .with(|p| {
                p.get(&context.program.image)
                    .and_then(|p| p.program(&context.program.image))
                    .map(|program| program.name.clone())
            })
            .unwrap_or_else(|| context.program.name.clone());
        Some(Shown {
            view: context.source,
            image: context.program.image.clone(),
            name,
            architecture: context.program.architecture.clone(),
            address: context.address(),
            selected: context.selection.byte_len(),
        })
    });
    // A change to the files of the project rebuilds the program segment and, with it, the file
    // picker.
    let members = Memo::new(move |_| {
        let image = shown.with(|s| s.as_ref().map(|s| s.image.clone()))?;
        app.hub.projects.with(|p| p.get(&image).map(files))
    });
    view! {
        row(class = "kirin-statusbar") {
            {{move || shown.get().filter(|_| members.with(|_| true)).map(|shown| view! {
                ProgramSegment(workspace = workspace, view = shown.view, image = shown.image.clone(), name = shown.name.clone())
            }.into_view())}}
            {{move || shown.get().map(|shown| view! {
                StatusSegment(fixed = true) {
                    text(class = "kirin-ellipsis") {{shown.architecture}}
                }
            }.into_view())}}
            {{move || shown.get().map(|shown| {
                view! { AddressSegment(workspace = workspace, address = shown.address, selected = shown.selected) }.into_view()
            })}}
            spacer()
            ServerStatusSegment()
            NotificationCenterStatus(workspace = workspace)
        }
    }
}

// Returns the image and display name of each program in `project`, in project order.
fn files(project: &crate::state::hub::Project) -> Vec<(String, String)> {
    project
        .programs
        .iter()
        .map(|program| (program.image.clone(), program.name.clone()))
        .collect()
}

/// Shows the active program's name. In a multi-file project, clicking it opens a menu of the
/// project's files.
#[component]
fn ProgramSegment(
    workspace: Workspace,
    view: PanelId,
    image: String,
    name: String,
) -> impl IntoView {
    let app = App::get();
    let files: Vec<(String, String)> = app
        .hub
        .projects
        .with_untracked(|p| p.get(&image).map(files).unwrap_or_default());
    if files.len() <= 1 {
        return crate::Boxed::boxed(view! {
            StatusSegment(class = "kirin-status-program") {
                text(class = "kirin-ellipsis") {{name}}
            }
        });
    }
    let _ = view;
    // Programs that are not open are marked "Not open", and they open when picked.
    let entries = Signal::derive_local(move || {
        let open: std::collections::HashSet<String> = app
            .hub
            .contexts
            .with(|c| c.values().map(|c| c.program.image.clone()).collect());
        files
            .iter()
            .enumerate()
            .map(|(key, (file, label))| {
                let program = file.clone();
                Entry::new(key as u64, label.clone(), move || {
                    crate::workspace::dock::views::show_program(workspace, &program)
                })
                .detail((!open.contains(file)).then(|| tr!("status-file-not-open")))
                .checked(*file == image)
            })
            .collect::<Vec<_>>()
    });
    crate::Boxed::boxed(view! {
        StatusSegment(interactive = true) {
            SearchPopover(
                options = {Options {
                    placeholder: tr!("status-file-search-placeholder"),
                    empty: tr!("status-file-search-empty"),
                }},
                entries = entries,
                label = tr!("status-switch-file"),
                class = "kirin-status-segment__button kirin-status-program kirin-ellipsis"
            ) {
                text {{name}}
                Icon(icon = icons::CHEVRONS_UP_DOWN)
            }
        }
    })
}

/// Shows the cursor address and selection. Pressing it opens the finder, which goes to an address
/// or symbol.
#[component]
fn AddressSegment(workspace: Workspace, address: u64, selected: Option<u64>) -> impl IntoView {
    let app = App::get();
    let tooltip = move || match app.keymap.label(&commands::FIND.id) {
        Some(key) => tr!(
            "label-with-shortcut",
            label = commands::FIND.label(),
            shortcut = key,
        ),
        None => commands::FIND.label(),
    };
    let hex = format!("0x{address:x}");
    let full = address_text(address, selected);
    let (prefix, suffix) = match full.split_once(&hex) {
        Some((pre, suf)) => (pre.to_owned(), suf.to_owned()),
        None => (full, String::new()),
    };
    view! {
        StatusSegment(interactive = true) {
            Button(
                variant = ButtonVariant::Ghost,
                size = ButtonSize::Xs,
                class = "kirin-status-segment__button kirin-status-address kirin-ellipsis",
                a11y:label = tooltip,
                attr:title = Signal::derive_local(move || Some(tooltip())),
                on:click = move |_| crate::workspace::commands::dispatch::run(workspace.frame, &commands::FIND.id)
            ) {
                {{(!prefix.is_empty()).then(|| view! { text {{prefix}} }.into_view())}}
                text(class = "kirin-status-address__hex kirin-mono") {{hex}}
                {{(!suffix.is_empty()).then(|| view! { text {{suffix}} }.into_view())}}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::address_text;

    #[test]
    fn the_address_names_the_selection_size() {
        assert_eq!(address_text(0x401000, None), "0x401000");
        assert_eq!(address_text(0x10, Some(4)), "0x10, 4 bytes selected");
    }
}

/// Compact right-side indicator when the local MCP/RPC server is running or failed.
#[component]
fn ServerStatusSegment() -> impl IntoView {
    let app = App::get();
    view! {
        {{move || {
            let label = match app.server.status.get() {
                crate::server::ServerStatus::Stopped => return None,
                crate::server::ServerStatus::Running(info) => {
                    if info.read_only {
                        tr!("status-server-read-only", port = info.port)
                    } else {
                        tr!("status-server-read-write", port = info.port)
                    }
                }
                crate::server::ServerStatus::Failed(_) => tr!("status-server-error"),
            };
            Some(view! {
                StatusSegment(side = StatusSide::Right, interactive = true) {
                    Button(
                        variant = ButtonVariant::Ghost,
                        size = ButtonSize::Xs,
                        class = "kirin-status-segment__button",
                        on:click = move |_| crate::windows::preferences::open_server(),
                    ) {
                        text() {{label}}
                    }
                }
            }.into_view())
        }}}
    }
}
