//! Dialog for choosing whether to add an import to the current project or a new window.
//!
//! Each window has one project. When the user imports into a window that already has a project,
//! Kirin asks whether to add the file to that project or to open it in a new window as a separate
//! project.

use crate::widgets::dialogs::show_modal;
use kirin_app::analysis::open::PreparedProgram;
use kirin_app::knowledge::Knowledge;
use kirin_app::project;
use zgui::prelude::*;
use zgui_ui::prelude::*;

/// Destination that the user chose for an import.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Destination {
    /// Add the file to the window's current project.
    Add,
    /// Open the file in a new window as a separate project.
    NewWindow,
}

/// Prompts the user to choose where to import `file`.
///
/// `title` is the window's project name. `then` is called with the choice. Cancel calls
/// nothing.
pub fn ask(
    window: Option<WindowId>,
    file: String,
    title: String,
    then: impl FnOnce(Destination) + 'static,
) {
    show_modal(window, move |modal| {
        let then = StoredValue::new_local(Some(Box::new(then) as Box<dyn FnOnce(Destination)>));
        let choose = move |destination: Destination| {
            modal.close();
            if let Some(then) = then.try_update_value(Option::take).flatten() {
                then(destination);
            }
        };
        let heading = tr!("form-import-target-title", file = file.as_str());
        let text = tr!(
            "form-import-target-description",
            file = file.as_str(),
            project = title.as_str(),
        );
        let add = tr!("form-import-target-add", project = title.as_str());
        let strings = StoredValue::new_local((heading, text, add));
        view! {
            AlertDialogContent {
                AlertDialogHeader {
                    AlertDialogTitle {{move || strings.with_value(|s| s.0.clone())}}
                    AlertDialogDescription {{move || strings.with_value(|s| s.1.clone())}}
                }
                AlertDialogFooter {
                    AlertDialogCancel(size = ButtonSize::Sm) {{tr!("cancel")}}
                    Button(variant = ButtonVariant::Outline, size = ButtonSize::Sm, on:click = move |_| choose(Destination::NewWindow)) {{tr!("form-import-target-new-window")}}
                    Button(size = ButtonSize::Sm, on:click = move |_| choose(Destination::Add)) {{move || strings.with_value(|s| s.2.clone())}}
                }
            }
        }
    });
}

/// Adds the imported programs to the project in `document` and embeds their files.
///
/// Each program is added to the result of the one before it. The call writes the project, so it
/// runs on a worker.
///
/// # Errors
///
/// Returns a message if a program cannot be added, or if `prepared` is empty.
pub fn add_programs(
    document: &Knowledge,
    prepared: &[PreparedProgram],
) -> Result<Knowledge, String> {
    let mut knowledge: Option<Knowledge> = None;
    for p in prepared {
        let next = project::add_program(
            knowledge.as_ref().unwrap_or(document),
            &p.view.program,
            &p.source,
        )?;
        knowledge = Some(next);
    }
    knowledge.ok_or_else(|| tr!("form-import-nothing-to-add"))
}
