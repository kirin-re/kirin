//! The status bar.
//!
//! On the left, it shows the active program, its architecture and the cursor address. In a
//! multi-file project the program name is a menu for switching files. Running tasks appear on the
//! right. The status bar only shows ambient state, never errors, and empty slots take no room.

use crate::state::App;
use crate::widgets::{IconProps, icons};
use kirin_app::commands;
use kirin_app::navigation::PanelId;
use zgui::prelude::*;

use super::activity::ActivityProps;
use crate::widgets::search_popover::{Entry, Options, SearchPopoverProps};
use crate::workspace::frame::Workspace;

/// The content of the left segments for the active program view.
#[derive(Clone, PartialEq)]
struct Shown {
    view: PanelId,
    image: String,
    name: String,
    architecture: String,
    address: String,
}

fn address_text(address: u64, selected: Option<u64>) -> String {
    match selected {
        Some(length) => format!("@ 0x{address:x}, {length} bytes selected"),
        None => format!("@ 0x{address:x}"),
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
                    .and_then(|p| p.names.get(&context.program.image).cloned())
            })
            .unwrap_or_else(|| context.program.name.clone());
        Some(Shown {
            view: context.source,
            image: context.program.image.clone(),
            name,
            architecture: context.program.architecture.clone(),
            address: address_text(context.address(), context.selection.byte_len()),
        })
    });
    let wide = move || workspace.frame.size.get().0 >= 900.0;
    // The project's files and names: the picker is built again when they change.
    let members = Memo::new(move |_| {
        let image = shown.with(|s| s.as_ref().map(|s| s.image.clone()))?;
        app.hub
            .projects
            .with(|p| p.get(&image).map(|p| (p.images.clone(), p.names.clone())))
    });
    view! {
        row(class = "kirin-statusbar") {
            {{move || shown.get().filter(|_| members.with(|_| true)).map(|shown| view! {
                ProgramSegment(workspace = workspace, view = shown.view, image = shown.image.clone(), name = shown.name.clone())
            }.into_view())}}
            {{move || shown.get().filter(|_| wide()).map(|shown| view! {
                text(class = "kirin-status-segment kirin-status-segment--fixed kirin-ellipsis") {{shown.architecture}}
            }.into_view())}}
            {{move || shown.get().map(|shown| {
                view! { AddressSegment(workspace = workspace, address = shown.address) }.into_view()
            })}}
            spacer()
            Activity(workspace = workspace)
        }
    }
}

/// Shows the name of the active program. In a multi-file project, it is a menu of the project's
/// files.
#[component]
fn ProgramSegment(
    workspace: Workspace,
    view: PanelId,
    image: String,
    name: String,
) -> impl IntoView {
    let app = App::get();
    let files: Vec<(String, String)> = app.hub.projects.with_untracked(|p| {
        p.get(&image)
            .map(|project| {
                project
                    .images
                    .iter()
                    .map(|i| {
                        (
                            i.clone(),
                            project.names.get(i).cloned().unwrap_or_else(|| i.clone()),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default()
    });
    if files.len() <= 1 {
        return crate::Boxed::boxed(view! {
            text(class = "kirin-status-segment kirin-status-program kirin-ellipsis") {{name}}
        });
    }
    let _ = view;
    // Open programs say so; the others open when picked.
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
                    crate::workspace::views::show_program(workspace, &program)
                })
                .detail((!open.contains(file)).then(|| "Not open".to_owned()))
                .checked(*file == image)
            })
            .collect::<Vec<_>>()
    });
    crate::Boxed::boxed(view! {
        SearchPopover(
            options = {Options {
                placeholder: "Search files in this project",
                empty: "No file matches this search.",
            }},
            entries = entries,
            label = "Switch to another file of this project",
            class = "kirin-status-segment kirin-status-program kirin-status-button kirin-ellipsis"
        ) {
            text {{name}}
            Icon(icon = icons::CHEVRONS_UP_DOWN)
        }
    })
}

/// Shows the cursor address and selection, which opens Go to when pressed.
#[component]
fn AddressSegment(workspace: Workspace, address: String) -> impl IntoView {
    let app = App::get();
    let tooltip = move || match app.keymap.label(&commands::FIND.id) {
        Some(key) => format!("Go to address or symbol ({key})"),
        None => "Go to address or symbol".to_owned(),
    };
    view! {
        control(
            class = "kirin-status-segment kirin-status-button kirin-mono kirin-ellipsis",
            tabindex = Focus::Programmatic,
            a11y:label = tooltip,
            attr:title = move || Some(tooltip()),
            on:click = move |_| crate::workspace::dispatch::run(workspace.frame, &commands::FIND.id)
        ) {{address}}
    }
}

#[cfg(test)]
mod tests {
    use super::address_text;

    #[test]
    fn the_address_names_the_selection_size() {
        assert_eq!(address_text(0x401000, None), "@ 0x401000");
        assert_eq!(address_text(0x10, Some(4)), "@ 0x10, 4 bytes selected");
    }
}
