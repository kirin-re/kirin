//! Open projects: their knowledge, the file they are saved to, and whether they have unsaved
//! changes.

use kirin_app::knowledge::Knowledge;
use std::{collections::BTreeMap, path::PathBuf, sync::Arc};

/// Open project, with its knowledge, its file and whether it changed.
///
/// A project holds one or more programs, such as the members of a static library or files added
/// to it, and belongs to one main window.
#[derive(Clone, Default)]
pub struct State {
    /// The main window showing it ([`crate::state::hub::WindowKey`]).
    pub window: u64,
    /// Its programs' images, in the order they were added.
    pub images: Vec<String>,
    /// Path each program's bytes are read from, keyed by image.
    pub sources: BTreeMap<String, PathBuf>,
    /// Member selector of each program that comes from a static library, keyed by image.
    pub members: BTreeMap<String, String>,
    /// Display name of each program, keyed by image.
    pub names: BTreeMap<String, String>,
    /// Analysis options of each analyzed program, keyed by image.
    ///
    /// Programs that were loaded but never analyzed have no entry.
    pub analyses: BTreeMap<String, kirin_core::analysis::AnalysisOptions>,
    /// Programs labelled by hand, which do not ask to be analyzed.
    pub manual: std::collections::BTreeSet<String>,
    pub document: Option<Arc<Knowledge>>,
    pub busy: bool,
    pub error: Option<String>,
    /// The project file. `None` until an untitled project is saved for the first time.
    pub file: Option<PathBuf>,
    /// The revision last saved or opened.
    pub saved: u64,
    /// The program's name, for prompts and suggested file names.
    pub name: String,
    /// The binary it was imported from, for the Save As dialog.
    pub source: Option<PathBuf>,
}
impl State {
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
/// The open projects, found by any of their programs' images.
#[derive(Clone, Default)]
pub struct Projects(Vec<State>);
impl Projects {
    pub fn get(&self, image: &str) -> Option<&State> {
        self.0
            .iter()
            .find(|state| state.images.iter().any(|i| i == image))
    }
    pub fn get_mut(&mut self, image: &str) -> Option<&mut State> {
        self.0
            .iter_mut()
            .find(|state| state.images.iter().any(|i| i == image))
    }
    pub fn contains_key(&self, image: &str) -> bool {
        self.get(image).is_some()
    }
    /// Adds a project for `image` and the other images of `state`.
    ///
    /// Replaces any project that holds one of those images.
    pub fn insert(&mut self, image: String, mut state: State) {
        if !state.images.contains(&image) {
            state.images.insert(0, image);
        }
        self.0
            .retain(|old| !old.images.iter().any(|i| state.images.contains(i)));
        self.0.push(state);
    }
    /// Forgets the whole project holding `image`.
    pub fn remove(&mut self, image: &str) -> Option<State> {
        let index = self
            .0
            .iter()
            .position(|state| state.images.iter().any(|i| i == image))?;
        Some(self.0.remove(index))
    }
    /// Returns the project holding `image`, creating an empty project if there is no such project.
    pub fn get_or_default(&mut self, image: &str) -> &mut State {
        if !self.contains_key(image) {
            self.insert(image.into(), State::default());
        }
        self.get_mut(image).unwrap()
    }
    /// Returns the first image and the project of main window `window`.
    pub fn of_window(&self, window: u64) -> Option<(&String, &State)> {
        self.iter().find(|(_, state)| state.window == window)
    }
    /// Iterates over each project once, with its first image.
    pub fn iter(&self) -> impl Iterator<Item = (&String, &State)> {
        self.0
            .iter()
            .filter_map(|state| Some((state.images.first()?, state)))
    }
    /// Iterates over the images of all open programs.
    pub fn keys(&self) -> impl Iterator<Item = &String> {
        self.0.iter().flat_map(|state| &state.images)
    }
    pub fn values(&self) -> impl Iterator<Item = &State> {
        self.0.iter()
    }
}
