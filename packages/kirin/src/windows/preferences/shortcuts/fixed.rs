//! Fixed panel keys.
//!
//! Program views and the decompiler handle some keys themselves.
//!
//! Inside those panels, these keys take precedence over a command shortcut on the same key. The
//! shortcut editor shows a note when the user assigns such a key.

use kirin_app::keybindings::normalize;

/// Fixed panel keys, spelled as in the binding table, each with its action.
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

/// Returns the actions that `key` also triggers in program views and the decompiler. Each action is
/// a readable phrase.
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

/// Returns the name of an action split into words, so `MoveCursor` reads "Move cursor".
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
