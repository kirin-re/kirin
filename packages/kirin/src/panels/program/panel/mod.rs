//! Registration of the `program` panel kind.
//!
//! Other modules interact with program views through the functions here.
//!
//! The dock uses the kind to title, show, save, and restore each view. Other modules use [`model`],
//! [`source`], [`navigate`], and [`select`] to work with a view.

mod commands;
mod keys;
mod session;
mod toolbar;
mod view;

use std::path::PathBuf;
use std::rc::Rc;

use crate::state::App;
use crate::state::hub::WindowKey;
use crate::state::panels::KindSpec;
use kirin_app::identity;
use kirin_app::navigation::PanelId;
use kirin_app::program_view::ProgramView;
use kirin_core::note::Note;
use zgui::prelude::*;

pub use self::view::ProgramPanelProps;
use crate::panels::program::Boxed;
use crate::panels::program::model::ProgramModel;

/// Panel kind used to save program views.
pub const KIND: &str = "program";

/// Registers the program view kind and its commands.
///
/// `main` calls this once at startup.
pub fn register() {
    let app = App::get();
    app.panels.register_kind(
        KIND,
        KindSpec {
            title: Rc::new(move |id| title(id).0),
            tooltip: Rc::new(move |id| title(id).1),
            view: Rc::new(move |id| match app.panels.get::<ProgramModel>(id) {
                Some(model) => view! { ProgramPanel(model = model) }.boxed(),
                None => ().boxed(),
            }),
            menu: None,
            save: Rc::new(move |id| session::save(id)),
            restore: Rc::new(move |id, value| session::restore(id, value)),
            placement: crate::state::panels::Placement::Docked,
            requires_open_project: false,
            placed: Some(Rc::new(move |id, window| placed(id, window))),
        },
    );
    commands::register();
}

/// Returns the model for program view `id`, or `None` if no such view exists.
pub fn model(id: PanelId) -> Option<ProgramModel> {
    let app = App::get();
    app.panels.get::<ProgramModel>(id)
}

/// Creates the model for program view `id` showing `view` under the panel's reactive owner.
pub fn create(
    id: PanelId,
    view: ProgramView,
    notes: Vec<Note>,
    source: Option<PathBuf>,
) -> ProgramModel {
    let app = App::get();
    app.panels
        .insert(id, KIND, move || ProgramModel::new(id, view, notes, source))
}

/// Opens another view of `source`'s program (implements View ▸ Program view).
///
/// Shares the same program, notes, and file, starting at `source`'s location with an empty
/// history.
pub fn duplicate(window: WindowKey, source: PanelId) -> Option<PanelId> {
    let model = model(source)?;
    let mut view = model.view.get_untracked();
    view.navigation = model.snapshot();
    let notes = model.notes.with_untracked(|n| n.list().to_vec());
    let id = identity::allocate();
    create(id, view, notes, model.source.get_untracked());
    crate::workspace::dock::shell::add_panel(window, id);
    Some(id)
}

/// Adds another view of `source`'s program into `target`'s tab group in `frame`.
pub fn duplicate_in(
    frame: crate::workspace::frame::Frame,
    target: PanelId,
    source: PanelId,
) -> Option<PanelId> {
    let model = model(source)?;
    let mut view = model.view.get_untracked();
    view.navigation = model.snapshot();
    let notes = model.notes.with_untracked(|n| n.list().to_vec());
    let id = identity::allocate();
    create(id, view, notes, model.source.get_untracked());
    crate::workspace::dock::shell::add_panel_in(frame, id, target);
    Some(id)
}

/// Records `window` as view `id`'s main window when the dock places or moves it.
fn placed(id: PanelId, window: WindowKey) {
    if let Some(model) = model(id) {
        model.window.set(Some(window));
        model.publish(false);
    }
}

/// Returns the tab text and tooltip.
///
/// When the project contains multiple programs, uses the program's name as the tab text and the
/// project title followed by that name as the tooltip.
fn title(id: PanelId) -> (String, Option<String>) {
    let app = App::get();
    let Some(model) = model(id) else {
        return (String::new(), None);
    };
    let (image, name) = model.program.with(|p| (p.image.clone(), p.name.clone()));
    app.hub
        .projects
        .with(|projects| match projects.get(&image) {
            None => (name, None),
            Some(project) if project.programs.len() > 1 => {
                let member = project
                    .program(&image)
                    .map_or(name, |program| program.name.clone());
                let tooltip = format!("{} › {member}", project.title());
                (member, Some(tooltip))
            }
            Some(project) => (project.title(), None),
        })
}

/// Returns the source file for view `panel`'s program, or `None` if unknown.
///
/// For an archive member, the file is the archive.
pub fn source(panel: PanelId) -> Option<PathBuf> {
    model(panel)?.source.get_untracked()
}

/// Moves view `panel` to `address` and records the move in its history.
pub fn navigate(panel: PanelId, address: u64) {
    if let Some(model) = model(panel) {
        model.navigate(address);
    }
}

/// Replaces view `panel`'s selection (which may contain disjoint ranges) without changing history.
pub fn select(panel: PanelId, selection: kirin_core::Selection) {
    if let Some(model) = model(panel) {
        model.sync_selection(selection);
    }
}
