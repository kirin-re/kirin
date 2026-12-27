//! Built-in commands and menus.
//!
//! A [`Command`] is plain data. Built-in commands are statics. Code refers to them as
//! `commands::SAVE`, so a misspelled command does not compile. The desktop host registers a handler
//! for each command and checks each [`Requirement`] against its windows.

use std::borrow::Cow;

//
// MARK: Command model
//

/// Command that menus, the command palette, keybindings, and other hosts can run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Command {
    /// Stable namespaced ID (e.g. `kirin.save`). Keybinding overrides are keyed by it.
    ///
    /// The label and description are the message `command-<name>` of `locales/*/commands.ftl`,
    /// where `<name>` is the ID without `kirin.`.
    pub id: Cow<'static, str>,

    /// Conditions that must hold before the command can run. The first unmet condition is reported
    /// as the reason.
    pub requires: &'static [Requirement],

    /// Window that the command acts on. See [`Target`].
    pub target: Target,

    /// If true, the command closes views. The host refuses to run it while a decompiler edit is
    /// unsaved.
    pub discards_edits: bool,

    /// Label and summary of a command that is not built in, such as one of an extension. Built-in
    /// commands have `None` and take their text from the message catalog.
    pub provided: Option<std::sync::Arc<ProvidedText>>,
}

/// Text of a command that does not come from Kirin's message catalog.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProvidedText {
    pub label: String,
    /// One-line summary that the command palette shows.
    pub description: String,
}

/// Condition that must hold for a command to run.
///
/// Each condition checks the window where the command runs and its active program view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Requirement {
    /// A program is open in the workspace with a loaded context.
    Program,

    /// The window has a panel that can be moved.
    MovablePanel,

    /// The window has a previous layout to restore.
    PreviousLayout,

    /// An import or an analysis of the active program is running.
    ImportOrAnalysis,

    /// The active program's project can be edited.
    Knowledge,

    /// The active program's project has an edit to undo.
    Undo,

    /// The active program's project has an edit to redo.
    Redo,

    /// The cursor is inside a known function.
    InFunction,

    /// One or more byte ranges are selected in the active program view.
    Selection,

    /// The active program is a raw image with per-function instruction sets.
    ///
    /// Unlike the other conditions, this one hides a command instead of disabling it when the
    /// condition does not hold.
    ArmRawImage,
}

/// Window that a command acts on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    /// Window where the command was run.
    Window,

    /// Main window. A detached window passes the command to it.
    MainWindow,

    /// Main window that was focused last. The command uses it even when it is run in a window
    /// without a workspace (e.g. Preferences or a form).
    Application,
}

impl Command {
    /// Returns the text that menus, the command palette, and the shortcut editor show and search.
    pub fn label(&self) -> String {
        match &self.provided {
            Some(text) => text.label.clone(),
            None => tr!(&self.message("")),
        }
    }

    /// Returns the one-line summary that the command palette shows and the shortcut editor
    /// searches.
    pub fn description(&self) -> String {
        match &self.provided {
            Some(text) => text.description.clone(),
            None => tr!(&self.message(".description")),
        }
    }

    /// Returns the label of the command in a submenu, which leaves out the title of the submenu.
    ///
    /// For example, "Export FLIRT signatures…" reads "FLIRT signatures…" under Export. A command
    /// outside a submenu has no short label. A provided command uses its label.
    pub fn submenu_label(&self) -> String {
        match &self.provided {
            Some(text) => text.label.clone(),
            None => tr!(&self.message(".submenu")),
        }
    }

    // Returns the command's message ID followed by `attribute`.
    fn message(&self, attribute: &str) -> String {
        let name = self.id.strip_prefix("kirin.").unwrap_or(&self.id);
        format!("command-{name}{attribute}")
    }

    /// Returns `true` if the command is hidden when `requirement` does not hold.
    pub fn hidden_unless(&self, requirement: Requirement) -> bool {
        requirement == Requirement::ArmRawImage && self.requires.contains(&requirement)
    }

    const fn for_application(mut self) -> Self {
        self.target = Target::Application;
        self
    }

    const fn for_main_window(mut self) -> Self {
        self.target = Target::MainWindow;
        self
    }

    const fn discarding_edits(mut self) -> Self {
        self.discards_edits = true;
        self
    }
}

const fn builtin(id: &'static str, requires: &'static [Requirement]) -> Command {
    Command {
        id: Cow::Borrowed(id),
        requires,
        target: Target::Window,
        discards_edits: false,
        provided: None,
    }
}

//
// MARK: Builtins
//

// Shortcuts are defined only in `keybindings::DEFAULTS`.
/// Command that shows the tab after the current one in the focused group.
pub static NEXT_TAB: Command = builtin("kirin.next-tab", &[Requirement::MovablePanel]);
/// Command that shows the tab before the current one in the focused group.
pub static PREVIOUS_TAB: Command = builtin("kirin.previous-tab", &[Requirement::MovablePanel]);
/// Command that opens the new-tab menu of the focused tab group.
pub static NEW_TAB: Command = builtin("kirin.new-tab", &[]);
/// Command that closes the tab of the focused group. Prompts about unsaved changes on the last
/// view of a project.
pub static CLOSE_TAB: Command = builtin("kirin.close-tab", &[Requirement::MovablePanel]);
/// Command that shows the first tab of the focused group.
pub static TAB_1: Command = builtin("kirin.tab-1", &[Requirement::MovablePanel]);
/// Command that shows the second tab of the focused group.
pub static TAB_2: Command = builtin("kirin.tab-2", &[Requirement::MovablePanel]);
/// Command that shows the third tab of the focused group.
pub static TAB_3: Command = builtin("kirin.tab-3", &[Requirement::MovablePanel]);
/// Command that shows the fourth tab of the focused group.
pub static TAB_4: Command = builtin("kirin.tab-4", &[Requirement::MovablePanel]);
/// Command that shows the fifth tab of the focused group.
pub static TAB_5: Command = builtin("kirin.tab-5", &[Requirement::MovablePanel]);
/// Command that shows the sixth tab of the focused group.
pub static TAB_6: Command = builtin("kirin.tab-6", &[Requirement::MovablePanel]);
/// Command that shows the seventh tab of the focused group.
pub static TAB_7: Command = builtin("kirin.tab-7", &[Requirement::MovablePanel]);
/// Command that shows the eighth tab of the focused group.
pub static TAB_8: Command = builtin("kirin.tab-8", &[Requirement::MovablePanel]);
/// Command that shows the last tab of the focused group.
pub static TAB_9: Command = builtin("kirin.tab-9", &[Requirement::MovablePanel]);
/// Command that opens the folder with Kirin's logs and crash reports.
pub static SHOW_LOGS: Command = builtin("kirin.show-logs", &[]).for_application();
/// Command that opens the About window.
pub static ABOUT: Command = builtin("kirin.about", &[]).for_application();
/// Command that opens the list of keyboard shortcuts grouped by menu.
pub static SHORTCUTS: Command = builtin("kirin.shortcuts", &[]).for_application();
/// Command that opens the program's memory regions window.
pub static MEMORY_BLOCKS: Command = builtin("kirin.memory-blocks", &[Requirement::Knowledge]);
/// Command that opens the window listing the program's strings.
pub static STRINGS: Command = builtin("kirin.strings", &[Requirement::Program]);
/// Command that opens the window for defining and editing the program's types.
pub static TYPES: Command = builtin("kirin.types", &[Requirement::Knowledge]);
/// Command that opens the Preferences window.
pub static PREFERENCES: Command = builtin("kirin.preferences", &[]).for_application();
/// Command that decodes code from the cursor, or decodes the selected bytes as code.
pub static DISASSEMBLE: Command = builtin("kirin.disassemble", &[Requirement::Knowledge]);
/// Command that decodes ARM code from the cursor along its flow.
pub static DISASSEMBLE_ARM: Command = builtin(
    "kirin.disassemble-arm",
    &[Requirement::ArmRawImage, Requirement::Knowledge],
);
/// Command that decodes Thumb code from the cursor along its flow.
pub static DISASSEMBLE_THUMB: Command = builtin(
    "kirin.disassemble-thumb",
    &[Requirement::ArmRawImage, Requirement::Knowledge],
);
/// Command that sets the type of the data at the cursor or in the selection.
pub static DEFINE_DATA: Command = builtin("kirin.define-data", &[Requirement::Knowledge]);
/// Command that jumps to the next bytes that are neither code nor data.
pub static NEXT_UNCLASSIFIED: Command = builtin("kirin.next-unclassified", &[Requirement::Program]);
/// Command that jumps to the next defined data item.
pub static NEXT_DATA: Command = builtin("kirin.next-data", &[Requirement::Program]);
/// Command that jumps to the start of the next run of instructions.
pub static NEXT_CODE: Command = builtin("kirin.next-code", &[Requirement::Program]);
/// Command that starts a function at the cursor and decodes along its flow.
pub static CREATE_FUNCTION: Command = builtin("kirin.create-function", &[Requirement::Knowledge]);
/// Command that edits the name, signature, end, and other details of a function.
pub static EDIT_FUNCTION: Command = builtin("kirin.edit-function", &[Requirement::Knowledge]);
/// Command that removes the function at the cursor and keeps its code.
pub static DELETE_FUNCTION: Command = builtin("kirin.delete-function", &[Requirement::Knowledge]);
/// Command that defines an integer at the cursor and cycles its size upward.
pub static DEFINE_CYCLE: Command = builtin("kirin.define-cycle", &[Requirement::Knowledge]);
/// Command that cycles the integer at the cursor to a smaller size.
pub static DEFINE_CYCLE_BACK: Command =
    builtin("kirin.define-cycle-back", &[Requirement::Knowledge]);
/// Command that defines an ASCII string at the cursor through its terminator.
pub static DEFINE_STRING: Command = builtin("kirin.define-string", &[Requirement::Knowledge]);
/// Command that makes an array of the item at the cursor.
pub static DEFINE_ARRAY: Command = builtin("kirin.define-array", &[Requirement::Knowledge]);
/// Command that removes code or data interpretation from the selection.
pub static UNDEFINE: Command = builtin("kirin.undefine", &[Requirement::Knowledge]);
/// Command that removes manual code or data classification from the selection.
pub static RESTORE_CLASSIFICATION: Command =
    builtin("kirin.restore-classification", &[Requirement::Knowledge]);
/// Command that lists the incoming or outgoing references at the selection.
pub static REFERENCES: Command = builtin("kirin.references", &[Requirement::Program]);
/// Command that jumps to the entry of the function that contains the cursor.
pub static FUNCTION_START: Command = builtin("kirin.function-start", &[Requirement::Program]);
/// Command that jumps to the next function by address.
pub static NEXT_FUNCTION: Command = builtin("kirin.next-function", &[Requirement::Program]);
/// Command that jumps to the function before the cursor's function.
pub static PREVIOUS_FUNCTION: Command = builtin("kirin.previous-function", &[Requirement::Program]);
/// Command that jumps to the next basic block of the function that contains the cursor.
pub static NEXT_BLOCK: Command = builtin("kirin.next-block", &[Requirement::Program]);
/// Command that jumps to the previous basic block of the function that contains the cursor.
pub static PREVIOUS_BLOCK: Command = builtin("kirin.previous-block", &[Requirement::Program]);
/// Command that follows the direct reference of the selected instruction.
pub static FOLLOW_TARGET: Command = builtin("kirin.follow-target", &[Requirement::Program]);
/// Command that returns to the previous navigation location.
pub static BACK: Command = builtin("kirin.back", &[Requirement::Program]);
/// Command that returns to the next navigation location.
pub static FORWARD: Command = builtin("kirin.forward", &[Requirement::Program]);
/// Command that opens a saved Kirin project.
pub static OPEN_PROJECT: Command = builtin("kirin.open-project", &[]).for_application();
/// Command that analyzes an executable, object file, or firmware image.
pub static IMPORT: Command = builtin("kirin.import", &[]).for_application();
/// Command that opens another window for another project.
pub static NEW_WINDOW: Command = builtin("kirin.new-window", &[]).for_application();
/// Command that closes the window and its project, prompting about unsaved changes first.
pub static CLOSE_WINDOW: Command = builtin("kirin.close-window", &[]);
/// Command that saves the window's project.
pub static SAVE: Command = builtin("kirin.save", &[Requirement::Program]);
/// Command that saves the active program's project to a new file.
pub static SAVE_AS: Command = builtin("kirin.save-as", &[Requirement::Program]);
/// Command that writes the active program's binary bytes to a file.
pub static EXPORT_PROGRAM: Command = builtin("kirin.export-program", &[Requirement::Program]);
/// Command that writes the named functions of the active program as a FLIRT file.
pub static EXPORT_FLIRT: Command = builtin("kirin.export-flirt", &[Requirement::Program]);
/// Command that writes the named functions of the active program as a Function ID file.
pub static EXPORT_FID: Command = builtin("kirin.export-fid", &[Requirement::Program]);
/// Command that closes the window's project while keeping the window open.
pub static CLOSE_PROJECT: Command = builtin("kirin.close-project", &[Requirement::Program]);
/// Command that imports a file as a raw binary with a chosen processor and regions.
pub static IMPORT_RAW: Command = builtin("kirin.import-raw", &[]).for_application();
/// Command that stops the analysis of the current program or the pending import.
pub static CANCEL_ANALYSIS: Command =
    builtin("kirin.cancel-analysis", &[Requirement::ImportOrAnalysis]);
/// Command that opens the Extensions management window.
pub static MANAGE_EXTENSIONS: Command = builtin("kirin.manage-extensions", &[]).for_application();
/// Command that reloads every installed extension without restarting Kirin.
pub static RELOAD_EXTENSIONS: Command = builtin("kirin.reload-extensions", &[]).for_application();
/// Command that stops the extension command that is running.
pub static CANCEL_EXTENSION: Command = builtin("kirin.cancel-extension", &[]).for_application();
/// Command that chooses how to analyze the active program and runs the analysis.
pub static ANALYZE: Command = builtin("kirin.analyze", &[Requirement::Program]);
/// Command that moves a panel into another panel's tab group or beside it.
pub static MOVE_PANEL: Command =
    builtin("kirin.move-panel", &[Requirement::MovablePanel]).for_main_window();
/// Command that moves the focused panel into a window of its own, or back.
pub static DETACH_PANEL: Command = builtin("kirin.detach-panel", &[Requirement::MovablePanel]);
/// Command that restores the default panels and keeps the previous layout.
pub static RESET_LAYOUT: Command = builtin("kirin.reset-layout", &[])
    .for_main_window()
    .discarding_edits();
/// Command that undoes the last layout reset.
pub static RESTORE_LAYOUT: Command =
    builtin("kirin.restore-layout", &[Requirement::PreviousLayout])
        .for_main_window()
        .discarding_edits();
/// Command that shows and focuses the decompiler. It opens a decompiler if there is none.
pub static SHOW_DECOMPILER: Command =
    builtin("kirin.show-decompiler", &[Requirement::Program]).for_main_window();
/// Command that adds a decompiler panel that follows the active program view.
pub static DECOMPILER: Command =
    builtin("kirin.decompiler", &[Requirement::Program]).for_main_window();
/// Command that goes to an address or symbol, or finds functions, strings, and annotations.
pub static FIND: Command = builtin("kirin.find", &[Requirement::Program]);
/// Command that opens the command palette.
pub static COMMANDS: Command = builtin("kirin.commands", &[]);
/// Command that copies the selected virtual address.
pub static COPY_ADDRESS: Command = builtin("kirin.copy-address", &[Requirement::Program]);
/// Command that adds an Inventory panel.
pub static INVENTORY: Command =
    builtin("kirin.inventory", &[Requirement::Program]).for_main_window();
/// Command that adds a Context panel with the details of the selection.
pub static CONTEXT: Command = builtin("kirin.context", &[Requirement::Program]).for_main_window();
/// Command that adds a Stack frame panel showing the current function's stack layout.
pub static STACK_FRAME: Command =
    builtin("kirin.stack-frame", &[Requirement::Program]).for_main_window();
/// Command that adds a Call graph panel showing callers and callees of the current function.
pub static CALL_GRAPH: Command =
    builtin("kirin.call-graph", &[Requirement::Program]).for_main_window();
/// Command that adds a References panel.
pub static REFERENCES_PANEL: Command =
    builtin("kirin.references-panel", &[Requirement::Program]).for_main_window();
/// Command that opens or focuses the embedded Terminal panel.
pub static TERMINAL: Command = builtin("kirin.terminal", &[]).for_main_window();
/// Command that adds another view of the active program with its own selection and viewport.
pub static PROGRAM_VIEW: Command =
    builtin("kirin.program-view", &[Requirement::Program]).for_main_window();
/// Command that closes Kirin, prompting about unsaved projects first.
pub static QUIT: Command = builtin("kirin.quit", &[])
    .for_application()
    .discarding_edits();
/// Command that sets the name of the selected address.
pub static EDIT_NAME: Command = builtin("kirin.edit-name", &[Requirement::Knowledge]);
/// Command that edits the user comment at the selected address.
pub static EDIT_COMMENT: Command = builtin("kirin.edit-comment", &[Requirement::Knowledge]);
/// Command that edits the comment of the function that contains the cursor.
pub static EDIT_FUNCTION_COMMENT: Command = builtin(
    "kirin.edit-function-comment",
    &[Requirement::InFunction, Requirement::Knowledge],
);
/// Command that makes the window fill the screen, or restores its previous size.
pub static TOGGLE_FULLSCREEN: Command = builtin("kirin.toggle-fullscreen", &[]);
/// Command that switches the program view between listing and graph.
pub static TOGGLE_GRAPH: Command = builtin("kirin.toggle-graph", &[Requirement::Program]);
/// Command that undoes the last project edit, including labels, comments, and range changes.
pub static UNDO_KNOWLEDGE: Command = builtin(
    "kirin.undo-knowledge",
    &[Requirement::Knowledge, Requirement::Undo],
);
/// Command that restores the last undone project edit.
pub static REDO_KNOWLEDGE: Command = builtin(
    "kirin.redo-knowledge",
    &[Requirement::Knowledge, Requirement::Redo],
);

/// Every built-in command.
pub static BUILTINS: &[&Command] = &[
    &NEXT_TAB,
    &PREVIOUS_TAB,
    &NEW_TAB,
    &CLOSE_TAB,
    &TAB_1,
    &TAB_2,
    &TAB_3,
    &TAB_4,
    &TAB_5,
    &TAB_6,
    &TAB_7,
    &TAB_8,
    &TAB_9,
    &SHOW_LOGS,
    &ABOUT,
    &SHORTCUTS,
    &MEMORY_BLOCKS,
    &STRINGS,
    &TYPES,
    &PREFERENCES,
    &DISASSEMBLE,
    &DISASSEMBLE_ARM,
    &DISASSEMBLE_THUMB,
    &DEFINE_DATA,
    &NEXT_UNCLASSIFIED,
    &NEXT_DATA,
    &NEXT_CODE,
    &CREATE_FUNCTION,
    &EDIT_FUNCTION,
    &DELETE_FUNCTION,
    &DEFINE_CYCLE,
    &DEFINE_CYCLE_BACK,
    &DEFINE_STRING,
    &DEFINE_ARRAY,
    &UNDEFINE,
    &RESTORE_CLASSIFICATION,
    &REFERENCES,
    &FUNCTION_START,
    &NEXT_FUNCTION,
    &PREVIOUS_FUNCTION,
    &NEXT_BLOCK,
    &PREVIOUS_BLOCK,
    &FOLLOW_TARGET,
    &BACK,
    &FORWARD,
    &OPEN_PROJECT,
    &IMPORT,
    &NEW_WINDOW,
    &CLOSE_WINDOW,
    &SAVE,
    &SAVE_AS,
    &EXPORT_PROGRAM,
    &EXPORT_FLIRT,
    &EXPORT_FID,
    &CLOSE_PROJECT,
    &IMPORT_RAW,
    &CANCEL_ANALYSIS,
    &MANAGE_EXTENSIONS,
    &RELOAD_EXTENSIONS,
    &CANCEL_EXTENSION,
    &ANALYZE,
    &MOVE_PANEL,
    &DETACH_PANEL,
    &RESET_LAYOUT,
    &RESTORE_LAYOUT,
    &SHOW_DECOMPILER,
    &DECOMPILER,
    &FIND,
    &COMMANDS,
    &COPY_ADDRESS,
    &INVENTORY,
    &CONTEXT,
    &STACK_FRAME,
    &CALL_GRAPH,
    &REFERENCES_PANEL,
    &TERMINAL,
    &PROGRAM_VIEW,
    &QUIT,
    &EDIT_NAME,
    &EDIT_COMMENT,
    &EDIT_FUNCTION_COMMENT,
    &TOGGLE_FULLSCREEN,
    &TOGGLE_GRAPH,
    &UNDO_KNOWLEDGE,
    &REDO_KNOWLEDGE,
];

//
// MARK: Menus
//

/// Titled group of commands and submenus that a desktop host shows as a menu.
///
/// The application defines the menu layout, and each desktop host draws the menus with its own
/// widgets.
#[derive(Debug, PartialEq, Eq)]
pub struct Menu {
    /// Message ID for the menu's title (e.g. `menu-file`).
    pub title: &'static str,

    /// Items of the menu in display order.
    pub entries: &'static [Entry],
}

/// Entry of a [`Menu`].
#[derive(Debug, PartialEq, Eq)]
pub enum Entry {
    /// Command shown as one item of the menu.
    Command(&'static Command),

    /// Line between two groups of commands.
    Separator,

    /// Submenu. Its items show [`Command::submenu_label`]. The palette and the shortcut editor show
    /// the full label.
    Submenu(&'static Menu),

    /// Submenu listing recently opened projects.
    Recent,

    /// Submenu listing each program in the current project to export its binary.
    ExportPrograms,
}

impl Menu {
    /// Returns the menu's title in the interface language.
    pub fn title(&self) -> String {
        tr!(self.title)
    }

    /// Returns the commands of the menu and its submenus in display order.
    pub fn commands(&self) -> Vec<&'static Command> {
        self.entries
            .iter()
            .flat_map(|entry| match entry {
                Entry::Command(command) => vec![*command],
                Entry::Separator | Entry::Recent | Entry::ExportPrograms => vec![],
                Entry::Submenu(menu) => menu.commands(),
            })
            .collect()
    }
}

/// Export submenu of the File menu.
pub static EXPORT_MENU: Menu = Menu {
    title: "menu-export",
    entries: &[
        Entry::ExportPrograms,
        Entry::Command(&EXPORT_FLIRT),
        Entry::Command(&EXPORT_FID),
    ],
};

/// Top-level menus. The menubar shows them in this order.
pub static MENUS: &[Menu] = &[
    Menu {
        title: "menu-file",
        entries: &[
            Entry::Command(&NEW_WINDOW),
            Entry::Command(&OPEN_PROJECT),
            Entry::Recent,
            Entry::Command(&IMPORT),
            Entry::Separator,
            Entry::Command(&SAVE),
            Entry::Command(&SAVE_AS),
            Entry::Command(&CLOSE_PROJECT),
            Entry::Separator,
            Entry::Submenu(&EXPORT_MENU),
            Entry::Separator,
            Entry::Command(&CLOSE_TAB),
            Entry::Command(&CLOSE_WINDOW),
            Entry::Command(&QUIT),
        ],
    },
    Menu {
        title: "menu-edit",
        entries: &[
            Entry::Command(&UNDO_KNOWLEDGE),
            Entry::Command(&REDO_KNOWLEDGE),
            Entry::Separator,
            Entry::Command(&EDIT_NAME),
            Entry::Command(&EDIT_COMMENT),
            Entry::Separator,
            Entry::Command(&COPY_ADDRESS),
            Entry::Separator,
            Entry::Command(&PREFERENCES),
        ],
    },
    Menu {
        title: "menu-view",
        entries: &[
            Entry::Command(&PROGRAM_VIEW),
            Entry::Command(&INVENTORY),
            Entry::Command(&CONTEXT),
            Entry::Command(&STACK_FRAME),
            Entry::Command(&CALL_GRAPH),
            Entry::Command(&REFERENCES_PANEL),
            Entry::Command(&DECOMPILER),
            Entry::Command(&MEMORY_BLOCKS),
            Entry::Command(&TYPES),
            Entry::Command(&STRINGS),
            Entry::Command(&TERMINAL),
            Entry::Separator,
            Entry::Command(&TOGGLE_GRAPH),
            Entry::Command(&TOGGLE_FULLSCREEN),
            Entry::Separator,
            Entry::Command(&MOVE_PANEL),
            Entry::Command(&DETACH_PANEL),
            Entry::Command(&RESET_LAYOUT),
            Entry::Command(&RESTORE_LAYOUT),
            Entry::Command(&NEXT_TAB),
            Entry::Command(&PREVIOUS_TAB),
            Entry::Separator,
            Entry::Command(&COMMANDS),
        ],
    },
    Menu {
        title: "menu-navigate",
        entries: &[
            Entry::Command(&BACK),
            Entry::Command(&FORWARD),
            Entry::Separator,
            Entry::Command(&FIND),
            Entry::Separator,
            Entry::Command(&REFERENCES),
            Entry::Command(&FOLLOW_TARGET),
            Entry::Command(&SHOW_DECOMPILER),
            Entry::Separator,
            Entry::Command(&FUNCTION_START),
            Entry::Command(&NEXT_FUNCTION),
            Entry::Command(&PREVIOUS_FUNCTION),
            Entry::Command(&NEXT_BLOCK),
            Entry::Command(&PREVIOUS_BLOCK),
            Entry::Separator,
            Entry::Command(&NEXT_UNCLASSIFIED),
            Entry::Command(&NEXT_DATA),
            Entry::Command(&NEXT_CODE),
        ],
    },
    Menu {
        title: "menu-analysis",
        entries: &[
            Entry::Command(&ANALYZE),
            Entry::Command(&CANCEL_ANALYSIS),
            Entry::Separator,
            Entry::Command(&DISASSEMBLE),
            Entry::Command(&DISASSEMBLE_ARM),
            Entry::Command(&DISASSEMBLE_THUMB),
            Entry::Command(&DEFINE_CYCLE),
            Entry::Command(&DEFINE_STRING),
            Entry::Command(&DEFINE_ARRAY),
            Entry::Command(&DEFINE_DATA),
            Entry::Command(&UNDEFINE),
            Entry::Command(&RESTORE_CLASSIFICATION),
            Entry::Separator,
            Entry::Command(&CREATE_FUNCTION),
            Entry::Command(&EDIT_FUNCTION),
            Entry::Command(&EDIT_FUNCTION_COMMENT),
            Entry::Command(&DELETE_FUNCTION),
        ],
    },
    Menu {
        title: "menu-extensions",
        entries: &[
            Entry::Command(&MANAGE_EXTENSIONS),
            Entry::Command(&RELOAD_EXTENSIONS),
            Entry::Command(&CANCEL_EXTENSION),
        ],
    },
    Menu {
        title: "menu-help",
        entries: &[
            Entry::Command(&SHORTCUTS),
            Entry::Command(&SHOW_LOGS),
            Entry::Separator,
            Entry::Command(&ABOUT),
        ],
    },
];

/// Returns the listing keys that are not commands. The shortcut sheet shows them.
///
/// The program panel binds these keys itself, so keep this list in step with it. Keys that use the
/// command key use its platform prefix. Ctrl+Home and Ctrl+End always use Ctrl.
pub fn listing_keys() -> Vec<(String, String)> {
    let command = crate::keybindings::COMMAND_KEY;

    vec![
        ("← → ↑ ↓".into(), tr!("listing-key-move")),
        ("Home / End".into(), tr!("listing-key-row-ends")),
        (
            "Ctrl+Home / Ctrl+End".into(),
            tr!("listing-key-region-ends"),
        ),
        ("PageUp / PageDown".into(), tr!("listing-key-page")),
        (tr!("listing-key-shift-keys"), tr!("listing-key-extend")),
        ("Escape".into(), tr!("listing-key-escape")),
        (format!("{command}C"), tr!("listing-key-copy")),
        (
            tr!("listing-key-zoom-keys", command = command),
            tr!("listing-key-zoom"),
        ),
        (
            tr!("listing-key-follow-keys", command = command),
            tr!("listing-key-follow"),
        ),
        (tr!("listing-key-expand-keys"), tr!("listing-key-expand")),
    ]
}

#[cfg(test)]
mod tests {
    use super::{BUILTINS, EXPORT_MENU, Entry, MENUS};

    #[test]
    fn builtin_ids_are_namespaced_and_unique() {
        let mut seen = std::collections::BTreeSet::new();
        for command in BUILTINS {
            assert!(command.id.starts_with("kirin."), "{}", command.id);
            assert!(seen.insert(&command.id), "Repeated command {}", command.id);
        }
    }

    #[test]
    fn commands_and_menus_have_text() {
        for command in BUILTINS {
            assert!(!command.label().starts_with("command-"), "{}", command.id);
            assert!(
                !command.description().starts_with("command-"),
                "{}",
                command.id
            );
        }
        for command in EXPORT_MENU.commands() {
            assert!(
                !command.submenu_label().starts_with("command-"),
                "{}",
                command.id
            );
        }
        for menu in MENUS.iter().chain([&EXPORT_MENU]) {
            assert!(!menu.title().starts_with("menu-"), "{}", menu.title);
        }
    }

    #[test]
    fn menus_list_builtins_once_and_have_clean_groups() {
        let mut seen = std::collections::BTreeSet::new();

        for menu in MENUS {
            let separator = |entry: Option<&Entry>| matches!(entry, Some(Entry::Separator));
            assert!(!menu.entries.is_empty());
            assert!(!separator(menu.entries.first()));
            assert!(!separator(menu.entries.last()));
            assert!(
                !menu
                    .entries
                    .windows(2)
                    .any(|pair| separator(Some(&pair[0])) && separator(Some(&pair[1])))
            );

            for command in menu.commands() {
                assert!(
                    BUILTINS.contains(&command),
                    "{} lists {}",
                    menu.title,
                    command.id
                );
                assert!(
                    seen.insert(&command.id),
                    "Repeated menu command {}",
                    command.id
                );
            }
        }
    }

    // A menu of more than 24 entries (separators included) no longer fits a small window and is
    // slow to scan.
    #[test]
    fn menus_stay_short_enough_not_to_scroll() {
        for menu in MENUS.iter().chain([&EXPORT_MENU]) {
            assert!(
                menu.entries.len() <= 24,
                "{} has {} entries",
                menu.title,
                menu.entries.len()
            );
        }
    }
}
