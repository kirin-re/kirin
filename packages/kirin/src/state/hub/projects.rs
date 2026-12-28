//! Open projects in the hub.
//!
//! The hub tracks the open projects, the knowledge that each one edits, and where each is saved.

use kirin_app::{knowledge::Knowledge, project::ProjectProgram};
use std::{path::PathBuf, sync::Arc};

/// Open project.
///
/// A project contains one or more programs (e.g. the members of a static library or files added to
/// it). It belongs to one main window.
#[derive(Clone)]
pub struct State {
    /// Main window that shows the project ([`crate::state::hub::WindowKey`]).
    pub window: u64,
    /// Programs in the project, in the order they were added.
    pub programs: Vec<ProjectProgram>,
    /// Knowledge of the project. It is `None` until the project is created or opened. A busy or
    /// failed project keeps the knowledge that it last had.
    pub document: Option<Arc<Knowledge>>,
    /// Status that controls whether the project can accept an edit now.
    pub status: Status,
    /// Project file. It is `None` until an untitled project is saved for the first time.
    pub file: Option<PathBuf>,
    /// Revision last saved or opened.
    pub saved: u64,
    /// Name of the program for prompts and suggested file names.
    pub name: String,
    /// Original binary the project was imported from. Used by the Save As dialog.
    pub source: Option<PathBuf>,
}

/// Readiness state of a project's knowledge, controlling whether edits are accepted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    /// The knowledge is being created, or an edit is being saved into it.
    Busy,
    /// The knowledge is loaded, and nothing is being saved.
    Ready,
    /// Creating the knowledge or applying an edit failed with this message.
    Failed(String),
}

impl State {
    /// Returns the program `image` of the project, or `None` if the project has no such program.
    pub fn program(&self, program_id: &str) -> Option<&ProjectProgram> {
        self.programs
            .iter()
            .find(|program| program.image == program_id)
    }

    /// Returns the program `image` of the project so that the caller can change its project record.
    pub fn program_mut(&mut self, program_id: &str) -> Option<&mut ProjectProgram> {
        self.programs
            .iter_mut()
            .find(|program| program.image == program_id)
    }

    /// Returns the project's program images in the order they were added.
    pub fn images(&self) -> Vec<String> {
        self.programs
            .iter()
            .map(|program| program.image.clone())
            .collect()
    }

    /// Returns the failure message preventing the project from accepting edits.
    pub fn failure(&self) -> Option<String> {
        match &self.status {
            Status::Failed(error) => Some(error.clone()),
            Status::Busy | Status::Ready => None,
        }
    }

    /// Returns the reason why the project cannot accept an edit now, or `None` if it can.
    pub fn blocker(&self) -> Option<String> {
        match &self.status {
            Status::Ready => None,
            Status::Busy => Some(tr!("project-busy")),
            Status::Failed(error) => Some(error.clone()),
        }
    }

    /// Returns `true` if the project has changes that are not saved to its file.
    pub fn modified(&self) -> bool {
        self.document
            .as_ref()
            .is_some_and(|document| document.revision() != self.saved)
    }

    /// Returns the name shown in tabs, titles, and prompts.
    pub fn title(&self) -> String {
        self.file
            .as_ref()
            .and_then(|file| file.file_stem())
            .map_or_else(
                || self.name.clone(),
                |stem| stem.to_string_lossy().into_owned(),
            )
    }
}
/// Open projects. Each project is found by the image of any of its programs.
#[derive(Clone, Default)]
pub struct Projects(Vec<State>);

impl Projects {
    pub fn get(&self, program_id: &str) -> Option<&State> {
        self.0
            .iter()
            .find(|state| state.program(program_id).is_some())
    }
    pub fn get_mut(&mut self, program_id: &str) -> Option<&mut State> {
        self.0
            .iter_mut()
            .find(|state| state.program(program_id).is_some())
    }
    pub fn contains_key(&self, program_id: &str) -> bool {
        self.get(program_id).is_some()
    }
    /// Adds the project `state` and replaces any project that contains one of its programs.
    pub fn insert(&mut self, state: State) {
        self.0.retain(|old| {
            !old.programs
                .iter()
                .any(|program| state.program(&program.image).is_some())
        });
        self.0.push(state);
    }

    /// Forgets the whole project that contains `image`.
    pub fn remove(&mut self, program_id: &str) -> Option<State> {
        let index = self
            .0
            .iter()
            .position(|state| state.program(program_id).is_some())?;
        Some(self.0.remove(index))
    }
    /// Returns the first image and project of the main window `window`.
    pub fn of_window(&self, window: u64) -> Option<(&String, &State)> {
        self.iter().find(|(_, state)| state.window == window)
    }
    /// Iterates over each project once with its first image.
    pub fn iter(&self) -> impl Iterator<Item = (&String, &State)> {
        self.0
            .iter()
            .filter_map(|state| Some((&state.programs.first()?.image, state)))
    }
    /// Iterates over the images of all open programs.
    pub fn keys(&self) -> impl Iterator<Item = &String> {
        self.0
            .iter()
            .flat_map(|state| state.programs.iter().map(|program| &program.image))
    }
    pub fn values(&self) -> impl Iterator<Item = &State> {
        self.0.iter()
    }
}
