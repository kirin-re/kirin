//! Registry of command handlers.
//!
//! Each entry pairs a command from `kirin_app::commands` (or an extension) with its [`Owner`] and
//! the handler that runs it. Menus, the palette, key bindings, and toolbar buttons find a command
//! here by its ID (`kirin.save`, for example) and run it through `crate::workspace::commands::dispatch`.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::rc::Rc;

use kirin_app::commands::Command;
use kirin_app::extensions::{InvocationSource, Subject};
use zgui::prelude::*;

use crate::state::hub::WindowKey;
use crate::state::owner::Owner;

/// Place and subject where a command was requested (RFC 0002, RFC 0008).
#[derive(Clone)]
pub struct Invocation {
    /// Main window targeted by the command, along with its project and program views.
    pub window: WindowKey,
    /// Window where the command was requested. May be a detached window belonging to `window`.
    ///
    /// Dialogs open over this window, and Fullscreen acts on it.
    pub here: Option<WindowHandle>,
    /// Explicit subject that the command acts on (for example, a right-clicked address or
    /// decompiler token). `None` means the command acts on the active program view's cursor or
    /// selection.
    pub subject: Option<Subject>,
    /// UI surface from which the command was invoked.
    pub source: InvocationSource,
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

/// Registered command with its owner and the handler that runs it.
#[derive(Clone)]
struct Entry {
    owner: Owner,
    command: Command,
    run: Run,
    /// State of the command, or `None` if it has no conditions beyond its requirements.
    state: Option<State>,
}

/// Registry of command handlers. It is shared through [`App`](crate::state::App).
#[derive(Copy, Clone)]
pub struct Commands {
    entries: StoredValue<BTreeMap<Cow<'static, str>, Entry>, LocalStorage>,
    /// Monotonic counter bumped whenever entries are added or removed so the palette and menus
    /// react to extension loads, reloads, and disables.
    version: RwSignal<u64, LocalStorage>,
    /// Commands run from the palette in this session. The most recent comes first.
    pub recent: RwSignal<Vec<String>, LocalStorage>,
}

impl Commands {
    pub fn new() -> Self {
        Self {
            entries: StoredValue::new_local(BTreeMap::new()),
            version: RwSignal::new_local(0),
            recent: RwSignal::new_local(Vec::new()),
        }
    }

    /// Registers a Kirin built-in handler that runs `command`. The command has no conditions
    /// beyond its requirements.
    pub fn register(self, command: &Command, run: impl Fn(&Invocation) + 'static) {
        self.insert(Owner::Kirin, command, Rc::new(run), None);
    }

    /// Registers a Kirin built-in `command` with a closure that reports whether it can run and
    /// whether it is checked.
    ///
    /// The state closure may read signals, because menus read it inside tracked closures. It runs
    /// only once the requirements of the command hold.
    pub fn register_with_state(
        self,
        command: &Command,
        run: impl Fn(&Invocation) + 'static,
        state: impl Fn(&Invocation) -> CommandState + 'static,
    ) {
        self.insert(Owner::Kirin, command, Rc::new(run), Some(Rc::new(state)));
    }

    /// Registers `command` under `owner` (typically [`Owner::Extension`]) with a handler and
    /// state closure.
    pub fn register_owned(
        self,
        owner: Owner,
        command: &Command,
        run: impl Fn(&Invocation) + 'static,
        state: impl Fn(&Invocation) -> CommandState + 'static,
    ) {
        self.insert(owner, command, Rc::new(run), Some(Rc::new(state)));
    }

    /// Removes every command registered under `owner` (RFC 0002, RFC 0010).
    ///
    /// Returns the number of commands removed.
    pub fn remove_owner(self, owner: &Owner) -> usize {
        let mut removed = 0;
        self.entries.update_value(|entries| {
            let before = entries.len();
            entries.retain(|_, entry| &entry.owner != owner);
            removed = before - entries.len();
        });
        if removed > 0 {
            self.version.update(|v| *v = v.wrapping_add(1));
        }
        removed
    }

    // Panics if a Kirin built-in command is registered twice. Extension commands replace any stale
    // entry of the same owner.
    fn insert(self, owner: Owner, command: &Command, run: Run, state: Option<State>) {
        self.entries.update_value(|entries| {
            let entry = Entry {
                owner: owner.clone(),
                command: command.clone(),
                run,
                state,
            };
            let replaced = entries.insert(command.id.clone(), entry);
            if owner == Owner::Kirin {
                assert!(replaced.is_none(), "{} is registered twice", command.id);
            }
        });
        self.version.update(|v| *v = v.wrapping_add(1));
    }

    fn entry(self, id: &str) -> Option<Entry> {
        let _ = self.version.get();
        self.entries
            .try_with_value(|e| e.get(id).cloned())
            .flatten()
    }

    /// Returns the registered command with ID `id`, or `None` if there is none.
    pub fn command(self, id: &str) -> Option<Command> {
        self.entry(id).map(|entry| entry.command)
    }

    /// Returns every registered command, ordered by ID.
    ///
    /// Subscribes to registry updates when called inside a reactive scope.
    pub fn all(self) -> Vec<Command> {
        let _ = self.version.get();
        self.entries
            .with_value(|e| e.values().map(|entry| entry.command.clone()).collect())
    }

    /// Returns the command state reported by `id`'s handler for `invocation`.
    ///
    /// The requirements of the command are checked in `crate::workspace::commands::availability`, not here.
    /// Reading this inside a reactive scope subscribes to changes, so open menus update.
    ///
    /// Returns a disabled state for an unknown `id`.
    pub fn state(self, id: &str, invocation: &Invocation) -> CommandState {
        match self.entry(id) {
            Some(Entry {
                state: Some(state), ..
            }) => state(invocation),
            Some(_) => CommandState::READY,
            None => CommandState::disabled(tr!("workspace-unknown-command", id = id)),
        }
    }

    /// Calls the handler of `id` for `invocation` without checking whether it can run.
    ///
    /// Callers use `crate::workspace::commands::dispatch::run`, which checks first.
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
