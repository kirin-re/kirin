//! Command handler registry.
//!
//! Kirin keeps a registry of command handlers.
//!
//! Each entry pairs a command from `kirin_app::commands` with the handler that runs it. Menus, the
//! palette, key bindings, and toolbar buttons find a command here by its ID (`kirin.save`, for
//! example) and run it through `crate::workspace::dispatch`.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::rc::Rc;

use kirin_app::commands::Command;
use zgui::prelude::*;

use crate::state::hub::WindowKey;

/// Place where a command was requested.
#[derive(Clone)]
pub struct Invocation {
    /// Main window on which the command acts, with its project and program views.
    pub window: WindowKey,
    /// Window in which the command was requested. It can be a detached window of `window`.
    ///
    /// Dialogs open over this window, and Fullscreen acts on it.
    pub here: Option<WindowHandle>,
}

/// Availability and toggle state of a command as menus show them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandState {
    /// Availability of the command. If it cannot run, the `Err` is the reason, which menus show
    /// beside the greyed-out item.
    pub enabled: Result<(), String>,
    /// Whether a toggle command (e.g. Graph view or Fullscreen) is on. It is `None` for
    /// commands that are not toggles.
    pub checked: Option<bool>,
}

impl CommandState {
    /// State of a command that can run and is not a toggle.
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

    /// Returns the state of a command that is not a toggle, with `enabled` as its availability.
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

/// Registered command with the handler that runs it.
#[derive(Clone)]
struct Entry {
    command: Command,
    run: Run,
    /// State of the command, or `None` if it has no conditions beyond its requirements.
    state: Option<State>,
}

/// Registry of command handlers. It is shared through [`App`](crate::state::App).
#[derive(Copy, Clone)]
pub struct Commands {
    entries: StoredValue<BTreeMap<Cow<'static, str>, Entry>, LocalStorage>,
    /// Commands run from the palette in this session. The most recent comes first.
    pub recent: RwSignal<Vec<String>, LocalStorage>,
}

impl Commands {
    pub fn new() -> Self {
        Self {
            entries: StoredValue::new_local(BTreeMap::new()),
            recent: RwSignal::new_local(Vec::new()),
        }
    }

    /// Registers the handler that runs `command`. The command has no conditions beyond its
    /// requirements.
    pub fn register(self, command: &Command, run: impl Fn(&Invocation) + 'static) {
        self.insert(command, Rc::new(run), None);
    }

    /// Registers `command` with a closure that reports whether it can run and whether it is
    /// checked.
    ///
    /// The state closure may read signals, because menus read it inside tracked closures. It runs
    /// only once the requirements of the command hold.
    pub fn register_with_state(
        self,
        command: &Command,
        run: impl Fn(&Invocation) + 'static,
        state: impl Fn(&Invocation) -> CommandState + 'static,
    ) {
        self.insert(command, Rc::new(run), Some(Rc::new(state)));
    }

    // Panics if the command is already registered, since a second handler would silently replace
    // the first.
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

    /// Returns the registered command with ID `id`, or `None` if there is none.
    pub fn command(self, id: &str) -> Option<Command> {
        self.entry(id).map(|entry| entry.command)
    }

    /// Returns every registered command, ordered by ID.
    pub fn all(self) -> Vec<Command> {
        self.entries
            .with_value(|e| e.values().map(|entry| entry.command.clone()).collect())
    }

    /// Returns the state that the handler of `id` reports for running it for `invocation`.
    ///
    /// The requirements of the command are checked in `crate::workspace::availability`, not here.
    /// Reading this inside a reactive scope subscribes to changes, so open menus update.
    ///
    /// Returns a disabled state for an unknown `id`.
    pub fn state(self, id: &str, invocation: &Invocation) -> CommandState {
        match self.entry(id) {
            Some(Entry {
                state: Some(state), ..
            }) => state(invocation),
            Some(_) => CommandState::READY,
            None => CommandState::disabled("Not available here"),
        }
    }

    /// Calls the handler of `id` for `invocation` without checking whether it can run.
    ///
    /// Callers use `crate::workspace::dispatch::run`, which checks first.
    pub fn call(self, id: &str, invocation: &Invocation) {
        // The handler runs once, so its reads must not subscribe to later changes.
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
