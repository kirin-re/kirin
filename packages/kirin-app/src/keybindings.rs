//! Keyboard shortcuts of commands.
//!
//! This module contains the built-in shortcuts of commands, user overrides of those shortcuts, and
//! the effective binding table. The keymap, the menus, the command palette, and the shortcut sheet
//! all read that table.
//!
//! Overrides are saved in `keybindings.json`, beside `preferences.json`. A command without an
//! override uses its defaults.
//!
//! Keys are written as chords (e.g. `ctrl-shift-p`, `alt-left`, or `*`). Normalization
//! gives each key a single spelling. `secondary` stands for the platform command key, which is Cmd
//! on macOS and Ctrl elsewhere. The defaults use `secondary` wherever macOS uses Cmd, and
//! normalization replaces it with the platform key.
//!
//! Keys of the program listing that are not commands (cursor motion, zoom, and copy) cannot be
//! rebound. [`crate::commands::listing_keys`] lists them.

use crate::commands::{self, Command};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::PathBuf};

//
// MARK: Defaults
//

/// Focus area where a binding applies.
///
/// Hosts translate each scope into their own focus contexts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Scope {
    /// Anywhere in the application, text fields included.
    Global,

    /// Anywhere in the workspace except text fields and dialogs.
    Workspace,

    /// In a program view, outside text fields and its toolbar.
    Program,
}

/// Built-in bindings as `(command, key, scope)` tuples.
///
/// A command may have several bindings.
pub static DEFAULTS: &[(&Command, &str, Scope)] = &[
    (&commands::NEW_WINDOW, "secondary-shift-n", Scope::Global),
    (&commands::CLOSE_WINDOW, "secondary-shift-w", Scope::Global),
    (&commands::OPEN_PROJECT, "secondary-o", Scope::Global),
    (&commands::IMPORT, "secondary-i", Scope::Global),
    (&commands::SAVE, "secondary-s", Scope::Global),
    (&commands::SAVE_AS, "secondary-shift-s", Scope::Global),
    (&commands::PREFERENCES, "secondary-,", Scope::Global),
    (&commands::QUIT, "secondary-q", Scope::Global),
    (&commands::COMMANDS, "secondary-shift-p", Scope::Global),
    (&commands::TERMINAL, "ctrl-`", Scope::Global),
    (&commands::TOGGLE_FULLSCREEN, "f11", Scope::Global),
    (&commands::FIND, "secondary-p", Scope::Global),
    (&commands::NEXT_TAB, "ctrl-tab", Scope::Global),
    (&commands::NEXT_TAB, "ctrl-pagedown", Scope::Global),
    (&commands::PREVIOUS_TAB, "ctrl-shift-tab", Scope::Global),
    (&commands::PREVIOUS_TAB, "ctrl-pageup", Scope::Global),
    (&commands::NEW_TAB, "secondary-t", Scope::Workspace),
    (&commands::CLOSE_TAB, "secondary-w", Scope::Workspace),
    (&commands::TAB_1, "alt-1", Scope::Global),
    (&commands::TAB_2, "alt-2", Scope::Global),
    (&commands::TAB_3, "alt-3", Scope::Global),
    (&commands::TAB_4, "alt-4", Scope::Global),
    (&commands::TAB_5, "alt-5", Scope::Global),
    (&commands::TAB_6, "alt-6", Scope::Global),
    (&commands::TAB_7, "alt-7", Scope::Global),
    (&commands::TAB_8, "alt-8", Scope::Global),
    (&commands::TAB_9, "alt-9", Scope::Global),
    (&commands::FIND, "g", Scope::Program),
    (&commands::UNDO_KNOWLEDGE, "secondary-z", Scope::Workspace),
    (
        &commands::REDO_KNOWLEDGE,
        "secondary-shift-z",
        Scope::Workspace,
    ),
    (&commands::REDO_KNOWLEDGE, "secondary-y", Scope::Workspace),
    (&commands::REFERENCES, "x", Scope::Program),
    (&commands::STRINGS, "shift-f12", Scope::Workspace),
    (&commands::DISASSEMBLE, "c", Scope::Program),
    (&commands::UNDEFINE, "u", Scope::Program),
    (&commands::EDIT_NAME, "n", Scope::Program),
    (&commands::EDIT_COMMENT, ";", Scope::Program),
    (&commands::DEFINE_CYCLE, "d", Scope::Program),
    (&commands::DEFINE_CYCLE_BACK, "shift-d", Scope::Program),
    (&commands::DEFINE_STRING, "a", Scope::Program),
    (&commands::DEFINE_ARRAY, "*", Scope::Program),
    (&commands::DEFINE_ARRAY, "shift-8", Scope::Program),
    (&commands::DEFINE_DATA, "y", Scope::Program),
    (&commands::CREATE_FUNCTION, "p", Scope::Program),
    (&commands::EDIT_FUNCTION, "alt-p", Scope::Program),
    (&commands::NEXT_UNCLASSIFIED, "secondary-u", Scope::Program),
    (&commands::NEXT_DATA, "secondary-alt-d", Scope::Program),
    (&commands::NEXT_CODE, "secondary-alt-c", Scope::Program),
    (&commands::FUNCTION_START, "alt-home", Scope::Program),
    (
        &commands::NEXT_FUNCTION,
        "secondary-alt-down",
        Scope::Program,
    ),
    (
        &commands::PREVIOUS_FUNCTION,
        "secondary-alt-up",
        Scope::Program,
    ),
    (&commands::BACK, "alt-left", Scope::Program),
    (&commands::FORWARD, "alt-right", Scope::Program),
    (&commands::FOLLOW_TARGET, "enter", Scope::Program),
    (&commands::NEXT_BLOCK, "alt-down", Scope::Program),
    (&commands::PREVIOUS_BLOCK, "alt-up", Scope::Program),
    (&commands::SHOW_DECOMPILER, "tab", Scope::Program),
    (&commands::SHOW_DECOMPILER, "f5", Scope::Program),
    (&commands::TOGGLE_GRAPH, "space", Scope::Program),
];

//
// MARK: Overrides
//

/// Key that runs a command after the user overrides are applied.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Binding {
    /// ID of the command that the key runs.
    pub command: String,
    /// Normalized key (e.g. `ctrl-shift-p`).
    pub key: String,
    /// Focus area where the key runs the command.
    pub scope: Scope,
}

/// Overrides of the default bindings, as saved in `keybindings.json`.
///
/// A command listed in `overrides` has exactly the listed keys. An empty list removes every key
/// from the command.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Keybindings {
    /// Version of the file format. It is 1.
    #[serde(default = "version")]
    pub version: u32,
    /// Keys that the user set for each command keyed by command ID.
    #[serde(default)]
    pub overrides: BTreeMap<String, Vec<String>>,
}

fn version() -> u32 {
    1
}

impl Default for Keybindings {
    fn default() -> Self {
        Self {
            version: version(),
            overrides: BTreeMap::new(),
        }
    }
}

impl Keybindings {
    /// Returns the keys of `command`. Its override is used if it has one.
    pub fn keys(&self, command: &str) -> Vec<String> {
        match self.overrides.get(command) {
            Some(keys) => keys.clone(),
            None => defaults(command),
        }
    }

    /// Returns the first key of `command`. Menus and the palette show this key.
    pub fn first(&self, command: &str) -> Option<String> {
        self.keys(command).into_iter().next()
    }

    /// Returns `true` if `command` has no override.
    pub fn is_default(&self, command: &str) -> bool {
        !self.overrides.contains_key(command)
    }

    /// Returns every binding in effect.
    ///
    /// Commands with defaults come first in [`DEFAULTS`] order. Commands that exist only in the
    /// overrides follow them. Keys that cannot be parsed are skipped.
    pub fn effective(&self) -> Vec<Binding> {
        let mut commands: Vec<&str> = DEFAULTS.iter().map(|(command, ..)| &*command.id).collect();
        commands.extend(self.overrides.keys().map(String::as_str));
        let mut seen = std::collections::BTreeSet::new();
        commands.retain(|command| seen.insert(*command));
        commands
            .into_iter()
            .flat_map(|command| {
                self.keys(command)
                    .into_iter()
                    .filter_map(|key| normalize(&key))
                    .map(move |key| Binding {
                        command: command.to_owned(),
                        scope: scope(command, &key),
                        key,
                    })
            })
            .collect()
    }

    /// Returns the commands other than `except` that `key` runs.
    pub fn users(&self, key: &str, except: &str) -> Vec<String> {
        let Some(key) = normalize(key) else {
            return Vec::new();
        };
        let mut users: Vec<String> = self
            .effective()
            .into_iter()
            .filter(|binding| binding.key == key && binding.command != except)
            .map(|binding| binding.command)
            .collect();
        users.dedup();
        users
    }

    /// Adds `key` to `command` and removes it from every other command.
    ///
    /// Returns the commands that lost the key so that each key runs a single command.
    ///
    /// # Errors
    ///
    /// Returns a message for the user if `key` cannot be parsed.
    pub fn assign(&mut self, command: &str, key: &str) -> Result<Vec<String>, String> {
        let key = normalize(key).ok_or_else(|| tr!("keybindings-not-a-key", key = key))?;
        let taken = self.users(&key, command);

        for other in &taken {
            let keys = self.keys(other).into_iter().filter(|k| *k != key).collect();
            self.set(other, keys);
        }
        let mut keys = self.keys(command);
        if !keys.contains(&key) {
            keys.push(key);
        }
        self.set(command, keys);
        Ok(taken)
    }

    /// Removes `key` from the keys of `command`.
    pub fn remove(&mut self, command: &str, key: &str) {
        let keys = self
            .keys(command)
            .into_iter()
            .filter(|k| k != key)
            .collect();
        self.set(command, keys);
    }

    /// Restores the default keys of `command`.
    pub fn reset(&mut self, command: &str) {
        self.overrides.remove(command);
    }

    /// Sets the keys of `command`.
    ///
    /// If `keys` equals the defaults, the override is dropped so that later changes to the
    /// defaults still apply to the command.
    pub fn set(&mut self, command: &str, keys: Vec<String>) {
        if keys == defaults(command) {
            self.overrides.remove(command);
        } else {
            self.overrides.insert(command.to_owned(), keys);
        }
    }

    /// Returns the `(command, key)` pairs of override keys that are not in normalized form.
    pub fn invalid(&self) -> Vec<(String, String)> {
        self.overrides
            .iter()
            .flat_map(|(command, keys)| {
                keys.iter()
                    .filter(|key| normalize(key).as_deref() != Some(key.as_str()))
                    .map(move |key| (command.clone(), key.clone()))
            })
            .collect()
    }

    /// Loads the saved overrides, or returns no overrides if the file does not exist.
    ///
    /// # Errors
    ///
    /// Returns a message for the user if the file cannot be read or parsed.
    pub fn load() -> Result<Self, String> {
        let unreadable = |error: String| {
            tr!(
                "file-unreadable",
                file = path().display().to_string(),
                error = error
            )
        };
        match std::fs::read(path()) {
            Ok(bytes) => serde_json::from_slice::<Keybindings>(&bytes)
                .map_err(|error| unreadable(error.to_string())),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(unreadable(error.to_string())),
        }
    }

    /// Writes the overrides atomically to the overrides file.
    ///
    /// # Errors
    ///
    /// Returns a message if the folder cannot be created or the file cannot be written.
    pub fn save(&self) -> Result<(), String> {
        let path = path();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let bytes = serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?;
        crate::session::atomic_write(&path, &bytes).map_err(|e| e.to_string())
    }
}

// Returns the normalized built-in keys of `command`. `secondary` is replaced by the platform key.
fn defaults(command: &str) -> Vec<String> {
    DEFAULTS
        .iter()
        .filter(|(default, ..)| default.id == command)
        .filter_map(|(_, key, _)| normalize(key))
        .collect()
}

/// Returns the scope where `key` runs `command`.
///
/// The scope is the built-in scope of the command, or [`Scope::Workspace`] for a command
/// without defaults. A key that types a character without Ctrl, Alt, or Super uses
/// [`Scope::Program`] instead. Such a key would otherwise take typing away from other panels.
pub fn scope(command: &str, key: &str) -> Scope {
    let base = DEFAULTS
        .iter()
        .find(|(default, ..)| default.id == command)
        .map_or(Scope::Workspace, |(_, _, scope)| *scope);
    match parse(key) {
        Some((modifiers, key))
            if !modifiers
                .iter()
                .any(|m| matches!(*m, "ctrl" | "alt" | "super"))
                && key.chars().count() == 1 =>
        {
            Scope::Program
        }
        _ => base,
    }
}

//
// MARK: Parsing and display
//

const MODIFIERS: [&str; 5] = ["ctrl", "alt", "shift", "super", "fn"];

/// Display prefix of the platform command key.
///
/// The prefix is `⌘` on macOS and `Ctrl+` elsewhere. `format!("{COMMAND_KEY}S")` produces the same
/// text as `display("secondary-s")`.
pub const COMMAND_KEY: &str = if cfg!(target_os = "macos") {
    "⌘"
} else {
    "Ctrl+"
};

/// Modifier that `secondary` stands for on this platform.
const SECONDARY: &str = if cfg!(target_os = "macos") {
    "super"
} else {
    "ctrl"
};

// Splits a key such as `ctrl-shift-p` into its modifiers and a lowercase key. The key `ctrl--` is
// Ctrl and minus.
fn parse(key: &str) -> Option<(Vec<&'static str>, String)> {
    let key = key.trim();
    if key.is_empty() || key.contains(char::is_whitespace) {
        return None;
    }

    let mut modifiers = Vec::new();
    let mut rest = key;

    while let Some((head, tail)) = rest.split_once('-') {
        if tail.is_empty() {
            // In `ctrl--` the key is the minus after the separator.
            break;
        }
        let name = match head.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => "ctrl",
            "alt" | "option" => "alt",
            "shift" => "shift",
            "super" | "cmd" | "win" | "platform" => "super",
            "secondary" => SECONDARY,
            "fn" | "function" => "fn",
            _ => return None,
        };
        if !modifiers.contains(&name) {
            modifiers.push(name);
        }
        rest = tail;
    }

    let key = rest.to_ascii_lowercase();
    if key.is_empty() {
        return None;
    }

    modifiers.sort_by_key(|m| MODIFIERS.iter().position(|n| n == m));

    Some((modifiers, key))
}

/// Returns the single canonical spelling of `key`, or `None` if it cannot be parsed.
///
/// The canonical spelling is lowercase with modifiers in a fixed order.
pub fn normalize(key: &str) -> Option<String> {
    let (modifiers, key) = parse(key)?;
    let mut out = String::new();

    for modifier in modifiers {
        out.push_str(modifier);
        out.push('-');
    }
    out.push_str(&key);
    Some(out)
}

/// Formats `key` for display (e.g. `Ctrl+Shift+P`, or `⌃⇧P` on macOS).
pub fn display(key: &str) -> String {
    display_for(key, cfg!(target_os = "macos"))
}

fn display_for(key: &str, mac: bool) -> String {
    let Some((modifiers, key)) = parse(key) else {
        return key.to_owned();
    };

    if mac {
        // Apple orders modifiers as Control, Option, Shift, Command.
        let mut out = String::new();

        for (modifier, symbol) in [("ctrl", "⌃"), ("alt", "⌥"), ("shift", "⇧"), ("super", "⌘")]
        {
            if modifiers.contains(&modifier) {
                out.push_str(symbol);
            }
        }
        if modifiers.contains(&"fn") {
            out.insert_str(0, "fn ");
        }
        out.push_str(&match key.as_str() {
            "left" => "←".to_owned(),
            "right" => "→".to_owned(),
            "up" => "↑".to_owned(),
            "down" => "↓".to_owned(),
            "enter" => "↩".to_owned(),
            "tab" => "⇥".to_owned(),
            "escape" => "⎋".to_owned(),
            "backspace" => "⌫".to_owned(),
            "pageup" => "⇞".to_owned(),
            "pagedown" => "⇟".to_owned(),
            "home" => "↖".to_owned(),
            "end" => "↘".to_owned(),
            "space" => "Space".to_owned(),
            other => named(other),
        });
        return out;
    }

    let mut parts: Vec<String> = modifiers
        .iter()
        .map(|m| {
            match *m {
                "ctrl" => "Ctrl",
                "alt" => "Alt",
                "shift" => "Shift",
                "super" => "Super",
                _ => "Fn",
            }
            .to_owned()
        })
        .collect();
    parts.push(named(&key));

    parts.join("+")
}

// Formats a key without modifiers for display (e.g. `PageUp`, `P`, or `F5`).
fn named(key: &str) -> String {
    match key {
        "pageup" => "PageUp".to_owned(),
        "pagedown" => "PageDown".to_owned(),
        "backspace" => "Backspace".to_owned(),
        "escape" => "Escape".to_owned(),
        _ if key.chars().count() == 1 => key.to_uppercase(),
        _ => {
            let mut chars = key.chars();
            chars
                .next()
                .map(|first| first.to_uppercase().chain(chars).collect())
                .unwrap_or_default()
        }
    }
}

/// Returns `true` if `key` uses Ctrl, Alt, or Super, or is a function key.
///
/// A text field never types such a key.
pub fn takes_modifier(key: &str) -> bool {
    parse(key).is_some_and(|(modifiers, key)| {
        modifiers
            .iter()
            .any(|m| matches!(*m, "ctrl" | "alt" | "super"))
            || (key.len() > 1
                && key.starts_with('f')
                && key[1..].bytes().all(|b| b.is_ascii_digit()))
    })
}

/// Returns the path of the keybinding overrides file.
pub fn path() -> PathBuf {
    crate::preferences::path().with_file_name("keybindings.json")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_normalized() {
        for (_, key, _) in DEFAULTS {
            // The defaults are written normalized, except that `secondary` stands for the platform
            // key.
            let platform = key.replace("secondary-", &format!("{SECONDARY}-"));
            assert!(normalize(key).is_some(), "{key}");
            assert_eq!(normalize(key), normalize(&platform), "{key}");
            if !key.contains("secondary") {
                assert_eq!(normalize(key).as_deref(), Some(*key), "{key}");
            }
        }
    }

    #[test]
    fn secondary_is_the_platform_command_key() {
        // Modifiers come out in one order: `shift-super-p` on macOS.
        assert_eq!(
            normalize("secondary-shift-p"),
            normalize(&format!("{SECONDARY}-shift-p"))
        );
        assert_ne!(normalize("secondary-shift-p"), normalize("shift-p"));
        assert_eq!(
            Keybindings::default().keys("kirin.open-project"),
            [format!("{SECONDARY}-o")]
        );
        assert!(Keybindings::default().is_default("kirin.open-project"));
        assert_eq!(scope("kirin.types", "secondary-t"), Scope::Workspace);
        assert_eq!(display_for("super-shift-p", true), "⇧⌘P");
        assert_eq!(display_for("ctrl-alt-down", true), "⌃⌥↓");
        assert_eq!(display_for("f5", true), "F5");
        assert!(takes_modifier("ctrl-o") && takes_modifier("alt-left") && takes_modifier("f5"));
        assert!(!takes_modifier("n") && !takes_modifier("shift-d") && !takes_modifier("enter"));
    }

    #[test]
    fn keys_normalize_and_display() {
        assert_eq!(normalize("Shift-Ctrl-P").as_deref(), Some("ctrl-shift-p"));
        assert_eq!(normalize("cmd-k").as_deref(), Some("super-k"));
        assert_eq!(normalize("ctrl--").as_deref(), Some("ctrl--"));
        assert_eq!(normalize("hyper-x"), None);
        assert_eq!(display_for("ctrl-shift-p", false), "Ctrl+Shift+P");
        assert_eq!(display_for("alt-pageup", false), "Alt+PageUp");
        assert_eq!(display_for(";", false), ";");
        assert_eq!(display_for("ctrl--", false), "Ctrl+-");
    }

    #[test]
    fn assigning_moves_a_key_and_matching_defaults_drop_the_override() {
        let mut bindings = Keybindings::default();
        assert_eq!(bindings.keys("kirin.references"), ["x"]);

        // `x` moves from References to Types.
        let taken = bindings.assign("kirin.types", "x").unwrap();
        assert_eq!(taken, ["kirin.references"]);
        assert!(bindings.keys("kirin.references").is_empty());
        assert_eq!(bindings.keys("kirin.types"), ["x"]);
        assert_eq!(bindings.users("x", ""), ["kirin.types"]);

        // Giving it back restores the default, which needs no override.
        bindings.assign("kirin.references", "x").unwrap();
        assert!(bindings.is_default("kirin.references"));
        bindings.reset("kirin.types");
        assert_eq!(bindings, Keybindings::default());
    }

    #[test]
    fn character_keys_stay_in_program_views() {
        assert_eq!(scope("kirin.types", "t"), Scope::Program);
        assert_eq!(scope("kirin.types", "shift-t"), Scope::Program);
        assert_eq!(scope("kirin.types", "ctrl-t"), Scope::Workspace);
        assert_eq!(scope("kirin.types", "f2"), Scope::Workspace);
        assert_eq!(scope("kirin.import", "ctrl-i"), Scope::Global);
        assert_eq!(scope("kirin.import", "i"), Scope::Program);
    }

    #[test]
    fn overrides_round_trip_and_flag_bad_keys() {
        let mut bindings = Keybindings::default();
        bindings.assign("kirin.types", "ctrl-t").unwrap();
        bindings.remove("kirin.undefine", "u");
        let json = serde_json::to_string(&bindings).unwrap();
        let back: Keybindings = serde_json::from_str(&json).unwrap();
        assert_eq!(back, bindings);
        assert_eq!(back.version, 1);
        assert!(back.keys("kirin.undefine").is_empty());
        bindings
            .overrides
            .insert("kirin.find".into(), vec!["hyper-g".into()]);
        assert_eq!(
            bindings.invalid(),
            [("kirin.find".into(), "hyper-g".into())]
        );
    }
}
