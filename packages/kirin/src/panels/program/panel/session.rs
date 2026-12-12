//! Saving and restoring program views with the session.
//!
//! [`save`] writes each view as `{version, id, image, project, navigation}`. Views of untitled
//! projects are not saved, since only saved projects can be reopened.
//!
//! [`restore`] opens the project file unless the project is already open from that file. It then
//! loads the program and uses its cached analysis if the cache matches how the project analyzed it.
//! Finally, it restores the position of the view.

use std::path::PathBuf;

use crate::analysis::runs::{Choice, Target};
use crate::state::App;
use kirin_app::analysis::open::OpenRequest;
use kirin_app::identity;
use kirin_app::navigation::{Navigation, PanelId};
use kirin_app::program_view::ProgramView;
use kirin_core::analysis::AnalysisOptions;
use kirin_core::note::Note;
use serde_json::{Value, json};
use zgui::prelude::*;

use super::model;

/// Returns the state of program view `id` for the session.
///
/// Views of untitled projects are left out, since a later session could not reopen them.
pub fn save(id: PanelId) -> Option<Value> {
    let app = App::get();
    let model = model(id)?;
    // The view is tracked so that navigating or zooming saves the session. Scrolling and panning do
    // not, so the position is written by whichever save comes next.
    model.view.track();
    let image = model.image();
    // The project is tracked so that the view is saved once its project gets a file.
    let project = app
        .hub
        .projects
        .with(|p| p.get(&image).and_then(|project| project.file.clone()))?;
    Some(json!({
        "version": 2,
        "id": id,
        "image": image,
        "project": project,
        "navigation": model.snapshot(),
    }))
}

/// Recreates program view `id` from `value`.
///
/// # Errors
///
/// Returns the reason as an error if the view cannot be restored.
pub fn restore(id: PanelId, value: Value) -> Result<(), String> {
    let (view, notes, source, pending) = prepare(&value)?;
    if let Some(saved) = value["id"]
        .as_u64()
        .filter(|saved| *saved != 0 && *saved == id)
    {
        identity::reserve(saved);
    }
    let target = match (&pending, &source) {
        (Some(_), Some(source)) => Some(Target {
            image: view.program.image.clone(),
            name: view.program.name.clone(),
            source: source.clone(),
            program: view.program.clone(),
        }),
        _ => None,
    };
    super::create(id, view, notes, source);
    if let (Some(options), Some(target)) = (pending, target) {
        crate::analysis::runs::start(
            vec![target],
            Choice {
                options,
                scan_folder: false,
            },
        );
    }
    Ok(())
}

/// State that `prepare` loads and from which `restore` builds a view.
///
/// The analysis options are set when the program must be analyzed again in the background.
type Prepared = (
    ProgramView,
    Vec<Note>,
    Option<PathBuf>,
    Option<AnalysisOptions>,
);

/// Loads the program recorded in the saved `value` and builds its view from it.
fn prepare(value: &Value) -> Result<Prepared, String> {
    let app = App::get();
    let (program, notes, source, pending) = match value["image"].as_str() {
        Some(image) => {
            let file = value["project"]
                .as_str()
                .filter(|file| !file.is_empty())
                .map(PathBuf::from)
                .ok_or_else(|| tr!("listing-project-never-saved"))?;
            // The program is taken from the project if the project is already open. Otherwise, the
            // project file is opened first.
            let open = app.hub.projects.with_untracked(|p| {
                let project = p
                    .get(image)
                    .filter(|project| project.file.as_ref() == Some(&file))?;
                project.program(image).cloned()
            });
            let (program, installed) = match open {
                Some(program) => (program, false),
                None => {
                    let opened = kirin_app::project::open(&file)?;
                    let Some(program) = opened
                        .programs
                        .iter()
                        .find(|program| program.image == image)
                        .cloned()
                    else {
                        kirin_app::project::discard(&opened.knowledge);
                        return Err(tr!(
                            "listing-program-not-in-project",
                            project = file.display().to_string(),
                        ));
                    };
                    let name = file
                        .file_stem()
                        .map_or_else(String::new, |s| s.to_string_lossy().into_owned());
                    // Window 0 is a placeholder. The dock reports the main window of the view when
                    // it places the view.
                    crate::project::knowledge::install(
                        opened.programs,
                        name,
                        opened.knowledge,
                        Some(file.clone()),
                        0,
                    );
                    (program, true)
                }
            };
            // The cached analysis is used if it matches how the project analyzed the program.
            // Otherwise, the program is loaded without it. An unanalyzed program reopens
            // unanalyzed, and a program whose cache is gone is analyzed again in the background.
            match OpenRequest::default().load_program(&program) {
                Ok((opened, pending)) => (
                    opened.program,
                    opened.notes,
                    program.source.clone(),
                    pending,
                ),
                Err(error) => {
                    if installed {
                        // Only a project that this call installed is closed.
                        crate::project::knowledge::close(image);
                    }
                    return Err(tr!(
                        "listing-reopen-project",
                        error = error,
                        project = file.display().to_string(),
                    ));
                }
            }
        }
        None => return Err(tr!("listing-import-to-create-view")),
    };
    let mut view = ProgramView::new(program)?;
    if let Ok(navigation) = serde_json::from_value::<Navigation>(value["navigation"].clone())
        && navigation.current.location.image == view.program.image
    {
        view.navigation = navigation;
    }
    Ok((view, notes, source, pending))
}
