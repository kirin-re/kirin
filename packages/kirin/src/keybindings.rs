//! Installs command shortcuts from `kirin_app::keybindings` into the GPUI keymap.
//!
//! The keymap is rebuilt whenever the user changes a shortcut. Only command bindings are
//! replaced. GPUI Kit keybindings and fixed panel keybindings stay in place.

use gpui_kit::*;
use kirin_app::keybindings::{self as model, Keybindings, Scope};
use std::rc::Rc;

struct State {
    bindings: Keybindings,

    /// Explains why the shortcuts file could not be read or written.
    ///
    /// Cleared when the next save succeeds.
    problem: Option<String>,
}
impl Global for State {}

/// Loads the user's shortcuts and binds them.
///
/// Requires that every other module has registered its own keys first.
pub fn init(cx: &mut App) {
    let (bindings, problem) = match model::load() {
        Ok(bindings) => (bindings, None),
        Err(error) => (Keybindings::default(), Some(error)),
    };
    let problem = problem.or_else(|| {
        let invalid = bindings.invalid();
        (!invalid.is_empty()).then(|| {
            format!(
                "Ignored {} unreadable key{} in {}: {}",
                invalid.len(),
                if invalid.len() == 1 { "" } else { "s" },
                model::path().display(),
                invalid
                    .iter()
                    .map(|(_, key)| format!("“{key}”"))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        })
    });
    cx.set_global(State { bindings, problem });
    install(cx);
}

/// Returns the current shortcut table.
pub fn bindings(cx: &App) -> &Keybindings {
    &cx.global::<State>().bindings
}

/// Returns why the shortcuts file could not be read or written.
pub fn problem(cx: &App) -> Option<&str> {
    cx.global::<State>().problem.as_deref()
}

/// Applies `change` to the shortcuts, saves them and rebinds the keymap.
///
/// Returns the result of `change`.
pub fn update<R>(cx: &mut App, change: impl FnOnce(&mut Keybindings) -> R) -> R {
    let state = cx.global_mut::<State>();
    let result = change(&mut state.bindings);
    state.problem = model::save(&state.bindings)
        .err()
        .map(|error| format!("Shortcuts could not be saved: {error}"));
    install(cx);
    cx.refresh_windows();
    result
}

/// Returns the first key of `command` as a keystroke for `Kbd`.
pub fn first_keystroke(command: &str, cx: &App) -> Option<Keystroke> {
    keystroke(&bindings(cx).first(command)?, cx)
}

/// Returns the first key of `command` as display text, such as `Ctrl+O`.
pub fn first_text(command: &str, cx: &App) -> Option<String> {
    bindings(cx).first(command).map(|key| model::display(&key))
}

/// Parses a stored key for the current platform.
pub fn keystroke(key: &str, cx: &App) -> Option<Keystroke> {
    Keystroke::parse_with_os(key, cx.platform_info().os).ok()
}

/// Returns the action that runs a command from keys, menus and the palette.
///
/// Logs a warning and returns `NoAction` if the command has no action type.
pub fn command_action(id: &str) -> Box<dyn Action> {
    crate::command_actions::action(id).unwrap_or_else(|| {
        log::warn!(target: "kirin::ui", "No action for command {id}");
        Box::new(NoAction)
    })
}

// Returns the inert action that the menubar hint for a command binds to.
fn hint_action(id: &str) -> Box<dyn Action> {
    crate::command_actions::hint(id).unwrap_or_else(|| Box::new(NoAction))
}

fn managed(action: &dyn Action) -> bool {
    crate::command_actions::id(action).is_some()
}

/// Creates a fixed panel keybinding, such as `secondary-c` for copy.
///
/// `secondary` is the platform command key: Cmd on macOS and Ctrl on other platforms.
/// `KeyBinding::new` cannot parse it, so this loads the binding with the platform info.
///
/// # Panics
///
/// Panics if `key` or `context` cannot be parsed.
pub fn fixed<A: Action>(key: &str, action: A, context: Option<&str>, cx: &App) -> KeyBinding {
    let predicate =
        context.map(|context| Rc::new(KeyBindingContextPredicate::parse(context).unwrap()));
    KeyBinding::load(key, Box::new(action), predicate, false, None, cx)
        .unwrap_or_else(|error| panic!("fixed key {key}: {error}"))
}

/// Returns `true` if only the platform command key is held, such as for following a target.
///
/// The command key is Cmd on macOS, where Ctrl+click is a right click, and Ctrl on other
/// platforms.
pub fn command_only(modifiers: Modifiers) -> bool {
    !modifiers.alt
        && !modifiers.shift
        && if cfg!(target_os = "macos") {
            modifiers.platform && !modifiers.control
        } else {
            modifiers.control && !modifiers.platform
        }
}

/// Returns `true` if the platform command key is held, such as for zooming with the wheel.
pub fn command_held(modifiers: &Modifiers) -> bool {
    if cfg!(target_os = "macos") {
        modifiers.platform
    } else {
        modifiers.control
    }
}

/// Key context of the in-window menubar.
///
/// Menus look up the key for a command from the element focused when they opened, then from
/// their own path. With focus inside the decompiler or the Inventory, keys bound for the
/// listing would be missing. Every command key is therefore also bound in this context as an
/// inert hint.
pub const MENU_CONTEXT: &str = "KirinMenuBar";

/// Returns the key context for `scope`, or `None` for global shortcuts.
pub fn context(scope: Scope) -> Option<&'static str> {
    match scope {
        Scope::Global => None,
        Scope::Workspace => Some("Workspace && !Input && !Dialog"),
        Scope::Program => Some("Program && !ProgramControls && !Input"),
    }
}

/// Returns readable names of the fixed panel actions that `key` also triggers.
///
/// These are panel keys such as cursor motion or copy, not command bindings.
pub fn fixed_uses(key: &str, cx: &App) -> Vec<String> {
    let Some(stroke) = keystroke(key, cx) else {
        return Vec::new();
    };
    let keymap = cx.key_bindings();
    let keymap = keymap.borrow();
    let mut uses: Vec<String> = keymap
        .bindings()
        .filter(|binding| !managed(binding.action()))
        .filter(|binding| binding.match_keystrokes(std::slice::from_ref(&stroke)) == Some(false))
        .filter(|binding| {
            // Only Kirin panel keys count. GPUI Kit text editing keys apply in text fields,
            // where command keys do not.
            binding.predicate().is_some_and(|predicate| {
                let text = predicate.to_string();
                text.contains("Program") || text.contains("Decompiler")
            })
        })
        .map(|binding| readable(binding.action().name()))
        .collect();
    uses.sort();
    uses.dedup();
    uses
}

// Converts an action name such as `program_panel::MoveCursor` to `Move cursor`.
fn readable(name: &str) -> String {
    let name = name.rsplit("::").next().unwrap_or(name);
    let mut out = String::new();

    for (i, c) in name.chars().enumerate() {
        if c.is_uppercase() && i > 0 {
            out.push(' ');
            out.extend(c.to_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

fn install(cx: &mut App) {
    let kept: Vec<KeyBinding> = cx
        .key_bindings()
        .borrow()
        .bindings()
        .filter(|binding| !managed(binding.action()))
        .cloned()
        .collect();
    let mut bindings = Vec::new();

    for binding in bindings_for(cx) {
        let predicate = context(binding.scope)
            .and_then(|context| KeyBindingContextPredicate::parse(context).ok().map(Rc::new));
        match KeyBinding::load(
            &binding.key,
            command_action(&binding.command),
            predicate,
            false,
            None,
            cx,
        ) {
            Ok(key) => bindings.push(key),
            Err(error) => {
                log::warn!(target: "kirin::ui", "Ignoring shortcut {}: {error}", binding.key);
                continue;
            }
        }

        // Key hints for the in-window menubar. macOS uses the native menubar instead.
        if !crate::workspace::menus::NATIVE
            && binding.scope != Scope::Global
            && let Ok(hint) = KeyBinding::load(
                &binding.key,
                hint_action(&binding.command),
                KeyBindingContextPredicate::parse(MENU_CONTEXT)
                    .ok()
                    .map(Rc::new),
                false,
                None,
                cx,
            )
        {
            bindings.push(hint);
        }
    }
    cx.clear_key_bindings();
    cx.bind_keys(kept);
    cx.bind_keys(bindings);
}

fn bindings_for(cx: &App) -> Vec<model::Binding> {
    bindings(cx).effective()
}

#[cfg(test)]
mod tests {
    #[core::prelude::v1::test]
    fn action_names_read_as_words() {
        assert_eq!(super::readable("program_panel::MoveCursor"), "Move cursor");
        assert_eq!(super::readable("ZoomIn"), "Zoom in");
    }
}
