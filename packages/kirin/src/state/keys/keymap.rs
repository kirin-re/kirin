//! Effective key bindings.
//!
//! Kirin computes the effective key bindings, which are the defaults with the user's overrides
//! applied.

use kirin_app::keybindings::{self, Binding, Keybindings, Scope};
use zgui::prelude::*;

/// Place where a key was pressed, as the binding scopes check it.
#[derive(Copy, Clone, Debug, Default)]
pub struct Scopes {
    /// If true, the key was pressed in a workspace window (not a dialog) with focus outside text
    /// fields.
    pub workspace: bool,
    /// If true, the key was also pressed inside a program view and outside its toolbar.
    pub program: bool,
}

impl Scopes {
    /// Returns whether a binding in `scope` applies to a key pressed here.
    pub fn allows(self, scope: Scope) -> bool {
        match scope {
            Scope::Global => true,
            Scope::Workspace => self.workspace,
            Scope::Program => self.program,
        }
    }
}

/// Key bindings in effect, which are the defaults with the user's overrides applied.
///
/// Most getters are tracked, so menus and palette update when a binding changes. The
/// [`Self::resolve`] read is not tracked.
#[derive(Copy, Clone)]
pub struct Keymap {
    /// User's overrides as saved in `keybindings.json`.
    pub overrides: RwSignal<Keybindings, LocalStorage>,
    /// Defaults with `overrides` applied. They are computed again when the overrides change.
    effective: Memo<Vec<Binding>>,
}

impl Keymap {
    /// Loads the saved binding table.
    ///
    /// If the file cannot be read, the defaults are used. The second value is then the reason.
    pub fn load() -> (Self, Option<String>) {
        let (overrides, problem) = match Keybindings::load() {
            Ok(overrides) => (overrides, None),
            Err(error) => (Keybindings::default(), Some(error)),
        };
        let overrides = RwSignal::new_local(overrides);
        let effective = Memo::new(move |_| overrides.with(Keybindings::effective));
        (
            Self {
                overrides,
                effective,
            },
            problem,
        )
    }

    /// Returns the command bound to the first of `chords` that has a binding in an allowed scope.
    ///
    /// The read is not tracked, so a key handler does not subscribe to binding changes.
    pub fn resolve(self, chords: &[String], scopes: Scopes) -> Option<String> {
        self.effective.with_untracked(|bindings| {
            chords.iter().find_map(|chord| {
                bindings
                    .iter()
                    .find(|b| &b.key == chord && scopes.allows(b.scope))
                    .map(|b| b.command.clone())
            })
        })
    }

    /// Returns the first key bound to `command` in the spelling of the table.
    pub fn first(self, command: &str) -> Option<String> {
        self.effective.with(|b| {
            b.iter()
                .find(|b| b.command == command)
                .map(|b| b.key.clone())
        })
    }

    /// Returns the first key bound to `command` as display text (e.g. `Ctrl+Shift+P`).
    pub fn label(self, command: &str) -> Option<String> {
        self.first(command).map(|key| keybindings::display(&key))
    }

    /// Applies `change` to the overrides and saves them.
    ///
    /// # Errors
    ///
    /// Returns the error of saving. The overrides remain changed in memory.
    pub fn edit(self, change: impl FnOnce(&mut Keybindings)) -> Result<(), String> {
        self.overrides.update(change);
        self.overrides.with_untracked(Keybindings::save)
    }
}
