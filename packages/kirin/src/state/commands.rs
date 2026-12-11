//! The command registry.
//!
//! Each entry pairs a command, as `kirin_app::commands` describes it, with the handler that runs
//! it. Menus, the palette, key bindings and toolbar buttons look commands up here by ID, such as
//! `kirin.save`, and run them through `crate::workspace::dispatch`.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::rc::Rc;

use kirin_app::commands::Command;
use zgui::prelude::*;

use crate::state::hub::WindowKey;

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
struct Entry {
    command: Command,
    run: Run,
    state: Option<State>,
}

#[derive(Copy, Clone)]
pub struct Commands {
    entries: StoredValue<BTreeMap<Cow<'static, str>, Entry>, LocalStorage>,
    /// Commands run from the palette this session, most recent first.
    pub recent: RwSignal<Vec<String>, LocalStorage>,
}

impl Commands {
    pub fn new() -> Self {
        Self {
            entries: StoredValue::new_local(BTreeMap::new()),
            recent: RwSignal::new_local(Vec::new()),
        }
    }

    /// Registers `command` with what running it does. It has no conditions beyond its
    /// requirements.
    pub fn register(self, command: &Command, run: impl Fn(&Invocation) + 'static) {
        self.insert(command, Rc::new(run), None);
    }

    /// Registers `command` with a closure that reports whether it can run and whether it is
    /// checked.
    ///
    /// The state closure may read signals, because menus read it inside tracked closures. It is
    /// asked only once the requirements of the command hold.
    pub fn register_with_state(
        self,
        command: &Command,
        run: impl Fn(&Invocation) + 'static,
        state: impl Fn(&Invocation) -> CommandState + 'static,
    ) {
        self.insert(command, Rc::new(run), Some(Rc::new(state)));
    }

    // Panics if the command is already registered, because the second handler would silently
    // replace the first.
    fn insert(self, command: &Command, run: Run, state: Option<State>) {
        self.entries.update_value(|entries| {
            let entry = Entry {
                command: command.clone(),
                run,
                state,
            };
            let replaced = entries.insert(command.id.clone(), entry);
            assert!(replaced.is_none(), "{} is registered twice", command.id);
        });
    }

    fn entry(self, id: &str) -> Option<Entry> {
        self.entries
            .try_with_value(|e| e.get(id).cloned())
            .flatten()
    }

    /// Returns the registered command with ID `id`.
    pub fn command(self, id: &str) -> Option<Command> {
        self.entry(id).map(|entry| entry.command)
    }

    /// Returns every registered command, ordered by ID.
    pub fn all(self) -> Vec<Command> {
        self.entries
            .with_value(|e| e.values().map(|entry| entry.command.clone()).collect())
    }

    /// Returns what the handler of `id` reports about running it for `invocation`.
    ///
    /// The requirements of the command are not checked here, but in
    /// `crate::workspace::availability`. Reading this inside a reactive scope subscribes to
    /// changes, so menus update while open.
    pub fn state(self, id: &str, invocation: &Invocation) -> CommandState {
        match self.entry(id) {
            Some(Entry {
                state: Some(state), ..
            }) => state(invocation),
            Some(_) => CommandState::READY,
            None => CommandState::disabled("Not available here"),
        }
    }

    /// Calls the handler of `id` for `invocation`, without checking whether it can run.
    ///
    /// `crate::workspace::dispatch::run` checks first and is what callers use.
    pub fn call(self, id: &str, invocation: &Invocation) {
        // A command reads state as a snapshot: it runs once, now, not when that state changes.
        let _zone = zgui::reactive::enter_non_reactive_zone();
        if let Some(entry) = self.entry(id) {
            (entry.run)(invocation);
        }
    }
}

impl Default for Commands {
    fn default() -> Self {
        Self::new()
    }
}
