//! Saves and restores program views with the session.
//!
//! A saved view records `{version, id, image, project, navigation}`. Views of untitled projects are
//! not saved, since only saved projects can be reopened. Restoring a view reopens its project,
//! unless another restored view already did, then restores the cached analysis and the view's
//! position.

use std::path::PathBuf;

use crate::analysis::runs::{Choice, Target};
use crate::state::App;
use kirin_app::analysis::open::OpenRequest;
use kirin_app::identity;
use kirin_app::navigation::{Navigation, PanelId};
use kirin_app::program_view::ProgramView;
use kirin_app::project::ProjectProgram;
use kirin_core::analysis::AnalysisOptions;
use serde_json::{Value, json};
use zgui::prelude::*;

use super::model;

/// Image of the built-in sample program, which `--sample` restores without a project.
const SAMPLE: &str = "kirin.sample.v1";

/// Returns the state of program view `id` for the session.
///
/// Views of untitled projects are left out, since a later session could not reopen them.
pub fn save(app: App, id: PanelId) -> Option<Value> {
    let model = model(app, id)?;
    // Tracked so that navigating or zooming saves the session. Scrolling and panning do not: the
    // position is recorded by the next save and by the save on quit.
    model.view.track();
    let image = model.image();
    // Tracked so that saving an untitled project records its views.
    let project = app
        .hub
        .projects
        .with(|p| p.get(&image).and_then(|project| project.file.clone()));
    if project.is_none() && image != SAMPLE {
        return None;
    }
    Some(json!({
        "version": 2,
        "id": id,
        "image": image,
        "project": project,
        "navigation": model.snapshot(),
    }))
}

/// Recreates program view `id` from `value`, or says why it cannot.
pub fn restore(app: App, id: PanelId, value: Value) -> Result<(), String> {
    let (view, notes, source, pending) = prepare(app, &value)?;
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
    super::create(app, id, view, notes, source);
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

/// A restored view: its view, notes and source, and the options to analyze it with again.
type Prepared = (
    ProgramView,
    Vec<String>,
    Option<PathBuf>,
    Option<AnalysisOptions>,
);

fn prepare(app: App, value: &Value) -> Result<Prepared, String> {
    let (program, notes, source, pending) = match value["image"].as_str() {
        Some(image) if image != SAMPLE => {
            let file = value["project"]
                .as_str()
                .filter(|file| !file.is_empty())
                .map(PathBuf::from)
                .ok_or("This program's project was never saved. Import the binary again.")?;
            // The program as the project records it: from the project already open, else from
            // its file, which is then opened.
            let open = app.hub.projects.with_untracked(|p| {
                let project = p
                    .get(image)
                    .filter(|project| project.file.as_ref() == Some(&file))?;
                Some(ProjectProgram {
                    image: image.to_owned(),
                    name: project.names.get(image).cloned().unwrap_or_default(),
                    source: project.sources.get(image)?.clone(),
                    raw: None,
                    member: project.members.get(image).cloned(),
                    analysis: project.analyses.get(image).cloned(),
                    manual: project.manual.contains(image),
                })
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
                        return Err(format!("{} no longer holds this program.", file.display()));
                    };
                    let name = file
                        .file_stem()
                        .map_or_else(String::new, |s| s.to_string_lossy().into_owned());
                    // The main window is placed later, and the workspace reassigns it.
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
            // Its cached analysis when that matches how the project analyzed it, else only
            // loaded: an unanalyzed program reopens unanalyzed, and one whose cache is gone is
            // analyzed again in the background.
            match OpenRequest::default().load_program(&program) {
                Ok((opened, pending)) => (
                    opened.program,
                    opened.notes,
                    Some(program.source.clone()),
                    pending,
                ),
                Err(error) => {
                    if installed {
                        crate::project::knowledge::close(image);
                    }
                    return Err(format!(
                        "{error} Open {} again with File → Open project….",
                        file.display()
                    ));
                }
            }
        }
        Some(SAMPLE) if std::env::args().any(|arg| arg == "--sample") => {
            (kirin_core::program::sample(), Vec::new(), None, None)
        }
        _ => return Err("Import a binary to create a program view.".into()),
    };
    let mut view = ProgramView::new(program).map_err(str::to_owned)?;
    if let Ok(navigation) = serde_json::from_value::<Navigation>(value["navigation"].clone())
        && navigation.current.location.image == view.program.image
    {
        view.navigation = navigation;
    }
    Ok((view, notes, source, pending))
}
