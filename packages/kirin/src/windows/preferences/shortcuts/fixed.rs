//! Keys that program views and the decompiler handle themselves.
//!
//! Inside those panels, these keys take precedence over a command shortcut on the same key. The
//! shortcut editor shows a note when the user assigns such a key.

use kirin_app::keybindings::normalize;

/// Action that program views and the decompiler run for a fixed key.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Action {
    MoveCursor,
    ZoomIn,
    ZoomOut,
    ResetZoom,
    CopySelection,
    FollowEdge,
    Redo,
    Escape,
}

impl Action {
    fn label(self) -> String {
        match self {
            Self::MoveCursor => tr!("shortcuts-fixed-move-cursor"),
            Self::ZoomIn => tr!("zoom-in"),
            Self::ZoomOut => tr!("zoom-out"),
            Self::ResetZoom => tr!("shortcuts-fixed-reset-zoom"),
            Self::CopySelection => tr!("shortcuts-fixed-copy-selection"),
            Self::FollowEdge => tr!("shortcuts-fixed-follow-edge"),
            Self::Redo => tr!("redo"),
            Self::Escape => tr!("shortcuts-fixed-escape"),
        }
    }
}

/// Fixed panel keys, spelled as in the binding table, each with its action.
const FIXED: &[(&str, Action)] = &[
    ("left", Action::MoveCursor),
    ("right", Action::MoveCursor),
    ("up", Action::MoveCursor),
    ("down", Action::MoveCursor),
    ("home", Action::MoveCursor),
    ("end", Action::MoveCursor),
    ("ctrl-home", Action::MoveCursor),
    ("ctrl-end", Action::MoveCursor),
    ("pageup", Action::MoveCursor),
    ("pagedown", Action::MoveCursor),
    ("shift-left", Action::MoveCursor),
    ("shift-right", Action::MoveCursor),
    ("shift-up", Action::MoveCursor),
    ("shift-down", Action::MoveCursor),
    ("shift-home", Action::MoveCursor),
    ("shift-end", Action::MoveCursor),
    ("shift-ctrl-home", Action::MoveCursor),
    ("shift-ctrl-end", Action::MoveCursor),
    ("shift-pageup", Action::MoveCursor),
    ("shift-pagedown", Action::MoveCursor),
    ("secondary-+", Action::ZoomIn),
    ("secondary-=", Action::ZoomIn),
    ("secondary--", Action::ZoomOut),
    ("secondary-0", Action::ResetZoom),
    ("secondary-c", Action::CopySelection),
    ("secondary-enter", Action::FollowEdge),
    ("secondary-shift-z", Action::Redo),
    ("escape", Action::Escape),
];

/// Returns the names of the actions that `key` also triggers in program views and the decompiler.
pub fn uses(key: &str) -> Vec<String> {
    let Some(key) = normalize(key) else {
        return Vec::new();
    };
    let mut actions: Vec<Action> = FIXED
        .iter()
        .filter(|(fixed, _)| normalize(fixed).as_deref() == Some(key.as_str()))
        .map(|(_, action)| *action)
        .collect();
    actions.sort();
    actions.dedup();
    actions.into_iter().map(Action::label).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panel_keys_are_found_by_any_spelling() {
        assert_eq!(uses("left"), vec!["Move cursor".to_owned()]);
        assert_eq!(uses("secondary-c"), vec!["Copy selection".to_owned()]);
        assert!(uses("f7").is_empty());
    }
}
