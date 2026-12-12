//! The open projects, with the knowledge each one edits and the file it is saved to.

use kirin_app::{knowledge::Knowledge, project::ProjectProgram};
use std::{path::PathBuf, sync::Arc};

/// An open project.
///
/// A project holds one or more programs, such as the members of a static library or files added
/// to it. It belongs to one main window.
#[derive(Clone)]
pub struct State {
    /// The main window that shows the project ([`crate::state::hub::WindowKey`]).
    pub window: u64,
    /// Its programs, in the order they were added.
    pub programs: Vec<ProjectProgram>,
    /// Its knowledge, which is `None` until the project is created or opened. A busy or failed
    /// project keeps the knowledge it last had.
    pub document: Option<Arc<Knowledge>>,
    /// Whether the project can take an edit now.
    pub status: Status,
    /// The project file. `None` until an untitled project is saved for the first time.
    pub file: Option<PathBuf>,
    /// The revision last saved or opened.
    pub saved: u64,
    /// The program's name, for prompts and suggested file names.
    pub name: String,
    /// The binary it was imported from, for the Save As dialog.
    pub source: Option<PathBuf>,
}

/// The state of a project's knowledge, which decides whether the project can take an edit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    /// Its knowledge is being created, or an edit is being saved into it.
    Busy,
    /// Its knowledge is loaded and nothing is being saved.
    Ready,
    /// Creating its knowledge or applying an edit failed with this message.
    Failed(String),
}

impl State {
    /// Returns the program `image` of the project.
    pub fn program(&self, image: &str) -> Option<&ProjectProgram> {
        self.programs.iter().find(|program| program.image == image)
    }

    /// Returns the program `image` of the project, to change how the project records it.
    pub fn program_mut(&mut self, image: &str) -> Option<&mut ProjectProgram> {
        self.programs
            .iter_mut()
            .find(|program| program.image == image)
    }

    /// Returns the images of its programs, in the order they were added.
    pub fn images(&self) -> Vec<String> {
        self.programs
            .iter()
            .map(|program| program.image.clone())
            .collect()
    }

    /// Returns the message of the failure that stops the project from taking edits.
    pub fn failure(&self) -> Option<String> {
        match &self.status {
            Status::Failed(error) => Some(error.clone()),
            Status::Busy | Status::Ready => None,
        }
    }

    /// Returns why the project cannot take an edit now, or `None` if it can.
    pub fn blocker(&self) -> Option<String> {
        match &self.status {
            Status::Ready => None,
            Status::Busy => Some("Project storage is busy".into()),
            Status::Failed(error) => Some(error.clone()),
        }
    }

    /// Returns true if the project has changes that are not saved to its file.
    pub fn modified(&self) -> bool {
        self.document
            .as_ref()
            .is_some_and(|document| document.revision() != self.saved)
    }

    /// Returns the name shown in tabs, titles and prompts.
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
/// The open projects. Each project is found by the image of any of its programs.
#[derive(Clone, Default)]
pub struct Projects(Vec<State>);

impl Projects {
    pub fn get(&self, image: &str) -> Option<&State> {
        self.0.iter().find(|state| state.program(image).is_some())
    }
    pub fn get_mut(&mut self, image: &str) -> Option<&mut State> {
        self.0
            .iter_mut()
            .find(|state| state.program(image).is_some())
    }
    pub fn contains_key(&self, image: &str) -> bool {
        self.get(image).is_some()
    }
    /// Adds the project `state`, replacing any project that holds one of its programs.
    pub fn insert(&mut self, state: State) {
        self.0.retain(|old| {
            !old.programs
                .iter()
                .any(|program| state.program(&program.image).is_some())
        });
        self.0.push(state);
    }

    /// Forgets the whole project holding `image`.
    pub fn remove(&mut self, image: &str) -> Option<State> {
        let index = self
            .0
            .iter()
            .position(|state| state.program(image).is_some())?;
        Some(self.0.remove(index))
    }
    /// Returns the first image and the project of the main window `window`.
    pub fn of_window(&self, window: u64) -> Option<(&String, &State)> {
        self.iter().find(|(_, state)| state.window == window)
    }
    /// Iterates over each project once, with its first image.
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
