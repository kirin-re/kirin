//! Keys that program views and the decompiler handle themselves.
//!
//! A command shortcut on one of these keys takes precedence inside those panels, so the shortcut
//! editor warns when the user assigns one.

use kirin_app::keybindings::normalize;

/// Each fixed panel key, as the binding table spells it, with what it does.
const FIXED: &[(&str, &str)] = &[
    ("left", "MoveCursor"),
    ("right", "MoveCursor"),
    ("up", "MoveCursor"),
    ("down", "MoveCursor"),
    ("home", "MoveCursor"),
    ("end", "MoveCursor"),
    ("ctrl-home", "MoveCursor"),
    ("ctrl-end", "MoveCursor"),
    ("pageup", "MoveCursor"),
    ("pagedown", "MoveCursor"),
    ("shift-left", "MoveCursor"),
    ("shift-right", "MoveCursor"),
    ("shift-up", "MoveCursor"),
    ("shift-down", "MoveCursor"),
    ("shift-home", "MoveCursor"),
    ("shift-end", "MoveCursor"),
    ("shift-ctrl-home", "MoveCursor"),
    ("shift-ctrl-end", "MoveCursor"),
    ("shift-pageup", "MoveCursor"),
    ("shift-pagedown", "MoveCursor"),
    ("secondary-+", "ZoomIn"),
    ("secondary-=", "ZoomIn"),
    ("secondary--", "ZoomOut"),
    ("secondary-0", "ResetZoom"),
    ("secondary-c", "CopySelection"),
    ("secondary-enter", "FollowEdge"),
    ("secondary-shift-z", "Redo"),
    ("escape", "Escape"),
];

/// Returns what `key` also does in program views and the decompiler, as words.
pub fn uses(key: &str) -> Vec<String> {
    let Some(key) = normalize(key) else {
        return Vec::new();
    };
    let mut uses: Vec<String> = FIXED
        .iter()
        .filter(|(fixed, _)| normalize(fixed).as_deref() == Some(key.as_str()))
        .map(|(_, action)| readable(action))
        .collect();
    uses.sort();
    uses.dedup();
    uses
}

/// Returns an action's name as words: `MoveCursor` reads "Move cursor".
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn action_names_read_as_words() {
        assert_eq!(readable("program_panel::MoveCursor"), "Move cursor");
        assert_eq!(readable("ZoomIn"), "Zoom in");
    }

    #[test]
    fn panel_keys_are_found_by_any_spelling() {
        assert_eq!(uses("left"), vec!["Move cursor".to_owned()]);
        assert_eq!(uses("secondary-c"), vec!["Copy selection".to_owned()]);
        assert!(uses("f7").is_empty());
    }
}
