# Main windows: command availability, menus, layout, panels, and detached windows.

## Reasons why a command cannot run

# $id is the internal ID of a command, such as "kirin.undo".
workspace-unknown-command = Unknown command { $id }
workspace-open-panel-first = Open a panel first
workspace-no-previous-layout = No previous layout to restore
workspace-nothing-running = Nothing is being imported or analyzed
workspace-instruction-set-arm-raw-only = Only raw ARM images have an instruction set to choose

## Menus and panels

# Accessible name of the menu bar.
workspace-menus = Menus
# Menu item in the application menu on macOS.
workspace-quit-kirin = Quit Kirin
# Name of the Window menu on macOS.
workspace-menu-window = Window
# Submenu of the File menu listing recently opened projects.
workspace-menu-open-recent = Open recent
# Item at the end of the Open recent submenu.
workspace-clear-recent = Clear recent projects
# Submenu of File -> Export listing the programs in the current project.
workspace-menu-export-binary = Binary
workspace-detach-panel = Detach panel
workspace-reattach-panel = Reattach panel
workspace-detach-no-panel = Select a panel to detach first
# Title of a panel that replaces one that could not be restored.
workspace-recovered-panel = Recovered panel
workspace-panel-state-unreadable = The saved state of the panel could not be read
# $panel is the title of a panel, such as "Decompiler".
workspace-panel-unavailable = { $panel } unavailable
# Shown beside a program view tab when the project has several programs. $project is the name of the project.
workspace-tab-in-project = in { $project }

## Move panel dialog

workspace-move-title = Move panel
workspace-move-panel = Panel to move
workspace-move-destination = Destination
workspace-move-placement = Placement
workspace-move-join-group = Join tab group
workspace-move-split-left = Split left
workspace-move-split-right = Split right
workspace-move-split-above = Split above
workspace-move-split-below = Split below
workspace-move-no-panel = Open a panel before moving it
workspace-move-source-closed = The panel to move was closed. Open Move panel… again.
workspace-move-destination-closed = The destination panel was closed. Open Move panel… again.
workspace-move-same-panel = Choose a different destination panel
workspace-move-choose-placement = Choose a placement
workspace-move-destination-unavailable = The destination is not available

## Layout and session

workspace-layout-not-restored = Layout not restored
workspace-layout-not-saved = Layout not saved
workspace-layout-reset = Layout reset
workspace-layout-from-older-version = The saved layout was from an older version of Kirin, so the default layout is shown.
workspace-layout-damaged = The saved layout is damaged and was left unchanged
# $error is an error message, which ends without a period.
workspace-layout-file-kept = { $error }. The saved file is kept.
workspace-layout-default-shown = { $error }. The default layout is shown.
workspace-detached-not-restored = Could not restore a detached window: { $error }
workspace-layout-reset-failed = Could not reset the layout: { $error }
workspace-layout-restore-failed = Could not restore the previous layout: { $error }
workspace-shortcuts-not-loaded = Shortcuts not loaded
workspace-recent-not-saved = Recent projects not saved
# Detail line of a recent project imported as a raw binary. $processor is a processor ID such as
# "ARM:LE:32:v7:default", $address is the hexadecimal base address, and $path is the file path.
workspace-recent-raw-detail = { $processor } at { $address }, { $path }

## Importing

workspace-import-dialog-title = Import binary
# $file is a file name.
workspace-import-failed = Could not import { $file }
workspace-project-busy-import = The project is busy. Import the file again in a moment.
workspace-drop-folder = Folders cannot be opened. Drop a binary or a project file.
# $files is a comma-separated list of file names.
workspace-drop-not-imported =
    { $count ->
        [one] { $files } was not imported. Kirin imports one binary at a time.
       *[other] { $files } were not imported. Kirin imports one binary at a time.
    }
workspace-drop-hint = Drop to import a binary or open a project

## Status bar

# $file is the name of the file being imported.
status-importing = Importing { $file }…
# $address is the hexadecimal cursor address, such as 0x401000.
status-address-selection =
    { $count ->
        [one] { $address }, { $count } byte selected
       *[other] { $address }, { $count } bytes selected
    }
# Shown beside a file of the project that has no open view.
status-file-not-open = Not open
status-file-search-placeholder = Search files in this project
status-file-search-empty = No file matches this search
status-switch-file = Switch to another file of this project

# Remove program confirmation
workspace-remove-program-title = Remove { $program } from { $project }?
workspace-remove-program-description = Its views will close and its annotations will be removed from the project.
workspace-remove-program-action = Remove program
workspace-rename-program-title = Rename “{ $program }”
workspace-rename-program-description = Enter a new display name for this program in the project.
workspace-rename-program-placeholder = Program name
workspace-rename-program-action = Rename
workspace-export-program-title = Export program
workspace-export-program-done = Exported { $file }

# Project status bar popover
status-project-manage = Manage project and programs
status-project-unsaved = Unsaved
status-project-modified = Modified
status-project-save = Save project
status-project-programs = Programs
status-project-program-active = Active
status-project-program-open = Open
status-project-program-rename = Rename program
status-project-program-export = Export binary
status-project-program-remove = Remove from project
status-project-add-program = Import program…
