//! Asks where an import should go.
//!
//! A window holds one project. Importing into a window that already has one asks whether to add the
//! file to that project or to open it in a new window as a separate project.

use crate::widgets::dialogs::show_modal;
use kirin_app::analysis::open::PreparedProgram;
use kirin_app::knowledge::Knowledge;
use kirin_app::project::{self, ProjectProgram};
use zgui::prelude::*;
use zgui_ui::prelude::*;

/// Where the user wants an import to go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Destination {
    /// Into the window's project.
    Add,
    /// Open the file in a new window as a separate project.
    NewWindow,
}

/// Toast when the program imported is open already, shown in the window that asked.
pub const OPEN_ALREADY: &str = "That file is open already.";
/// Toast when the project cannot take the import now.
pub const BUSY: &str = "The project is busy. Import the file again in a moment.";

/// Returns the toast shown when adding to the project failed.
pub fn add_failed(error: &str) -> String {
    format!("The file could not be added to the project: {error}")
}

/// Asks where the import of `file` goes, given the window holding the project `title`.
///
/// `then` hears the answer. Cancel calls nothing.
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

/// Returns how the project records an imported program.
pub fn project_program(prepared: &PreparedProgram) -> ProjectProgram {
    let program = &prepared.view.program;
    ProjectProgram {
        image: program.image.clone(),
        name: program.name.clone(),
        source: prepared.source.clone(),
        raw: program.raw_image.clone(),
        analysis: program.analysis.clone(),
        manual: false,
        member: program
            .member
            .as_ref()
            .map(|member| member.selector.clone()),
    }
}

/// Adds the imported programs to the project `document` describes, embedding their files.
///
/// Writes the project, so it belongs on a worker.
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
