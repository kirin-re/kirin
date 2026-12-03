//! Built-in command IDs and the context each command requires.
use crate::registry::{Command, PanelRegistration, Registry};

/// Menu organization is application policy; desktop hosts supply native widgets.
pub struct Menu {
    pub title: &'static str,
    pub commands: &'static [&'static str],
}
impl Menu {
    /// The command IDs of the menu and its submenus, in order.
    pub fn ids(&self) -> Vec<&'static str> {
        self.commands
            .iter()
            .flat_map(|&entry| match submenu(entry) {
                Some(menu) => menu.ids(),
                None if entry.is_empty() => vec![],
                None => vec![entry],
            })
            .collect()
    }
}
/// The submenu an entry such as `">Export"` names.
pub fn submenu(entry: &str) -> Option<&'static Menu> {
    let title = entry.strip_prefix('>')?;
    SUBMENUS.iter().find(|menu| menu.title == title)
}
/// Submenus, named in a menu by `">Title"`. Their items drop the title
/// from their labels ("Export FLIRT signatures…" reads "FLIRT signatures…"
/// under Export), which the palette and shortcut editor keep.
pub const SUBMENUS: &[Menu] = &[Menu {
    title: "Export",
    commands: &["kirin.export-flirt", "kirin.export-fid"],
}];
/// Empty IDs separate command groups; `">Title"` places a submenu. These IDs also drive the command palette.
pub const MENUS: &[Menu] = &[
    Menu {
        title: "File",
        commands: &[
            "kirin.new-window",
            "kirin.open-project",
            "kirin.import",
            "",
            "kirin.save",
            "kirin.save-as",
            "kirin.close-project",
            "",
            ">Export",
            "",
            "kirin.close-tab",
            "kirin.close-window",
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
            "",
            "kirin.copy-address",
            "",
            "kirin.preferences",
        ],
    },
    Menu {
        title: "View",
        commands: &[
            "kirin.program-view",
            "kirin.inventory",
            "kirin.context",
            "kirin.decompiler",
            "",
            "kirin.toggle-graph",
            "kirin.toggle-fullscreen",
            "",
            "kirin.memory-blocks",
            "kirin.types",
            "kirin.strings",
            "",
            "kirin.move-panel",
            "kirin.detach-panel",
            "kirin.reset-layout",
            "kirin.restore-layout",
            "kirin.next-tab",
            "kirin.previous-tab",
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
            "kirin.find",
            "",
            "kirin.references",
            "kirin.follow-target",
            "kirin.show-decompiler",
            "",
            "kirin.function-start",
            "kirin.next-function",
            "kirin.previous-function",
            "kirin.next-block",
            "kirin.previous-block",
            "",
            "kirin.next-unclassified",
            "kirin.next-data",
            "kirin.next-code",
        ],
    },
    Menu {
        title: "Analysis",
        commands: &[
            "kirin.analyze",
            "kirin.cancel-analysis",
            "",
            "kirin.disassemble",
            "kirin.disassemble-arm",
            "kirin.disassemble-thumb",
            "kirin.define-cycle",
            "kirin.define-string",
            "kirin.define-array",
            "kirin.define-data",
            "kirin.undefine",
            "kirin.restore-classification",
            "",
            "kirin.create-function",
            "kirin.edit-function",
            "kirin.edit-signature",
            "kirin.edit-function-comment",
            "kirin.delete-function",
        ],
    },
    Menu {
        title: "Help",
        commands: &["kirin.shortcuts", "kirin.show-logs", "", "kirin.about"],
    },
];

/// Keys of the program listing that are not commands, for the shortcut sheet.
/// The program panel binds them; keep the two in step. The command key is
/// the platform's (`secondary`), Ctrl+Home and Ctrl+End are Ctrl everywhere.
pub fn listing_keys() -> Vec<(String, &'static str)> {
    let command = crate::keybindings::COMMAND_KEY;
    vec![
        (
            "← → ↑ ↓".into(),
            "Move the cursor: by byte in unclassified rows, by item elsewhere",
        ),
        ("Home / End".into(), "Start or end of the row"),
        (
            "Ctrl+Home / Ctrl+End".into(),
            "Start or end of the memory region",
        ),
        ("PageUp / PageDown".into(), "Move a screen"),
        ("Shift + any of these".into(), "Extend the selection"),
        ("Escape".into(), "Clear the selection; with none, go back"),
        (format!("{command}C"), "Copy the selection"),
        (
            format!("{command}= / {command}- / {command}0, {command}wheel"),
            "Zoom in, out, or back to 100%, keeping the cursor row (or the row under the pointer) in place",
        ),
        (
            format!("Double-click or {command}click a target"),
            "Follow an operand or stored pointer",
        ),
        (
            "Right or double-click".into(),
            "Expand collapsed padding; Right also expands a collapsed array",
        ),
    ]
}

pub fn builtins() -> Registry {
    let mut registry = Registry::default();
    // Shortcuts come from `keybindings::DEFAULTS`, the one table of them.
    for (id, label, description, shortcut, capability) in [
        (
            "kirin.next-tab",
            "Next tab",
            "Show the next tab of the focused group",
            None,
            Some("layout"),
        ),
        (
            "kirin.previous-tab",
            "Previous tab",
            "Show the previous tab of the focused group",
            None,
            Some("layout"),
        ),
        (
            "kirin.close-tab",
            "Close tab",
            "Close the focused group's tab, asking about unsaved changes when it is a project's last view",
            None,
            Some("layout"),
        ),
        (
            "kirin.tab-1",
            "Go to tab 1",
            "Show the first tab of the focused group",
            None,
            Some("layout"),
        ),
        (
            "kirin.tab-2",
            "Go to tab 2",
            "Show the second tab of the focused group",
            None,
            Some("layout"),
        ),
        (
            "kirin.tab-3",
            "Go to tab 3",
            "Show the third tab of the focused group",
            None,
            Some("layout"),
        ),
        (
            "kirin.tab-4",
            "Go to tab 4",
            "Show the fourth tab of the focused group",
            None,
            Some("layout"),
        ),
        (
            "kirin.tab-5",
            "Go to tab 5",
            "Show the fifth tab of the focused group",
            None,
            Some("layout"),
        ),
        (
            "kirin.tab-6",
            "Go to tab 6",
            "Show the sixth tab of the focused group",
            None,
            Some("layout"),
        ),
        (
            "kirin.tab-7",
            "Go to tab 7",
            "Show the seventh tab of the focused group",
            None,
            Some("layout"),
        ),
        (
            "kirin.tab-8",
            "Go to tab 8",
            "Show the eighth tab of the focused group",
            None,
            Some("layout"),
        ),
        (
            "kirin.tab-9",
            "Go to last tab",
            "Show the last tab of the focused group",
            None,
            Some("layout"),
        ),
        (
            "kirin.show-logs",
            "Show logs",
            "Open the folder with Kirin's log and crash reports",
            None,
            None,
        ),
        (
            "kirin.about",
            "About Kirin",
            "Application version and backend information",
            None,
            None,
        ),
        (
            "kirin.shortcuts",
            "Keyboard shortcuts",
            "Every keyboard shortcut, by menu",
            None,
            None,
        ),
        (
            "kirin.memory-blocks",
            "Memory regions…",
            "View and edit the program's memory regions",
            None,
            Some("knowledge"),
        ),
        (
            "kirin.strings",
            "Strings…",
            "List every string in the program, filterable and sortable",
            None,
            Some("program"),
        ),
        (
            "kirin.types",
            "Types…",
            "Define and edit the program's structures, unions, enumerations and typedefs",
            None,
            Some("knowledge"),
        ),
        (
            "kirin.preferences",
            "Preferences",
            "Configure application display preferences",
            None,
            None,
        ),
        (
            "kirin.disassemble",
            "Disassemble",
            "Decode code from the cursor along its flow, or interpret the selected bytes as code",
            None,
            Some("knowledge"),
        ),
        (
            "kirin.disassemble-arm",
            "Disassemble as ARM",
            "Decode ARM code from the cursor along its flow",
            None,
            Some("knowledge"),
        ),
        (
            "kirin.disassemble-thumb",
            "Disassemble as Thumb",
            "Decode Thumb code from the cursor along its flow",
            None,
            Some("knowledge"),
        ),
        (
            "kirin.define-data",
            "Change type…",
            "Set the type of the data at the cursor or selection: integers, pointers, strings, arrays or your types",
            None,
            Some("knowledge"),
        ),
        (
            "kirin.next-unclassified",
            "Next unclassified bytes",
            "Jump to the next bytes that are neither code nor data",
            None,
            Some("program"),
        ),
        (
            "kirin.next-data",
            "Next data",
            "Jump to the next defined data item",
            None,
            Some("program"),
        ),
        (
            "kirin.next-code",
            "Next code",
            "Jump to the start of the next run of instructions",
            None,
            Some("program"),
        ),
        (
            "kirin.create-function",
            "Create function",
            "Start a function at the cursor, disassembling along its flow",
            None,
            Some("knowledge"),
        ),
        (
            "kirin.edit-function",
            "Edit function…",
            "Change the name, end, return behaviour or instruction set of the function at the cursor",
            None,
            Some("knowledge"),
        ),
        (
            "kirin.delete-function",
            "Delete function",
            "Remove the function at the cursor; its code stays",
            None,
            Some("knowledge"),
        ),
        (
            "kirin.define-cycle",
            "Define integer",
            "Define an integer at the cursor; again to cycle u8, u16, u32 and u64",
            None,
            Some("knowledge"),
        ),
        (
            "kirin.define-cycle-back",
            "Define integer (smaller)",
            "Cycle the integer at the cursor through u64, u32, u16 and u8",
            None,
            Some("knowledge"),
        ),
        (
            "kirin.define-string",
            "Define string",
            "Define an ASCII string at the cursor, ending at its terminator",
            None,
            Some("knowledge"),
        ),
        (
            "kirin.define-array",
            "Define array…",
            "Make an array of the item at the cursor, sized to the selection or the next item",
            None,
            Some("knowledge"),
        ),
        (
            "kirin.undefine",
            "Undefine",
            "Remove code or data interpretation from the selection; bytes are kept",
            None,
            Some("knowledge"),
        ),
        (
            "kirin.restore-classification",
            "Restore automatic analysis",
            "Remove manual code or data classification from the selection",
            None,
            Some("knowledge"),
        ),
        (
            "kirin.references",
            "Show references…",
            "Choose an incoming or outgoing reference at the selection",
            None,
            Some("program"),
        ),
        (
            "kirin.function-start",
            "Go to function start",
            "Jump to the containing function entry",
            None,
            Some("program"),
        ),
        (
            "kirin.next-function",
            "Next function",
            "Jump to the next function by address",
            None,
            Some("program"),
        ),
        (
            "kirin.previous-function",
            "Previous function",
            "Jump to the function before the containing function",
            None,
            Some("program"),
        ),
        (
            "kirin.next-block",
            "Next basic block",
            "Jump to the next block in the containing function",
            None,
            Some("program"),
        ),
        (
            "kirin.previous-block",
            "Previous basic block",
            "Jump to the previous block in the containing function",
            None,
            Some("program"),
        ),
        (
            "kirin.follow-target",
            "Follow target",
            "Follow the direct reference at the selected instruction",
            None,
            Some("program"),
        ),
        (
            "kirin.back",
            "Back",
            "Return to the previous navigation location",
            None,
            Some("program"),
        ),
        (
            "kirin.forward",
            "Forward",
            "Return to the next navigation location",
            None,
            Some("program"),
        ),
        (
            "kirin.open-project",
            "Open project…",
            "Open a saved Kirin project",
            None,
            None,
        ),
        (
            "kirin.import",
            "Import binary…",
            "Analyze an executable, object file or headerless firmware image, in this window's project or a new one",
            None,
            None,
        ),
        (
            "kirin.new-window",
            "New window",
            "Open another window, for another project",
            None,
            None,
        ),
        (
            "kirin.close-window",
            "Close window",
            "Close this window and its project, asking about unsaved changes",
            None,
            None,
        ),
        (
            "kirin.save",
            "Save project",
            "Save this window's project",
            None,
            Some("program"),
        ),
        (
            "kirin.save-as",
            "Save project as…",
            "Save the active program's project to a new file",
            None,
            Some("program"),
        ),
        (
            "kirin.export-flirt",
            "Export FLIRT signatures…",
            "Write the active program's named functions as a FLIRT .sig file",
            None,
            Some("program"),
        ),
        (
            "kirin.export-fid",
            "Export Function ID database…",
            "Write the active program's named functions as a Function ID .fid database",
            None,
            Some("program"),
        ),
        (
            "kirin.close-project",
            "Close project",
            "Close this window's project, keeping the window open",
            None,
            Some("program"),
        ),
        (
            "kirin.import-raw",
            "Import as raw binary…",
            "Choose the processor, load address and memory regions yourself, even for a file with headers",
            None,
            None,
        ),
        (
            "kirin.cancel-analysis",
            "Cancel analysis",
            "Stop analyzing the current program, or importing the pending file",
            None,
            Some("analysis"),
        ),
        (
            "kirin.analyze",
            "Analyze program…",
            "Choose how to analyze the current program (debug info, library signatures, discovery) and run its analysis",
            None,
            Some("program"),
        ),
        (
            "kirin.move-panel",
            "Move panel…",
            "Join another panel's tab group or split left, right, above, or below it",
            None,
            Some("movable-panel"),
        ),
        (
            "kirin.detach-panel",
            "Detach panel",
            "Move the focused panel into a window of its own, or a detached one back to its main window",
            None,
            Some("layout"),
        ),
        (
            "kirin.reset-layout",
            "Reset layout",
            "Restore the default panels and keep the previous layout for recovery",
            None,
            Some("layout"),
        ),
        (
            "kirin.restore-layout",
            "Restore previous layout",
            "Undo the last layout reset",
            None,
            Some("previous-layout"),
        ),
        (
            "kirin.show-decompiler",
            "Show decompiler",
            "Show and focus the decompiler, which shows the cursor's function; opens one when the window has none",
            None,
            Some("program"),
        ),
        (
            "kirin.decompiler",
            "Decompiler",
            "Add a decompiler panel following the active program view",
            None,
            Some("layout"),
        ),
        (
            "kirin.find",
            "Go to or find in program…",
            "Go to an address, symbol or offset (name+10, +20), or find functions, strings and annotations",
            None,
            Some("program"),
        ),
        (
            "kirin.commands",
            "Command palette…",
            "Search available commands and their shortcuts",
            None,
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
            "kirin.inventory",
            "Inventory",
            "Add an Inventory panel: functions, data, types and memory regions",
            None,
            Some("layout"),
        ),
        (
            "kirin.context",
            "Context",
            "Add a Context panel: the selection's details and references",
            None,
            Some("layout"),
        ),
        (
            "kirin.program-view",
            "Program view",
            "Add another view of the active program, with its own selection, history and viewport",
            None,
            Some("program"),
        ),
        (
            "kirin.quit",
            "Quit",
            "Close Kirin, asking about unsaved projects",
            None,
            None,
        ),
        (
            "kirin.edit-name",
            "Rename…",
            "Name the selected address. Analysis names are kept",
            None,
            Some("knowledge"),
        ),
        (
            "kirin.edit-comment",
            "Edit comment…",
            "Edit the user comment at the selected address",
            None,
            Some("knowledge"),
        ),
        (
            "kirin.edit-function-comment",
            "Edit function comment…",
            "Edit the comment describing the containing function",
            None,
            Some("knowledge"),
        ),
        (
            "kirin.edit-signature",
            "Edit signature…",
            "Set the return type and parameters of the function at the cursor",
            None,
            Some("knowledge"),
        ),
        (
            "kirin.toggle-fullscreen",
            "Fullscreen",
            "Fill the screen with this window, or return it to its size",
            None,
            None,
        ),
        (
            "kirin.toggle-graph",
            "Graph view",
            "Switch the program view between its linear listing and the function's graph",
            None,
            Some("program"),
        ),
        (
            "kirin.undo-knowledge",
            "Undo project edit",
            "Undo the last project edit, including labels, comments and range changes",
            None,
            Some("undo-knowledge"),
        ),
        (
            "kirin.redo-knowledge",
            "Redo project edit",
            "Restore the last undone project edit",
            None,
            Some("redo-knowledge"),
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
    for command in registry.commands.values_mut() {
        command.shortcut = crate::keybindings::Keybindings::default()
            .first(&command.id)
            .map(|key| crate::keybindings::display(&key));
    }
    for (type_id, title, command, placement, minimum_size) in [
        (
            "kirin.program",
            "Program",
            "kirin.import",
            "center",
            [320., 240.],
        ),
        (
            "kirin.decompiler",
            "Decompiler",
            "kirin.decompiler",
            "center",
            [280., 200.],
        ),
        (
            "kirin.companion",
            "Inventory / Context",
            "kirin.inventory",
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
                binding_modes: if type_id == "kirin.companion" || type_id == "kirin.decompiler" {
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
            for entry in menu.commands.iter().filter(|e| e.starts_with('>')) {
                assert!(
                    super::submenu(entry).is_some(),
                    "{} names {entry}",
                    menu.title
                );
            }
            for id in menu.ids() {
                assert!(
                    registry.commands.contains_key(id),
                    "{} references {id}",
                    menu.title
                );
                assert!(seen.insert(id), "Repeated menu command {id}");
            }
        }
    }

    /// GPUI Kit makes a menu of more than 20 entries (separators count)
    /// scrollable, and a scrollable menu opens scrolled to its checked item,
    /// as a picker does: the View menu opened scrolled to Graph view.
    #[test]
    fn menus_stay_short_enough_not_to_scroll() {
        for menu in super::MENUS.iter().chain(super::SUBMENUS) {
            assert!(
                menu.commands.len() <= 20,
                "{} has {} entries",
                menu.title,
                menu.commands.len()
            );
        }
    }
}
