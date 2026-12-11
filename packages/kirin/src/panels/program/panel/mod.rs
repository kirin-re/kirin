//! Registers the `program` panel kind and gives other modules a way to reach program views.
//!
//! This module tells the dock how to title, show and save program views. Other modules use
//! [`exists`], [`source`], [`navigate`] and [`select`] to work with a view.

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
use zgui::prelude::*;

pub use self::view::ProgramPanelProps;
use crate::panels::program::Boxed;
use crate::panels::program::model::ProgramModel;

/// The kind program views are saved under.
pub const KIND: &str = "program";

/// Registers the program view kind and its commands.
///
/// `main` calls it once at startup.
pub fn register(app: App) {
    app.panels.register_kind(
        KIND,
        KindSpec {
            title: Rc::new(move |id| title(app, id).0),
            tooltip: Rc::new(move |id| title(app, id).1),
            view: Rc::new(move |id| match app.panels.get::<ProgramModel>(id) {
                Some(model) => view! { ProgramPanel(model = model) }.boxed(),
                None => ().boxed(),
            }),
            menu: None,
            save: Rc::new(move |id| session::save(app, id)),
            restore: Rc::new(move |id, value| session::restore(app, id, value)),
            placed: Some(Rc::new(move |id, window| placed(app, id, window))),
        },
    );
    commands::register(app);
}

/// Returns the model of program view `id`.
pub fn model(app: App, id: PanelId) -> Option<ProgramModel> {
    app.panels.get::<ProgramModel>(id)
}

/// Creates the model of program view `id` to show `view`, under the panel's own reactive owner.
pub fn create(
    app: App,
    id: PanelId,
    view: ProgramView,
    notes: Vec<String>,
    source: Option<PathBuf>,
) -> ProgramModel {
    app.panels.insert(id, KIND, move || {
        ProgramModel::new(app, id, view, notes, source)
    })
}

/// Opens another view of the program that view `source` shows. View ▸ Program view uses this.
///
/// The new view shows the same program, notes and file and starts at the same place, but with an
/// empty history.
pub fn duplicate(app: App, window: WindowKey, source: PanelId) -> Option<PanelId> {
    let model = model(app, source)?;
    let mut view = model.view.get_untracked();
    view.navigation = model.snapshot();
    let notes = model.notes.with_untracked(|n| n.list().to_vec());
    let id = identity::allocate();
    create(app, id, view, notes, model.source.get_untracked());
    crate::workspace::shell::add_panel(window, id);
    Some(id)
}

/// Handles the dock placing or moving view `id` in main window `window`.
fn placed(app: App, id: PanelId, window: WindowKey) {
    if let Some(model) = model(app, id) {
        model.window.set(Some(window));
        model.publish(false);
    }
}

/// Returns the tab's text and its tooltip.
///
/// The tooltip names the project when the tab shows one of its several files.
fn title(app: App, id: PanelId) -> (String, Option<String>) {
    let Some(model) = model(app, id) else {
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

/// Returns true if `panel` is a live program view.
pub fn exists(app: App, panel: PanelId) -> bool {
    model(app, panel).is_some()
}

/// Returns the file the engine reads for the program of view `panel`, once known.
///
/// For an archive member this is the archive.
pub fn source(app: App, panel: PanelId) -> Option<PathBuf> {
    model(app, panel)?.source.get_untracked()
}

/// Moves view `panel` to `address` and records the move in its history.
pub fn navigate(app: App, panel: PanelId, address: u64) {
    if let Some(model) = model(app, panel) {
        model.navigate(address);
    }
}

/// Replaces the selection of view `panel`, which may hold disjoint ranges, keeping its history.
pub fn select(app: App, panel: PanelId, selection: kirin_core::Selection) {
    if let Some(model) = model(app, panel) {
        model.sync_selection(selection);
    }
}
