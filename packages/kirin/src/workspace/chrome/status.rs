//! Status bar of a main window.
//!
//! It shows the active program, its architecture, and the cursor address on the left.
//!
//! In a multi-file project, the program name is a menu for switching files. Running tasks appear on
//! the right. The bar shows only ambient state, never errors. Empty slots use no space.

use crate::state::App;
use crate::widgets::{IconProps, icons};
use kirin_app::commands;
use kirin_app::navigation::PanelId;
use zgui::prelude::*;

use super::activity::ActivityProps;
use crate::widgets::search_popover::{Entry, Options, SearchPopoverProps};
use crate::workspace::frame::Workspace;

/// Content of the left segments of the status bar for the active program view.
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
        Some(length) => tr!(
            "status-address-selection",
            address = format!("{address:#x}"),
            count = length,
        ),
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
                    .and_then(|p| p.program(&context.program.image))
                    .map(|program| program.name.clone())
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

// Returns the image and display name of each program of `project` in the order in which the project
// lists them.
fn files(project: &crate::state::hub::Project) -> Vec<(String, String)> {
    project
        .programs
        .iter()
        .map(|program| (program.image.clone(), program.name.clone()))
        .collect()
}

/// Shows the name of the active program. In a multi-file project, the name opens a menu of the
/// files of the project.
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
            text(class = "kirin-status-segment kirin-status-program kirin-ellipsis") {{name}}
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
                    crate::workspace::views::show_program(workspace, &program)
                })
                .detail((!open.contains(file)).then(|| tr!("status-file-not-open")))
                .checked(*file == image)
            })
            .collect::<Vec<_>>()
    });
    crate::Boxed::boxed(view! {
        SearchPopover(
            options = {Options {
                placeholder: tr!("status-file-search-placeholder"),
                empty: tr!("status-file-search-empty"),
            }},
            entries = entries,
            label = tr!("status-switch-file"),
            class = "kirin-status-segment kirin-status-program kirin-status-button kirin-ellipsis"
        ) {
            text {{name}}
            Icon(icon = icons::CHEVRONS_UP_DOWN)
        }
    })
}

/// Shows the cursor address and selection. Pressing it opens the finder, which goes to an address
/// or symbol.
#[component]
fn AddressSegment(workspace: Workspace, address: String) -> impl IntoView {
    let app = App::get();
    let tooltip = move || match app.keymap.label(&commands::FIND.id) {
        Some(key) => tr!(
            "label-with-shortcut",
            label = commands::FIND.label(),
            shortcut = key,
        ),
        None => commands::FIND.label(),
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
