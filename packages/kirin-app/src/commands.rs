//! Kirin defines its built-in commands and the menus that list them.
//!
//! A [`Command`] is plain data. Built-in commands are statics. Code refers to them as
//! `commands::SAVE`, so a misspelled command does not compile. The desktop host registers a handler
//! for each command and checks each [`Requirement`] against its windows.

use std::borrow::Cow;

/// Command that menus, the command palette, keybindings, and other hosts can run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Command {
    /// Stable namespaced ID (for example, `kirin.save`). Keybinding overrides are keyed by it.
    pub id: Cow<'static, str>,

    /// Text that menus, the command palette, and the shortcut editor show and search.
    pub label: Cow<'static, str>,

    /// One-line summary that the command palette shows and the shortcut editor searches.
    pub description: Cow<'static, str>,

    /// Conditions that must hold before the command can run. The first unmet condition is reported
    /// as the reason.
    pub requires: &'static [Requirement],

    /// Window that the command acts on. See [`Target`].
    pub target: Target,

    /// If true, the command closes views. The host refuses to run it while a decompiler edit is
    /// unsaved.
    pub discards_edits: bool,
}

/// Condition that must hold for a command to run.
///
/// Each condition is about the window in which the command runs and its active program view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Requirement {
    /// A program view is active.
    Program,

    /// The window shows program views in a layout of tabs and panels.
    Views,

    /// The window has a panel that can be moved.
    MovablePanel,

    /// The window has a previous layout to restore.
    PreviousLayout,

    /// An import or an analysis of the active program is running.
    ImportOrAnalysis,

    /// The project of the active program can take an edit.
    Knowledge,

    /// The project of the active program has an edit to undo.
    Undo,

    /// The project of the active program has an edit to redo.
    Redo,

    /// The cursor is inside a known function.
    InFunction,

    /// The active program is a raw image whose functions choose an instruction set.
    ///
    /// Unlike the other conditions, this one hides a command instead of disabling it when the
    /// condition does not hold.
    ArmRawImage,
}

/// Window that a command acts on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    /// Window in which the command was run.
    Window,

    /// Main window. A detached window passes the command to it.
    MainWindow,

    /// Main window that was focused last. The command uses it even when it is run in a window
    /// without a workspace (Preferences or a form, for example).
    Application,
}

impl Command {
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

const fn builtin(
    id: &'static str,
    label: &'static str,
    description: &'static str,
    requires: &'static [Requirement],
) -> Command {
    Command {
        id: Cow::Borrowed(id),
        label: Cow::Borrowed(label),
        description: Cow::Borrowed(description),
        requires,
        target: Target::Window,
        discards_edits: false,
    }
}

//
// MARK: Builtins
//
// Shortcuts are defined only in `keybindings::DEFAULTS`.
/// Command that shows the tab after the current one in the focused group.
pub static NEXT_TAB: Command = builtin(
    "kirin.next-tab",
    "Next tab",
    "Show the next tab of the focused group",
    &[Requirement::Views],
);
/// Command that shows the tab before the current one in the focused group.
pub static PREVIOUS_TAB: Command = builtin(
    "kirin.previous-tab",
    "Previous tab",
    "Show the previous tab of the focused group",
    &[Requirement::Views],
);
/// Command that closes the tab of the focused group. On the last view of a project, it asks about
/// unsaved changes.
pub static CLOSE_TAB: Command = builtin(
    "kirin.close-tab",
    "Close tab",
    "Close the focused group's tab, asking about unsaved changes when it is a project's last view",
    &[Requirement::Views],
);
/// Command that shows the first tab of the focused group.
pub static TAB_1: Command = builtin(
    "kirin.tab-1",
    "Go to tab 1",
    "Show the first tab of the focused group",
    &[Requirement::Views],
);
/// Command that shows the second tab of the focused group.
pub static TAB_2: Command = builtin(
    "kirin.tab-2",
    "Go to tab 2",
    "Show the second tab of the focused group",
    &[Requirement::Views],
);
/// Command that shows the third tab of the focused group.
pub static TAB_3: Command = builtin(
    "kirin.tab-3",
    "Go to tab 3",
    "Show the third tab of the focused group",
    &[Requirement::Views],
);
/// Command that shows the fourth tab of the focused group.
pub static TAB_4: Command = builtin(
    "kirin.tab-4",
    "Go to tab 4",
    "Show the fourth tab of the focused group",
    &[Requirement::Views],
);
/// Command that shows the fifth tab of the focused group.
pub static TAB_5: Command = builtin(
    "kirin.tab-5",
    "Go to tab 5",
    "Show the fifth tab of the focused group",
    &[Requirement::Views],
);
/// Command that shows the sixth tab of the focused group.
pub static TAB_6: Command = builtin(
    "kirin.tab-6",
    "Go to tab 6",
    "Show the sixth tab of the focused group",
    &[Requirement::Views],
);
/// Command that shows the seventh tab of the focused group.
pub static TAB_7: Command = builtin(
    "kirin.tab-7",
    "Go to tab 7",
    "Show the seventh tab of the focused group",
    &[Requirement::Views],
);
/// Command that shows the eighth tab of the focused group.
pub static TAB_8: Command = builtin(
    "kirin.tab-8",
    "Go to tab 8",
    "Show the eighth tab of the focused group",
    &[Requirement::Views],
);
/// Command that shows the last tab of the focused group.
pub static TAB_9: Command = builtin(
    "kirin.tab-9",
    "Go to last tab",
    "Show the last tab of the focused group",
    &[Requirement::Views],
);
/// Command that opens the folder with Kirin's logs and crash reports.
pub static SHOW_LOGS: Command = builtin(
    "kirin.show-logs",
    "Show logs",
    "Open the folder with Kirin's log and crash reports",
    &[],
)
.for_application();
/// Command that opens the About window.
pub static ABOUT: Command = builtin(
    "kirin.about",
    "About Kirin",
    "Application version and backend information",
    &[],
)
.for_application();
/// Command that opens the list of keyboard shortcuts grouped by menu.
pub static SHORTCUTS: Command = builtin(
    "kirin.shortcuts",
    "Keyboard shortcuts",
    "Every keyboard shortcut, by menu",
    &[],
)
.for_application();
/// Command that opens the window of the memory regions of the program.
pub static MEMORY_BLOCKS: Command = builtin(
    "kirin.memory-blocks",
    "Memory regions…",
    "View and edit the program's memory regions",
    &[Requirement::Knowledge],
);
/// Command that opens the window that lists the strings of the program.
pub static STRINGS: Command = builtin(
    "kirin.strings",
    "Strings…",
    "List every string in the program, filterable and sortable",
    &[Requirement::Program],
);
/// Command that opens the window in which the types of the program are defined and edited.
pub static TYPES: Command = builtin(
    "kirin.types",
    "Types…",
    "Define and edit the program's structures, unions, enumerations and typedefs",
    &[Requirement::Knowledge],
);
/// Command that opens the Preferences window.
pub static PREFERENCES: Command = builtin(
    "kirin.preferences",
    "Preferences",
    "Configure application display preferences",
    &[],
)
.for_application();
/// Command that decodes code from the cursor, or decodes the selected bytes as code.
pub static DISASSEMBLE: Command = builtin(
    "kirin.disassemble",
    "Disassemble",
    "Decode code from the cursor along its flow, or interpret the selected bytes as code",
    &[Requirement::Knowledge],
);
/// Command that decodes ARM code from the cursor along its flow.
pub static DISASSEMBLE_ARM: Command = builtin(
    "kirin.disassemble-arm",
    "Disassemble as ARM",
    "Decode ARM code from the cursor along its flow",
    &[Requirement::ArmRawImage, Requirement::Knowledge],
);
/// Command that decodes Thumb code from the cursor along its flow.
pub static DISASSEMBLE_THUMB: Command = builtin(
    "kirin.disassemble-thumb",
    "Disassemble as Thumb",
    "Decode Thumb code from the cursor along its flow",
    &[Requirement::ArmRawImage, Requirement::Knowledge],
);
/// Command that sets the type of the data at the cursor or in the selection.
pub static DEFINE_DATA: Command = builtin(
    "kirin.define-data",
    "Change type…",
    "Set the type of the data at the cursor or selection: integers, pointers, strings, arrays or your types",
    &[Requirement::Knowledge],
);
/// Command that jumps to the next bytes that are neither code nor data.
pub static NEXT_UNCLASSIFIED: Command = builtin(
    "kirin.next-unclassified",
    "Next unclassified bytes",
    "Jump to the next bytes that are neither code nor data",
    &[Requirement::Program],
);
/// Command that jumps to the next defined data item.
pub static NEXT_DATA: Command = builtin(
    "kirin.next-data",
    "Next data",
    "Jump to the next defined data item",
    &[Requirement::Program],
);
/// Command that jumps to the start of the next run of instructions.
pub static NEXT_CODE: Command = builtin(
    "kirin.next-code",
    "Next code",
    "Jump to the start of the next run of instructions",
    &[Requirement::Program],
);
/// Command that starts a function at the cursor and decodes along its flow.
pub static CREATE_FUNCTION: Command = builtin(
    "kirin.create-function",
    "Create function",
    "Start a function at the cursor, disassembling along its flow",
    &[Requirement::Knowledge],
);
/// Command that edits the name, signature, end, and other details of a function.
pub static EDIT_FUNCTION: Command = builtin(
    "kirin.edit-function",
    "Edit function…",
    "Change the name, signature, end, return behaviour or instruction set of the function at the cursor",
    &[Requirement::Knowledge],
);
/// Command that removes the function at the cursor and keeps its code.
pub static DELETE_FUNCTION: Command = builtin(
    "kirin.delete-function",
    "Delete function",
    "Remove the function at the cursor; its code stays",
    &[Requirement::Knowledge],
);
/// Command that defines an integer at the cursor and cycles its size upward.
pub static DEFINE_CYCLE: Command = builtin(
    "kirin.define-cycle",
    "Define integer",
    "Define an integer at the cursor; again to cycle u8, u16, u32 and u64",
    &[Requirement::Knowledge],
);
/// Command that cycles the integer at the cursor to a smaller size.
pub static DEFINE_CYCLE_BACK: Command = builtin(
    "kirin.define-cycle-back",
    "Define integer (smaller)",
    "Cycle the integer at the cursor through u64, u32, u16 and u8",
    &[Requirement::Knowledge],
);
/// Command that defines an ASCII string at the cursor through its terminator.
pub static DEFINE_STRING: Command = builtin(
    "kirin.define-string",
    "Define string",
    "Define an ASCII string at the cursor, ending at its terminator",
    &[Requirement::Knowledge],
);
/// Command that makes an array of the item at the cursor.
pub static DEFINE_ARRAY: Command = builtin(
    "kirin.define-array",
    "Define array…",
    "Make an array of the item at the cursor, sized to the selection or the next item",
    &[Requirement::Knowledge],
);
/// Command that removes code or data interpretation from the selection.
pub static UNDEFINE: Command = builtin(
    "kirin.undefine",
    "Undefine",
    "Remove code or data interpretation from the selection; bytes are kept",
    &[Requirement::Knowledge],
);
/// Command that removes manual code or data classification from the selection.
pub static RESTORE_CLASSIFICATION: Command = builtin(
    "kirin.restore-classification",
    "Restore automatic analysis",
    "Remove manual code or data classification from the selection",
    &[Requirement::Knowledge],
);
/// Command that lists the incoming or outgoing references at the selection.
pub static REFERENCES: Command = builtin(
    "kirin.references",
    "Show references…",
    "Choose an incoming or outgoing reference at the selection",
    &[Requirement::Program],
);
/// Command that jumps to the entry of the function that contains the cursor.
pub static FUNCTION_START: Command = builtin(
    "kirin.function-start",
    "Go to function start",
    "Jump to the containing function entry",
    &[Requirement::Program],
);
/// Command that jumps to the next function by address.
pub static NEXT_FUNCTION: Command = builtin(
    "kirin.next-function",
    "Next function",
    "Jump to the next function by address",
    &[Requirement::Program],
);
/// Command that jumps to the function before the one that contains the cursor.
pub static PREVIOUS_FUNCTION: Command = builtin(
    "kirin.previous-function",
    "Previous function",
    "Jump to the function before the containing function",
    &[Requirement::Program],
);
/// Command that jumps to the next basic block of the function that contains the cursor.
pub static NEXT_BLOCK: Command = builtin(
    "kirin.next-block",
    "Next basic block",
    "Jump to the next block in the containing function",
    &[Requirement::Program],
);
/// Command that jumps to the previous basic block of the function that contains the cursor.
pub static PREVIOUS_BLOCK: Command = builtin(
    "kirin.previous-block",
    "Previous basic block",
    "Jump to the previous block in the containing function",
    &[Requirement::Program],
);
/// Command that follows the direct reference of the selected instruction.
pub static FOLLOW_TARGET: Command = builtin(
    "kirin.follow-target",
    "Follow target",
    "Follow the direct reference at the selected instruction",
    &[Requirement::Program],
);
/// Command that returns to the previous navigation location.
pub static BACK: Command = builtin(
    "kirin.back",
    "Back",
    "Return to the previous navigation location",
    &[Requirement::Program],
);
/// Command that returns to the next navigation location.
pub static FORWARD: Command = builtin(
    "kirin.forward",
    "Forward",
    "Return to the next navigation location",
    &[Requirement::Program],
);
/// Command that opens a saved Kirin project.
pub static OPEN_PROJECT: Command = builtin(
    "kirin.open-project",
    "Open project…",
    "Open a saved Kirin project",
    &[],
)
.for_application();
/// Command that analyzes an executable, object file, or firmware image.
pub static IMPORT: Command = builtin(
    "kirin.import",
    "Import binary…",
    "Analyze an executable, object file or headerless firmware image, in this window's project or a new one",
    &[],
)
.for_application();
/// Command that opens another window for another project.
pub static NEW_WINDOW: Command = builtin(
    "kirin.new-window",
    "New window",
    "Open another window, for another project",
    &[],
)
.for_application();
/// Command that closes the window and its project. It asks about unsaved changes first.
pub static CLOSE_WINDOW: Command = builtin(
    "kirin.close-window",
    "Close window",
    "Close this window and its project, asking about unsaved changes",
    &[],
);
/// Command that saves the project of the window.
pub static SAVE: Command = builtin(
    "kirin.save",
    "Save project",
    "Save this window's project",
    &[Requirement::Program],
);
/// Command that saves the project of the active program to a new file.
pub static SAVE_AS: Command = builtin(
    "kirin.save-as",
    "Save project as…",
    "Save the active program's project to a new file",
    &[Requirement::Program],
);
/// Command that writes the named functions of the active program as a FLIRT file.
pub static EXPORT_FLIRT: Command = builtin(
    "kirin.export-flirt",
    "Export FLIRT signatures…",
    "Write the active program's named functions as a FLIRT .sig file",
    &[Requirement::Program],
);
/// Command that writes the named functions of the active program as a Function ID file.
pub static EXPORT_FID: Command = builtin(
    "kirin.export-fid",
    "Export Function ID database…",
    "Write the active program's named functions as a Function ID .fid database",
    &[Requirement::Program],
);
/// Command that closes the project of the window and keeps the window open.
pub static CLOSE_PROJECT: Command = builtin(
    "kirin.close-project",
    "Close project",
    "Close this window's project, keeping the window open",
    &[Requirement::Program],
);
/// Command that imports a file as a raw binary with a chosen processor and regions.
pub static IMPORT_RAW: Command = builtin(
    "kirin.import-raw",
    "Import as raw binary…",
    "Choose the processor, load address and memory regions yourself, even for a file with headers",
    &[],
)
.for_application();
/// Command that stops the analysis of the current program or the pending import.
pub static CANCEL_ANALYSIS: Command = builtin(
    "kirin.cancel-analysis",
    "Cancel analysis",
    "Stop analyzing the current program, or importing the pending file",
    &[Requirement::ImportOrAnalysis],
);
/// Command that chooses how to analyze the active program and runs the analysis.
pub static ANALYZE: Command = builtin(
    "kirin.analyze",
    "Analyze program…",
    "Choose how to analyze the current program (debug info, library signatures, discovery) and run its analysis",
    &[Requirement::Program],
);
/// Command that moves a panel into the tab group of another panel or beside it.
pub static MOVE_PANEL: Command = builtin(
    "kirin.move-panel",
    "Move panel…",
    "Join another panel's tab group or split left, right, above, or below it",
    &[Requirement::MovablePanel],
)
.for_main_window();
/// Command that moves the focused panel into a window of its own, or back.
pub static DETACH_PANEL: Command = builtin(
    "kirin.detach-panel",
    "Detach panel",
    "Move the focused panel into a window of its own, or a detached one back to its main window",
    &[Requirement::Views],
);
/// Command that restores the default panels and keeps the previous layout.
pub static RESET_LAYOUT: Command = builtin(
    "kirin.reset-layout",
    "Reset layout",
    "Restore the default panels and keep the previous layout for recovery",
    &[Requirement::Views],
)
.for_main_window()
.discarding_edits();
/// Command that undoes the last layout reset.
pub static RESTORE_LAYOUT: Command = builtin(
    "kirin.restore-layout",
    "Restore previous layout",
    "Undo the last layout reset",
    &[Requirement::PreviousLayout],
)
.for_main_window()
.discarding_edits();
/// Command that shows and focuses the decompiler. It opens a decompiler if there is none.
pub static SHOW_DECOMPILER: Command = builtin(
    "kirin.show-decompiler",
    "Show decompiler",
    "Show and focus the decompiler, which shows the cursor's function; opens one when the window has none",
    &[Requirement::Program],
)
.for_main_window();
/// Command that adds a decompiler panel that follows the active program view.
pub static DECOMPILER: Command = builtin(
    "kirin.decompiler",
    "Decompiler",
    "Add a decompiler panel following the active program view",
    &[Requirement::Views],
)
.for_main_window();
/// Command that goes to an address or symbol, or finds functions, strings, and annotations.
pub static FIND: Command = builtin(
    "kirin.find",
    "Go to or find in program…",
    "Go to an address, symbol or offset (name+10, +20), or find functions, strings and annotations",
    &[Requirement::Program],
);
/// Command that opens the command palette.
pub static COMMANDS: Command = builtin(
    "kirin.commands",
    "Command palette…",
    "Search available commands and their shortcuts",
    &[],
);
/// Command that copies the selected virtual address.
pub static COPY_ADDRESS: Command = builtin(
    "kirin.copy-address",
    "Copy address",
    "Copy the selected virtual address",
    &[Requirement::Program],
);
/// Command that adds an Inventory panel.
pub static INVENTORY: Command = builtin(
    "kirin.inventory",
    "Inventory",
    "Add an Inventory panel: functions, data, types and memory regions",
    &[Requirement::Views],
)
.for_main_window();
/// Command that adds a Context panel with the details of the selection.
pub static CONTEXT: Command = builtin(
    "kirin.context",
    "Context",
    "Add a Context panel: the selection's details",
    &[Requirement::Views],
)
.for_main_window();
/// Command that adds a References panel.
pub static REFERENCES_PANEL: Command = builtin(
    "kirin.references-panel",
    "References",
    "Add a References panel: what refers to the selection and what it refers to",
    &[Requirement::Views],
)
.for_main_window();
/// Command that adds another view of the active program with its own selection and viewport.
pub static PROGRAM_VIEW: Command = builtin(
    "kirin.program-view",
    "Program view",
    "Add another view of the active program, with its own selection, history and viewport",
    &[Requirement::Program],
)
.for_main_window();
/// Command that closes Kirin. It asks about unsaved projects first.
pub static QUIT: Command = builtin(
    "kirin.quit",
    "Quit",
    "Close Kirin, asking about unsaved projects",
    &[],
)
.for_application()
.discarding_edits();
/// Command that sets the name of the selected address.
pub static EDIT_NAME: Command = builtin(
    "kirin.edit-name",
    "Rename…",
    "Name the selected address. Analysis names are kept",
    &[Requirement::Knowledge],
);
/// Command that edits the user comment at the selected address.
pub static EDIT_COMMENT: Command = builtin(
    "kirin.edit-comment",
    "Edit comment…",
    "Edit the user comment at the selected address",
    &[Requirement::Knowledge],
);
/// Command that edits the comment of the function that contains the cursor.
pub static EDIT_FUNCTION_COMMENT: Command = builtin(
    "kirin.edit-function-comment",
    "Edit function comment…",
    "Edit the comment describing the containing function",
    &[Requirement::InFunction, Requirement::Knowledge],
);
/// Command that makes the window fill the screen, or returns it to its size.
pub static TOGGLE_FULLSCREEN: Command = builtin(
    "kirin.toggle-fullscreen",
    "Fullscreen",
    "Fill the screen with this window, or return it to its size",
    &[],
);
/// Command that switches the program view between its listing and the graph.
pub static TOGGLE_GRAPH: Command = builtin(
    "kirin.toggle-graph",
    "Graph view",
    "Switch the program view between its linear listing and the function's graph",
    &[Requirement::Program],
);
/// Command that undoes the last project edit, including labels, comments, and range changes.
pub static UNDO_KNOWLEDGE: Command = builtin(
    "kirin.undo-knowledge",
    "Undo project edit",
    "Undo the last project edit, including labels, comments and range changes",
    &[Requirement::Knowledge, Requirement::Undo],
);
/// Command that restores the last undone project edit.
pub static REDO_KNOWLEDGE: Command = builtin(
    "kirin.redo-knowledge",
    "Redo project edit",
    "Restore the last undone project edit",
    &[Requirement::Knowledge, Requirement::Redo],
);

/// Every built-in command.
pub static BUILTINS: &[&Command] = &[
    &NEXT_TAB,
    &PREVIOUS_TAB,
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
    &EXPORT_FLIRT,
    &EXPORT_FID,
    &CLOSE_PROJECT,
    &IMPORT_RAW,
    &CANCEL_ANALYSIS,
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
    &REFERENCES_PANEL,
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
/// The application decides how menus are organized, and each desktop host draws them with its own
/// widgets.
#[derive(Debug, PartialEq, Eq)]
pub struct Menu {
    /// Title of the menu. The title of a submenu is the heading of its commands and is removed from
    /// their labels.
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

    /// Submenu. The title of the submenu is removed from the labels of its items.
    ///
    /// For example, "Export FLIRT signatures…" reads "FLIRT signatures…" under Export. The palette
    /// and shortcut editor show the full label.
    Submenu(&'static Menu),
}

impl Menu {
    /// Returns the commands of the menu and its submenus in display order.
    pub fn commands(&self) -> Vec<&'static Command> {
        self.entries
            .iter()
            .flat_map(|entry| match entry {
                Entry::Command(command) => vec![*command],
                Entry::Separator => vec![],
                Entry::Submenu(menu) => menu.commands(),
            })
            .collect()
    }
}

/// Export submenu of the File menu.
pub static EXPORT_MENU: Menu = Menu {
    title: "Export",
    entries: &[Entry::Command(&EXPORT_FLIRT), Entry::Command(&EXPORT_FID)],
};

/// Top-level menus. The menubar shows them in this order.
pub static MENUS: &[Menu] = &[
    Menu {
        title: "File",
        entries: &[
            Entry::Command(&NEW_WINDOW),
            Entry::Command(&OPEN_PROJECT),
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
        title: "Edit",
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
        title: "View",
        entries: &[
            Entry::Command(&PROGRAM_VIEW),
            Entry::Command(&INVENTORY),
            Entry::Command(&CONTEXT),
            Entry::Command(&REFERENCES_PANEL),
            Entry::Command(&DECOMPILER),
            Entry::Separator,
            Entry::Command(&TOGGLE_GRAPH),
            Entry::Command(&TOGGLE_FULLSCREEN),
            Entry::Separator,
            Entry::Command(&MEMORY_BLOCKS),
            Entry::Command(&TYPES),
            Entry::Command(&STRINGS),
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
        title: "Navigate",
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
        title: "Analysis",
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
        title: "Help",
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
/// command key get its platform prefix. Ctrl+Home and Ctrl+End always use Ctrl.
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
