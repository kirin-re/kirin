//! Keyboard shortcuts for commands: built-in defaults, the user's overrides,
//! and the effective table every surface (keymap, menus, palette, shortcut
//! sheet) reads. Overrides live in `keybindings.json` beside
//! `preferences.json`; a command absent from it keeps its defaults.
//!
//! Keys use GPUI's keystroke syntax (`ctrl-shift-p`, `alt-left`, `*`),
//! normalized so the same key always has one spelling. `secondary` is the
//! platform's command key: Cmd on macOS, Ctrl elsewhere. Defaults use it
//! where macOS has Cmd; normalizing spells it as that key. Keys of the program
//! listing that are not commands (cursor motion, zoom, copy) stay fixed and
//! are listed in [`crate::commands::listing_keys`].
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::PathBuf};

/// Where a binding applies. Hosts translate this into their focus contexts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Scope {
    /// Anywhere in the application, text fields included.
    Global,
    /// Anywhere in the workspace except text fields and dialogs.
    Workspace,
    /// In a program view, outside text fields and its toolbar.
    Program,
}

/// Built-in bindings: command, key, scope. A command may have several.
pub const DEFAULTS: &[(&str, &str, Scope)] = &[
    ("kirin.new-window", "secondary-shift-n", Scope::Global),
    ("kirin.close-window", "secondary-shift-w", Scope::Global),
    ("kirin.open-project", "secondary-o", Scope::Global),
    ("kirin.import", "secondary-i", Scope::Global),
    ("kirin.save", "secondary-s", Scope::Global),
    ("kirin.save-as", "secondary-shift-s", Scope::Global),
    ("kirin.preferences", "secondary-,", Scope::Global),
    ("kirin.quit", "secondary-q", Scope::Global),
    ("kirin.commands", "secondary-shift-p", Scope::Global),
    ("kirin.toggle-fullscreen", "f11", Scope::Global),
    ("kirin.find", "secondary-p", Scope::Global),
    ("kirin.next-tab", "ctrl-tab", Scope::Global),
    ("kirin.next-tab", "ctrl-pagedown", Scope::Global),
    ("kirin.previous-tab", "ctrl-shift-tab", Scope::Global),
    ("kirin.previous-tab", "ctrl-pageup", Scope::Global),
    ("kirin.close-tab", "secondary-w", Scope::Workspace),
    ("kirin.tab-1", "alt-1", Scope::Global),
    ("kirin.tab-2", "alt-2", Scope::Global),
    ("kirin.tab-3", "alt-3", Scope::Global),
    ("kirin.tab-4", "alt-4", Scope::Global),
    ("kirin.tab-5", "alt-5", Scope::Global),
    ("kirin.tab-6", "alt-6", Scope::Global),
    ("kirin.tab-7", "alt-7", Scope::Global),
    ("kirin.tab-8", "alt-8", Scope::Global),
    ("kirin.tab-9", "alt-9", Scope::Global),
    ("kirin.find", "g", Scope::Program),
    ("kirin.undo-knowledge", "secondary-z", Scope::Workspace),
    (
        "kirin.redo-knowledge",
        "secondary-shift-z",
        Scope::Workspace,
    ),
    ("kirin.redo-knowledge", "secondary-y", Scope::Workspace),
    ("kirin.references", "x", Scope::Program),
    ("kirin.strings", "shift-f12", Scope::Workspace),
    ("kirin.disassemble", "c", Scope::Program),
    ("kirin.undefine", "u", Scope::Program),
    ("kirin.edit-name", "n", Scope::Program),
    ("kirin.edit-comment", ";", Scope::Program),
    ("kirin.define-cycle", "d", Scope::Program),
    ("kirin.define-cycle-back", "shift-d", Scope::Program),
    ("kirin.define-string", "a", Scope::Program),
    ("kirin.define-array", "*", Scope::Program),
    ("kirin.define-array", "shift-8", Scope::Program),
    ("kirin.define-data", "y", Scope::Program),
    ("kirin.create-function", "p", Scope::Program),
    ("kirin.edit-function", "alt-p", Scope::Program),
    ("kirin.next-unclassified", "secondary-u", Scope::Program),
    ("kirin.next-data", "secondary-alt-d", Scope::Program),
    ("kirin.next-code", "secondary-alt-c", Scope::Program),
    ("kirin.function-start", "alt-home", Scope::Program),
    ("kirin.next-function", "secondary-alt-down", Scope::Program),
    (
        "kirin.previous-function",
        "secondary-alt-up",
        Scope::Program,
    ),
    ("kirin.back", "alt-left", Scope::Program),
    ("kirin.forward", "alt-right", Scope::Program),
    ("kirin.follow-target", "enter", Scope::Program),
    ("kirin.next-block", "alt-down", Scope::Program),
    ("kirin.previous-block", "alt-up", Scope::Program),
    ("kirin.show-decompiler", "tab", Scope::Program),
    ("kirin.show-decompiler", "f5", Scope::Program),
    ("kirin.toggle-graph", "space", Scope::Program),
];

/// One effective binding.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Binding {
    pub command: String,
    pub key: String,
    pub scope: Scope,
}

/// The user's changes to the defaults. A command listed here has exactly
/// these keys (none, if the list is empty).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Keybindings {
    #[serde(default = "version")]
    pub version: u32,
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
    /// The command's keys, in order.
    pub fn keys(&self, command: &str) -> Vec<String> {
        match self.overrides.get(command) {
            Some(keys) => keys.clone(),
            None => defaults(command),
        }
    }

    /// The first key, for menus and the palette.
    pub fn first(&self, command: &str) -> Option<String> {
        self.keys(command).into_iter().next()
    }

    pub fn is_default(&self, command: &str) -> bool {
        !self.overrides.contains_key(command)
    }

    /// Every binding in effect, defaults first in table order.
    pub fn effective(&self) -> Vec<Binding> {
        let mut commands: Vec<&str> = DEFAULTS.iter().map(|(command, ..)| *command).collect();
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

    /// The commands other than `command` that `key` runs.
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

    /// Give `key` to `command`, taking it from any other command so one key
    /// runs one command. Returns the commands it was taken from.
    pub fn assign(&mut self, command: &str, key: &str) -> Result<Vec<String>, String> {
        let key = normalize(key).ok_or_else(|| format!("“{key}” is not a key"))?;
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

    pub fn remove(&mut self, command: &str, key: &str) {
        let keys = self
            .keys(command)
            .into_iter()
            .filter(|k| k != key)
            .collect();
        self.set(command, keys);
    }

    pub fn reset(&mut self, command: &str) {
        self.overrides.remove(command);
    }

    /// Set a command's keys, dropping the override when they equal the
    /// defaults so later changes to the defaults still reach it.
    pub fn set(&mut self, command: &str, keys: Vec<String>) {
        if keys == defaults(command) {
            self.overrides.remove(command);
        } else {
            self.overrides.insert(command.to_owned(), keys);
        }
    }

    /// Carry overrides of retired commands over to what replaced them: Go to
    /// (`kirin.goto`) merged into Find in program. Removed commands lose
    /// theirs: Inspect bytes (`kirin.inspect-bytes`). Explorer was renamed
    /// Inventory (`kirin.explorer` is now `kirin.inventory`).
    fn migrate(&mut self) {
        self.overrides.remove("kirin.inspect-bytes");
        if let Some(keys) = self.overrides.remove("kirin.explorer") {
            self.overrides.insert("kirin.inventory".into(), keys);
        }
        if let Some(goto) = self.overrides.remove("kirin.goto") {
            let mut keys: Vec<String> = self
                .keys("kirin.find")
                .into_iter()
                .filter(|key| key != "g")
                .collect();
            for key in goto {
                if !keys.contains(&key) {
                    keys.push(key);
                }
            }
            self.set("kirin.find", keys);
        }
    }

    /// Overrides that cannot be used: unknown keys, as `(command, key)`.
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
}

/// The command's built-in keys, normalized (`secondary` as this platform's key).
fn defaults(command: &str) -> Vec<String> {
    DEFAULTS
        .iter()
        .filter(|(id, ..)| *id == command)
        .filter_map(|(_, key, _)| normalize(key))
        .collect()
}

/// Where `key` applies for `command`: the command's built-in scope, or the
/// workspace. A key that types a character without Ctrl, Alt or Super would
/// otherwise steal typing from other panels, so it applies only in a program
/// view.
pub fn scope(command: &str, key: &str) -> Scope {
    let base = DEFAULTS
        .iter()
        .find(|(id, ..)| *id == command)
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

const MODIFIERS: [&str; 5] = ["ctrl", "alt", "shift", "super", "fn"];

/// The platform's command key as text, before a key: `Ctrl+` or `⌘`, so
/// `format!("{COMMAND_KEY}S")` reads as `display("secondary-s")` would.
pub const COMMAND_KEY: &str = if cfg!(target_os = "macos") {
    "⌘"
} else {
    "Ctrl+"
};

/// The modifier `secondary` stands for on this platform.
const SECONDARY: &str = if cfg!(target_os = "macos") {
    "super"
} else {
    "ctrl"
};

/// `ctrl-shift-p` as modifiers and key; `ctrl--` is Ctrl and minus.
fn parse(key: &str) -> Option<(Vec<&'static str>, String)> {
    let key = key.trim();
    if key.is_empty() || key.contains(char::is_whitespace) {
        return None;
    }
    let mut modifiers = Vec::new();
    let mut rest = key;
    while let Some((head, tail)) = rest.split_once('-') {
        if tail.is_empty() {
            // `ctrl--`: the key is the minus after the separator.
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

/// One spelling per key: modifiers in a fixed order, lower case.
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

/// `ctrl-shift-p` as `Ctrl+Shift+P`, for text; on macOS as its menus
/// write it, `⌃⇧P`.
pub fn display(key: &str) -> String {
    display_for(key, cfg!(target_os = "macos"))
}

fn display_for(key: &str, mac: bool) -> String {
    let Some((modifiers, key)) = parse(key) else {
        return key.to_owned();
    };
    if mac {
        // Apple's order: Control, Option, Shift, Command.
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

/// A key without its modifiers, for text: `PageUp`, `P`, `F5`.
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

/// Whether `key` takes Ctrl, Alt or the command key, or is a function key:
/// one a text field does not type. macOS lets a menu take a key before the
/// text field does, so its menus show only these.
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

pub fn path() -> PathBuf {
    crate::preferences::path().with_file_name("keybindings.json")
}

/// The saved overrides; none when the file does not exist.
pub fn load() -> Result<Keybindings, String> {
    match std::fs::read(path()) {
        Ok(bytes) => serde_json::from_slice::<Keybindings>(&bytes)
            .map(|mut bindings| {
                bindings.migrate();
                bindings
            })
            .map_err(|error| format!("Could not read {}: {error}", path().display())),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Keybindings::default()),
        Err(error) => Err(format!("Could not read {}: {error}", path().display())),
    }
}

pub fn save(bindings: &Keybindings) -> Result<(), String> {
    let path = path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let bytes = serde_json::to_vec_pretty(bindings).map_err(|e| e.to_string())?;
    crate::session::atomic_write(&path, &bytes).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_normalized_and_name_registered_commands() {
        let registry = crate::commands::builtins();
        for (command, key, _) in DEFAULTS {
            // Spelled as normalized, but for `secondary`, which becomes
            // this platform's key.
            let platform = key.replace("secondary-", &format!("{SECONDARY}-"));
            assert!(normalize(key).is_some(), "{key}");
            assert_eq!(normalize(key), normalize(&platform), "{key}");
            if !key.contains("secondary") {
                assert_eq!(normalize(key).as_deref(), Some(*key), "{key}");
            }
            assert!(registry.commands.contains_key(*command), "{command}");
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
    fn go_to_overrides_move_to_find() {
        let mut bindings = Keybindings::default();
        let find = format!("{SECONDARY}-p");
        assert_eq!(bindings.keys("kirin.find"), [find.clone(), "g".into()]);
        bindings
            .overrides
            .insert("kirin.goto".into(), vec!["ctrl-g".into()]);
        bindings.migrate();
        assert_eq!(bindings.keys("kirin.find"), [find.clone(), "ctrl-g".into()]);
        // A removed Go to key removes `g` from Find.
        let mut bindings = Keybindings::default();
        bindings.overrides.insert("kirin.goto".into(), vec![]);
        bindings.migrate();
        assert_eq!(bindings.keys("kirin.find"), [find]);
        // Explorer's overrides follow its rename to Inventory.
        let mut bindings = Keybindings::default();
        bindings
            .overrides
            .insert("kirin.explorer".into(), vec!["ctrl-e".into()]);
        bindings.migrate();
        assert_eq!(bindings.keys("kirin.inventory"), vec!["ctrl-e".to_owned()]);
        assert!(!bindings.overrides.contains_key("kirin.explorer"));
        // Overrides of the removed Inspect bytes are dropped.
        let mut bindings = Keybindings::default();
        bindings
            .overrides
            .insert("kirin.inspect-bytes".into(), vec!["ctrl-h".into()]);
        bindings.migrate();
        assert_eq!(bindings, Keybindings::default());
        // Untouched Go to keys leave Find's defaults.
        let mut bindings = Keybindings::default();
        bindings.migrate();
        assert!(bindings.is_default("kirin.find"));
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
