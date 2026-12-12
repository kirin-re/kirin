//! Import target choice.
//!
//! Kirin asks the user where an import should go.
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
    /// Add the file to the project of the window.
    Add,
    /// Open the file in a new window as a separate project.
    NewWindow,
}

/// Toast text for an import whose program is already open. It is shown in the window that started
/// the import.
pub const OPEN_ALREADY: &str = "That file is open already.";
/// Toast text for an import that the project cannot accept right now.
pub const BUSY: &str = "The project is busy. Import the file again in a moment.";

/// Asks where the import of `file` goes.
///
/// `title` is the name of the project of the window. `then` is called with the choice. Cancel calls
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
        let heading = format!("Import {file}");
        let text = format!(
            "This window holds {title}. Add {file} to it, or import it into a new window as a \
             project of its own."
        );
        let add = format!("Add to {title}");
        let strings = StoredValue::new_local((heading, text, add));
        view! {
            AlertDialogContent {
                AlertDialogHeader {
                    AlertDialogTitle {{move || strings.with_value(|s| s.0.clone())}}
                    AlertDialogDescription {{move || strings.with_value(|s| s.1.clone())}}
                }
                AlertDialogFooter {
                    AlertDialogCancel {"Cancel"}
                    Button(variant = ButtonVariant::Outline, on:click = move |_| choose(Destination::NewWindow)) {"New window"}
                    Button(on:click = move |_| choose(Destination::Add)) {{move || strings.with_value(|s| s.2.clone())}}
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
    knowledge.ok_or_else(|| "Nothing to add".to_owned())
}
