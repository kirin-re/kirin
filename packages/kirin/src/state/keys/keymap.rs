//! The effective key bindings: the defaults with the user's overrides applied.

use kirin_app::keybindings::{self, Binding, Keybindings, Scope};
use zgui::prelude::*;

/// Where a key was pressed, as the binding scopes ask about it.
#[derive(Copy, Clone, Debug, Default)]
pub struct Scopes {
    /// A workspace window (not a dialog), with focus outside text fields.
    pub workspace: bool,
    /// Additionally inside a program view, outside its toolbar.
    pub program: bool,
}

impl Scopes {
    pub fn allows(self, scope: Scope) -> bool {
        match scope {
            Scope::Global => true,
            Scope::Workspace => self.workspace,
            Scope::Program => self.program,
        }
    }
}

/// The effective key bindings.
///
/// Its getters are tracked, so menus and the palette update when a binding changes.
#[derive(Copy, Clone)]
pub struct Keymap {
    /// The user's overrides, as saved in `keybindings.json`.
    pub overrides: RwSignal<Keybindings, LocalStorage>,
    effective: Memo<Vec<Binding>>,
}

impl Keymap {
    /// Loads the saved binding table.
    ///
    /// A file that cannot be read leaves the defaults, and the second value says why.
    pub fn load() -> (Self, Option<String>) {
        let (overrides, problem) = match keybindings::load() {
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

    /// Returns the command bound to the first of `chords` with a binding in an allowed scope.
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

    /// Returns the first key bound to `command` in the table's spelling.
    pub fn first(self, command: &str) -> Option<String> {
        self.effective.with(|b| {
            b.iter()
                .find(|b| b.command == command)
                .map(|b| b.key.clone())
        })
    }

    /// Returns the first key bound to `command` as display text, such as `Ctrl+Shift+P`.
    pub fn label(self, command: &str) -> Option<String> {
        self.first(command).map(|key| keybindings::display(&key))
    }

    /// Returns every effective binding.
    pub fn bindings(self) -> Vec<Binding> {
        self.effective.get()
    }

    /// Changes the overrides and saves them.
    pub fn edit(self, change: impl FnOnce(&mut Keybindings)) -> Result<(), String> {
        self.overrides.update(change);
        self.overrides.with_untracked(keybindings::save)
    }
}
