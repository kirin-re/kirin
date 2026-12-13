//! Kinds of bound panels and the functions that open them.
//!
//! A kind is described by a [`Kind`]: its title, where new panels open, and closures that create,
//! show, save, and restore the model of one panel. [`register`] turns that description into a panel
//! kind of the dock. Every panel of the kind then gets the parts that all bound panels share: a
//! [`Bound`] that is saved with the panel, the frame that shows the empty states, and the Follow
//! items of the panel menu.
//!
//! The description consists of closures rather than a trait so that kinds can be built at run
//! time, such as one kind for each panel that an extension declares.

use std::rc::Rc;

use crate::state::App;
use crate::state::commands::{CommandState, Invocation};
use crate::state::hub::WindowKey;
use crate::state::panels::{KindSpec, PanelKind, Placement};
use crate::widgets::source_menu::SourceMenuItemsProps;
use kirin_app::context::ProgramContext;
use kirin_app::navigation::{Binding, PanelId};
use serde_json::json;
use zgui::prelude::*;
use zgui::reactive::UnsyncCallback;

use super::binding::Bound;
use super::frame::BoundFrameProps;

/// Description of a kind of bound panel.
///
/// `M` is the model of one panel. It holds the state of the panel that is not part of its binding,
/// and it lives as long as the panel, while the view is built again on every mount.
pub struct Kind<M> {
    pub id: PanelKind,
    /// Returns the title of the tab.
    pub title: Rc<dyn Fn() -> String>,
    pub placement: Placement,
    /// Creates the model of a new panel.
    pub create: Rc<dyn Fn(PanelId, Bound) -> M>,
    /// Builds the content of the panel. The frame shows it only while the panel retains a context.
    pub view: Rc<dyn Fn(M, Bound) -> AnyView>,
    /// Saves and restores the state of the model, or `None` if the session saves only the binding.
    pub state: Option<State<M>>,
}

/// State of the model of a bound panel that the session saves.
pub struct State<M> {
    /// Returns the state of the model in the form in which the session saves it.
    pub save: Rc<dyn Fn(M) -> serde_json::Value>,
    /// Applies the saved state to a new model.
    ///
    /// Returns an error if the saved state cannot be read. The session then shows the panel as one
    /// that could not be restored.
    pub restore: Rc<Restore<M>>,
}

/// Function that applies the saved state of a bound panel to its new model.
pub type Restore<M> = dyn Fn(M, &serde_json::Value) -> Result<(), String>;

impl<M> Clone for State<M> {
    fn clone(&self) -> Self {
        Self {
            save: Rc::clone(&self.save),
            restore: Rc::clone(&self.restore),
        }
    }
}

impl<M> Clone for Kind<M> {
    fn clone(&self) -> Self {
        Self {
            id: self.id,
            title: Rc::clone(&self.title),
            placement: self.placement,
            create: Rc::clone(&self.create),
            view: Rc::clone(&self.view),
            state: self.state.clone(),
        }
    }
}

/// Model of one bound panel, as the panel store keeps it.
#[derive(Clone, Copy)]
pub struct Panel<M: 'static> {
    pub bound: Bound,
    pub model: M,
}

impl<M: Copy + 'static> Kind<M> {
    /// Creates and stores the model of panel `id`, following `binding`.
    fn insert(&self, id: PanelId, binding: Binding) -> Panel<M> {
        let create = Rc::clone(&self.create);
        App::get().panels.insert(id, self.id, move || {
            let bound = Bound::new(binding);
            Panel {
                bound,
                model: create(id, bound),
            }
        })
    }

    /// Returns the model of panel `id`, or `None` if the panel is not of this kind.
    pub fn get(&self, id: PanelId) -> Option<Panel<M>> {
        App::get().panels.get::<Panel<M>>(id)
    }
}

/// Registers `kind` as a panel kind of the dock.
pub fn register<M: Copy + 'static>(kind: Kind<M>) {
    let spec = KindSpec {
        title: {
            let title = Rc::clone(&kind.title);
            Rc::new(move |_| title())
        },
        tooltip: Rc::new(|_| None),
        view: {
            let kind = kind.clone();
            Rc::new(move |id| {
                let Some(panel) = kind.get(id) else {
                    return AnyView::new(());
                };
                let view = Rc::clone(&kind.view);
                AnyView::new(view! {
                    BoundFrame(
                        kind = kind.id,
                        bound = panel.bound,
                        content = Rc::new(move || view(panel.model, panel.bound))
                    )
                })
            })
        },
        menu: {
            let kind = kind.clone();
            Some(Rc::new(move |id| {
                let Some(panel) = kind.get(id) else {
                    return AnyView::new(());
                };
                let bound = panel.bound;
                AnyView::new(view! {
                    SourceMenuItems(
                        state = Signal::derive_local(move || bound.source_state()),
                        on_change = UnsyncCallback::new(move |mode| bound.apply(mode))
                    )
                })
            }))
        },
        save: {
            let kind = kind.clone();
            Rc::new(move |id| {
                let panel = kind.get(id)?;
                Some(json!({
                    "binding": panel.bound.binding.get(),
                    "state": kind.state.as_ref().map(|state| (state.save)(panel.model)),
                }))
            })
        },
        restore: {
            let kind = kind.clone();
            Rc::new(move |id, value| {
                let binding = serde_json::from_value(value["binding"].clone())
                    .map_err(|error| error.to_string())?;
                let panel = kind.insert(id, binding);
                match &kind.state {
                    Some(state) => (state.restore)(panel.model, &value["state"]),
                    None => Ok(()),
                }
            })
        },
        placed: {
            let kind = kind.clone();
            Some(Rc::new(move |id, window| {
                if let Some(panel) = kind.get(id) {
                    panel.bound.window.set(Some(window));
                }
            }))
        },
        placement: kind.placement,
    };
    App::get().panels.register_kind(kind.id, spec);
}

/// Adds a new panel of `kind` to main window `window` that follows its active program view.
pub fn add<M: Copy + 'static>(kind: &Kind<M>, window: WindowKey) -> PanelId {
    let id = kirin_app::identity::allocate();
    let panel = kind.insert(id, Binding::FollowActive);
    panel.bound.window.set(Some(window));
    crate::workspace::shell::add_panel(window, id);
    crate::workspace::shell::show_panel(id);
    id
}

/// Shows the panel of `kind` of main window `window` with `binding` and returns its model.
///
/// If the window has no panel of `kind`, one opens where the placement of the kind puts it.
pub fn reveal<M: Copy + 'static>(kind: &Kind<M>, window: WindowKey, binding: Binding) -> Panel<M> {
    let id = crate::workspace::shell::show_or_open(window, kind.id, || {
        let id = kirin_app::identity::allocate();
        let panel = kind.insert(id, binding.clone());
        panel.bound.window.set(Some(window));
        id
    });
    let panel = kind
        .get(id)
        .expect("the panel of a bound kind has a model of that kind");
    panel.bound.binding.set(binding);
    panel
}

/// Shows the panel of `kind` that follows the program view of `context`, and returns its model.
///
/// The panel follows the active view if the view of `context` is the active one, so that it keeps
/// following when the user switches views. Returns `None` if the view has closed.
pub fn show_for<M: Copy + 'static>(kind: &Kind<M>, context: &ProgramContext) -> Option<Panel<M>> {
    let app = App::get();
    let window = app.hub.window_of(context.source)?;
    let binding = if app.hub.active_panel(window) == Some(context.source) {
        Binding::FollowActive
    } else {
        Binding::FollowView(context.source)
    };
    Some(reveal(kind, window, binding))
}

/// Returns the state of a command that opens a bound panel on the active program view.
///
/// The command is disabled while the window has no program view open.
pub fn needs_program(invocation: &Invocation) -> CommandState {
    let app = App::get();
    let open = app.hub.sources.with(|s| {
        s.last_active
            .get(&invocation.window)
            .is_some_and(|source| app.hub.contexts.with(|c| c.contains_key(source)))
    });
    if open {
        CommandState::READY
    } else {
        CommandState::disabled(tr!("open-program-first"))
    }
}
