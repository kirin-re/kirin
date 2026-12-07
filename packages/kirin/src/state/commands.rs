//! The command registry.
//!
//! Menus, the palette, key bindings and toolbar buttons all run commands through it by string id,
//! such as `kirin.save`. Titles, menu placement and default keys are defined in `kirin_app`, and
//! each screen module registers handlers for the commands it implements.

use std::collections::HashMap;
use std::rc::Rc;

use zgui::prelude::*;

use crate::state::hub::WindowKey;

/// Commands that also run from windows without a workspace, such as Preferences and forms.
///
/// They run for the main window that was focused last.
pub const APPLICATION: &[&str] = &[
    "kirin.new-window",
    "kirin.open-project",
    "kirin.import",
    "kirin.import-raw",
    "kirin.preferences",
    "kirin.quit",
    "kirin.about",
    "kirin.shortcuts",
    "kirin.show-logs",
];

/// Where a command was asked for.
#[derive(Clone)]
pub struct Invocation {
    /// The main window it acts on: its project, its program views.
    pub window: WindowKey,
    /// Window the command was asked in, which may be a detached window of `window`.
    ///
    /// Dialogs open over it and Fullscreen acts on it.
    pub here: Option<WindowHandle>,
}

/// Availability of a command now, and its checked state for toggles.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandState {
    /// `Ok` if the command can run. Otherwise holds the reason it can't, which menus show beside
    /// the greyed-out item.
    pub enabled: Result<(), String>,
    /// Whether a toggle command, such as Graph view or Fullscreen, is on. `None` for commands that
    /// are not toggles.
    pub checked: Option<bool>,
}

impl CommandState {
    pub const READY: Self = Self {
        enabled: Ok(()),
        checked: None,
    };

    pub fn disabled(reason: impl Into<String>) -> Self {
        Self {
            enabled: Err(reason.into()),
            checked: None,
        }
    }

    pub fn from_result(enabled: Result<(), String>) -> Self {
        Self {
            enabled,
            checked: None,
        }
    }

    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = Some(checked);
        self
    }
}

type Run = Rc<dyn Fn(&Invocation)>;
type State = Rc<dyn Fn(&Invocation) -> CommandState>;

#[derive(Clone)]
struct Handler {
    run: Run,
    state: Option<State>,
}

#[derive(Copy, Clone)]
pub struct Commands {
    handlers: StoredValue<HashMap<&'static str, Handler>, LocalStorage>,
    /// Commands run from the palette this session, most recent first.
    pub recent: RwSignal<Vec<String>, LocalStorage>,
}

impl Commands {
    pub fn new() -> Self {
        Self {
            handlers: StoredValue::new_local(HashMap::new()),
            recent: RwSignal::new_local(Vec::new()),
        }
    }

    /// Registers what running `id` does. Always available.
    pub fn register(self, id: &'static str, run: impl Fn(&Invocation) + 'static) {
        self.insert(id, Rc::new(run), None);
    }

    /// Registers `id` with a closure that reports whether it can run and whether it is checked.
    ///
    /// The state closure may read signals, because menus read it inside tracked closures.
    pub fn register_with_state(
        self,
        id: &'static str,
        run: impl Fn(&Invocation) + 'static,
        state: impl Fn(&Invocation) -> CommandState + 'static,
    ) {
        self.insert(id, Rc::new(run), Some(Rc::new(state)));
    }

    fn insert(self, id: &'static str, run: Run, state: Option<State>) {
        self.handlers.update_value(|h| {
            h.insert(id, Handler { run, state });
        });
    }

    fn handler(self, id: &str) -> Option<Handler> {
        self.handlers
            .try_with_value(|h| h.get(id).cloned())
            .flatten()
    }

    /// Returns true if a handler is registered for `id`.
    pub fn exists(self, id: &str) -> bool {
        self.handler(id).is_some()
    }

    /// Returns whether `id` can run for `invocation` and, for toggles, whether it is on.
    ///
    /// Reading this inside a reactive scope subscribes to changes, so menus update while open.
    pub fn state(self, id: &str, invocation: &Invocation) -> CommandState {
        match self.handler(id) {
            Some(Handler {
                state: Some(state), ..
            }) => state(invocation),
            Some(_) => CommandState::READY,
            None => CommandState::disabled("Not available here"),
        }
    }

    /// Runs `id` for `invocation`.
    ///
    /// Safe to call from listeners and tasks, but not from tracked closures.
    ///
    /// # Errors
    ///
    /// Returns why the command cannot run now, for the caller to show.
    pub fn run(self, id: &str, invocation: &Invocation) -> Result<(), String> {
        // A command reads state as a snapshot: it runs once, now, not when that state changes.
        let _zone = zgui::reactive::enter_non_reactive_zone();
        let handler = self
            .handler(id)
            .ok_or_else(|| format!("Unknown command {id}"))?;
        if let Some(state) = &handler.state {
            state(invocation).enabled?;
        }
        (handler.run)(invocation);
        Ok(())
    }
}

impl Default for Commands {
    fn default() -> Self {
        Self::new()
    }
}
