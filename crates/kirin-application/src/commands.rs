//! Stable built-in command identities and context requirements. Hosts execute these IDs.
use crate::registry::{Command, PanelRegistration, Registry};

/// Menu organization is application policy; desktop hosts supply native widgets.
pub struct Menu {
    pub title: &'static str,
    pub commands: &'static [&'static str],
}
/// Empty IDs separate command groups. These IDs also drive the command palette.
pub const MENUS: &[Menu] = &[
    Menu {
        title: "File",
        commands: &[
            "kirin.open",
            "kirin.import-raw",
            "kirin.cancel-analysis",
            "",
            "kirin.quit",
        ],
    },
    Menu {
        title: "Edit",
        commands: &[
            "kirin.undo-knowledge",
            "kirin.redo-knowledge",
            "",
            "kirin.edit-name",
            "kirin.edit-comment",
            "kirin.edit-function-comment",
            "kirin.copy-address",
            "",
            "kirin.reload-knowledge",
            "",
            "kirin.preferences",
        ],
    },
    Menu {
        title: "View",
        commands: &[
            "kirin.explorer",
            "kirin.context",
            "kirin.pseudocode",
            "kirin.inspect-bytes",
            "kirin.memory-blocks",
            "",
            "kirin.duplicate-program",
            "kirin.move-panel",
            "",
            "kirin.reset-layout",
            "kirin.restore-layout",
            "",
            "kirin.commands",
        ],
    },
    Menu {
        title: "Navigate",
        commands: &[
            "kirin.back",
            "kirin.forward",
            "",
            "kirin.goto",
            "kirin.find",
            "",
            "kirin.references",
            "kirin.follow-target",
            "",
            "kirin.function-start",
            "kirin.next-function",
            "kirin.previous-function",
            "kirin.next-block",
            "kirin.previous-block",
        ],
    },
    Menu {
        title: "Analysis",
        commands: &[
            "kirin.disassemble",
            "kirin.define-data",
            "kirin.undefine",
            "kirin.restore-classification",
            "",
            "kirin.retry-decoding",
        ],
    },
    Menu {
        title: "Help",
        commands: &["kirin.about"],
    },
];

pub fn builtins() -> Registry {
    let mut registry = Registry::default();
    for (id, label, description, shortcut, capability) in [
        (
            "kirin.about",
            "About Kirin",
            "Application version and backend information",
            None,
            None,
        ),
        (
            "kirin.memory-blocks",
            "Memory blocks…",
            "Inspect and manage memory blocks for this binary",
            None,
            Some("knowledge"),
        ),
        (
            "kirin.preferences",
            "Preferences",
            "Configure application display preferences",
            Some("Ctrl+,"),
            None,
        ),
        (
            "kirin.retry-decoding",
            "Retry function decoding",
            "Retry an incomplete automatic decode of the current function",
            None,
            Some("program"),
        ),
        (
            "kirin.disassemble",
            "Disassemble range",
            "Interpret a hexadecimal address range as code",
            None,
            Some("knowledge"),
        ),
        (
            "kirin.define-data",
            "Define data",
            "Interpret bytes as integers, pointers, strings or arrays",
            None,
            Some("knowledge"),
        ),
        (
            "kirin.undefine",
            "Undefine range",
            "Remove code or data interpretation while retaining bytes",
            None,
            Some("knowledge"),
        ),
        (
            "kirin.restore-classification",
            "Restore automatic classification",
            "Remove a manual classification override",
            None,
            Some("knowledge"),
        ),
        (
            "kirin.goto",
            "Go to address or symbol",
            "Navigate to an exact symbol, hexadecimal address or offset",
            Some("G"),
            Some("program"),
        ),
        (
            "kirin.inspect-bytes",
            "Inspect bytes",
            "Inspect the containing memory region as hex and ASCII",
            Some("Ctrl+H"),
            Some("program"),
        ),
        (
            "kirin.references",
            "Show references",
            "Choose an incoming or outgoing reference at the selection",
            Some("X"),
            Some("program"),
        ),
        (
            "kirin.function-start",
            "Go to function start",
            "Jump to the containing function entry",
            Some("Alt+Home"),
            Some("program"),
        ),
        (
            "kirin.next-function",
            "Next function",
            "Jump to the next function by address",
            Some("Ctrl+Alt+Down"),
            Some("program"),
        ),
        (
            "kirin.previous-function",
            "Previous function",
            "Jump to the function before the containing function",
            Some("Ctrl+Alt+Up"),
            Some("program"),
        ),
        (
            "kirin.next-block",
            "Next basic block",
            "Jump to the next block in the containing function",
            Some("Alt+Down"),
            Some("program"),
        ),
        (
            "kirin.previous-block",
            "Previous basic block",
            "Jump to the previous block in the containing function",
            Some("Alt+Up"),
            Some("program"),
        ),
        (
            "kirin.follow-target",
            "Follow target",
            "Follow the direct reference at the selected instruction",
            Some("Enter"),
            Some("program"),
        ),
        (
            "kirin.back",
            "Back",
            "Return to the previous navigation location",
            Some("Alt+Left"),
            Some("program"),
        ),
        (
            "kirin.forward",
            "Forward",
            "Return to the next navigation location",
            Some("Alt+Right"),
            Some("program"),
        ),
        (
            "kirin.open",
            "Open binary",
            "Analyze a binary with Kuna",
            Some("Ctrl+O"),
            None,
        ),
        (
            "kirin.import-raw",
            "Import raw binary…",
            "Choose architecture and memory mapping for a headerless file",
            None,
            None,
        ),
        (
            "kirin.cancel-analysis",
            "Cancel opening binary",
            "Stop opening the pending binary",
            None,
            Some("analysis"),
        ),
        (
            "kirin.move-panel",
            "Move panel…",
            "Join another panel's tab group or split left, right, above, or below it",
            None,
            Some("movable-panel"),
        ),
        (
            "kirin.reset-layout",
            "Reset layout",
            "Restore the default panels and keep the previous layout for recovery",
            None,
            None,
        ),
        (
            "kirin.restore-layout",
            "Restore previous layout",
            "Undo the last layout reset",
            None,
            Some("previous-layout"),
        ),
        (
            "kirin.pseudocode",
            "Open decompiler",
            "Decompile the selection in a separate panel linked to its source",
            None,
            Some("program"),
        ),
        (
            "kirin.find",
            "Find in program",
            "Find functions, strings, annotations, or a hexadecimal virtual address",
            Some("Ctrl+P"),
            Some("program"),
        ),
        (
            "kirin.commands",
            "Run command",
            "Search available commands and their shortcuts",
            Some("Ctrl+Shift+P"),
            None,
        ),
        (
            "kirin.copy-address",
            "Copy address",
            "Copy the selected virtual address",
            None,
            Some("program"),
        ),
        (
            "kirin.explorer",
            "Open Explorer",
            "Browse functions, data, and memory regions",
            None,
            None,
        ),
        (
            "kirin.context",
            "Open Context",
            "Inspect the active selection and its references",
            None,
            None,
        ),
        (
            "kirin.duplicate-program",
            "Duplicate program view",
            "Open the same analysis with independent selection, history, and viewport",
            None,
            Some("program"),
        ),
        (
            "kirin.quit",
            "Quit",
            "Save the workspace and close Kirin",
            Some("Ctrl+Q"),
            None,
        ),
        (
            "kirin.edit-name",
            "Edit user name",
            "Set an annotation name for the selected address; engine analysis is unchanged",
            None,
            Some("knowledge"),
        ),
        (
            "kirin.edit-comment",
            "Edit comment",
            "Edit the user comment at the selected address",
            None,
            Some("knowledge"),
        ),
        (
            "kirin.edit-function-comment",
            "Edit function comment",
            "Edit the comment describing the containing function",
            None,
            Some("knowledge"),
        ),
        (
            "kirin.undo-knowledge",
            "Undo project edit",
            "Undo the last project edit, including labels, comments and range changes",
            Some("Ctrl+Z"),
            Some("undo-knowledge"),
        ),
        (
            "kirin.redo-knowledge",
            "Redo project edit",
            "Restore the last undone project edit",
            Some("Ctrl+Shift+Z"),
            Some("redo-knowledge"),
        ),
        (
            "kirin.reload-knowledge",
            "Reload project annotations",
            "Reload annotations after an external change or storage error",
            None,
            Some("program"),
        ),
    ] {
        registry
            .register_command(Command {
                id: id.into(),
                label: label.into(),
                description: description.into(),
                argument_schema: serde_json::json!({"type":"object","additionalProperties":false}),
                required_capabilities: capability.into_iter().map(str::to_owned).collect(),
                shortcut: shortcut.map(str::to_owned),
            })
            .expect("unique built-in command ID");
    }
    for (type_id, title, command, placement, minimum_size) in [
        (
            "kirin.program",
            "Program",
            "kirin.open",
            "center",
            [320., 240.],
        ),
        (
            "kirin.pseudocode",
            "Decompiler",
            "kirin.pseudocode",
            "center",
            [280., 200.],
        ),
        (
            "kirin.companion",
            "Explorer / Context",
            "kirin.explorer",
            "left",
            [180., 160.],
        ),
    ] {
        registry
            .register_panel(PanelRegistration {
                type_id: type_id.into(),
                title: title.into(),
                icon: "PanelLeft".into(),
                multiple: true,
                creation_command: command.into(),
                minimum_size,
                default_placement: placement.into(),
                state_version: 1,
                binding_modes: if type_id == "kirin.companion" || type_id == "kirin.pseudocode" {
                    vec!["linked".into(), "unlinked".into()]
                } else {
                    vec![]
                },
            })
            .expect("unique built-in panel ID");
    }
    registry
}

#[cfg(test)]
mod menu_tests {
    #[test]
    fn menus_reference_registered_commands_once_and_have_clean_groups() {
        let registry = super::builtins();
        let mut seen = std::collections::BTreeSet::new();
        for menu in super::MENUS {
            assert!(!menu.commands.is_empty());
            assert_ne!(menu.commands.first(), Some(&""));
            assert_ne!(menu.commands.last(), Some(&""));
            assert!(!menu.commands.windows(2).any(|pair| pair == ["", ""]));
            for id in menu.commands.iter().filter(|id| !id.is_empty()) {
                assert!(
                    registry.commands.contains_key(*id),
                    "{} references {id}",
                    menu.title
                );
                assert!(seen.insert(id), "Repeated menu command {id}");
            }
        }
    }
}
