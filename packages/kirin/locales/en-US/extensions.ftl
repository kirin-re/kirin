## Extension commands in the desktop. Extension names, command labels, descriptions, and messages
## come from the extension, in its own language.

# Label of an extension command in the command palette.
extension-command = { $extension }: { $command }
extension-none-running = No extension command is running
extension-already-running = Another extension command is running
extension-project-busy = The project is busy. Try again when the current edit has finished.
# Status bar activity while an extension command runs.
extension-running = Running { $command }…
# Status bar activity with the progress the extension reported. $progress is
# extension-progress-count or extension-progress-share.
extension-progress = { $command }: { $progress }
extension-progress-count = { $message } ({ $done })
extension-progress-share = { $message } ({ $done } of { $total })
# Toast when a command finished without a message of its own.
extension-finished = { $command } finished
# $reason is a message from Kirin or from the extension.
extension-failed = { $command } failed: { $reason }

## Extension permission and capability approval prompt.

extension-permission-title = Allow { $extension }?
extension-permission-enable-description = { $extension } (v{ $version } · { $id }) requires the following permissions before it can be enabled.
extension-permission-command-description = { $extension } requires the following permissions to run “{ $command }”.
extension-permission-note = You can revoke approval anytime in the Extensions window.
extension-permission-command-edit-note = Project edits from one command can be undone in a single step. You can revoke approval anytime in the Extensions window.
extension-permission-approve-enable = Approve & Enable
extension-permission-allow-run = Allow & Run

extension-permission-edit-project-title = Edit project
extension-permission-edit-project-detail = Change names, comments, types, functions, and data
extension-permission-background-title = Run in background
extension-permission-background-detail = Stay active and react to workspace and program events
extension-permission-manage-projects-title = Manage projects
extension-permission-manage-projects-detail = Open, create, and import projects from files on your computer

extension-capability-http-title = Network access
extension-capability-socket-connect-title = Socket connection
extension-capability-socket-listen-title = Socket listener
extension-capability-socket-listen-badge = { $protocol } listen
extension-capability-folder-title = Folder access
extension-capability-read-only = Read-only
extension-capability-read-write = Read/Write

## Extensions window and reloading.

extension-reloading = Reloading extensions…
extension-reloaded =
    { $count ->
        [one] Reloaded 1 extension
       *[other] Reloaded { $count } extensions
    }
extensions-window-title = Extensions
extensions-count =
    { $count ->
        [one] 1 extension
       *[other] { $count } extensions
    }
extensions-count-filtered = { $shown } of { $total }
extensions-filter = Filter extensions…
extensions-reload-all = Reload all
extensions-open-folder = Open folder
extensions-empty = No extensions installed in { $folder }. Place .wasm files there and click Reload all.
extensions-no-matches-title = No matching extensions
extensions-no-matches-detail = Try a different search term or clear the search bar.
extensions-status-loaded = Loaded
extensions-status-disabled = Disabled
extensions-status-approval = Approval
extensions-status-running = Running
extensions-status-failed = Failed
extensions-sha-changed = Component hash changed since permissions were granted
extensions-enable = Enable
extensions-disable = Disable
extensions-reload = Reload
extensions-clear-storage = Clear storage
extensions-remove = Remove
extensions-remove-confirm-title = Remove “{ $name }”?
extensions-remove-confirm-description = This permanently deletes { $file } from your extensions folder. This cannot be undone.
extensions-revoke-approval = Revoke approval
extensions-field-id = ID
extensions-field-version = Version
extensions-field-provides = Provides
extensions-field-service = Service
extensions-field-storage = Storage
extensions-provides = { $commands }, { $menus }, { $panels }
extensions-provides-commands =
    { $count ->
        [one] 1 command
       *[other] { $count } commands
    }
extensions-provides-menus =
    { $count ->
        [one] 1 menu item
       *[other] { $count } menu items
    }
extensions-provides-panels =
    { $count ->
        [one] 1 panel
       *[other] { $count } panels
    }
extensions-service-on-demand = Background (on demand)
extensions-service-on-workspace-open = Background (on workspace open)
extensions-service-on-program-open = Background (on program open)
extensions-section-permissions = Permissions & Capabilities
extensions-section-preferences = Preferences
extensions-pref-folder-label = { $label } ({ $access })
extensions-pref-not-configured = Not configured
extensions-pref-choose = Choose…
extensions-pref-clear = Clear
extensions-load-failed-title = Extension failed to load

## Extension dialogs and panels.

extension-dialog-attribution = Extension: { $extension }
extension-dialog-stop = Stop extension
extension-dialog-ok = OK
extension-dialog-filter = Filter items…
extension-dialog-no-matches = No matching items
extension-dialog-number-invalid = { $field } must be a whole number.
extension-dialog-number-min = { $field } must be at least { $min }.
extension-dialog-number-max = { $field } must be at most { $max }.
extension-dialog-file-filter = Allowed files

extension-panel-show = Show { $title }
extension-panel-loading = Loading panel…
extension-panel-busy = Extension is running a command…
extension-panel-reload = Reload
extension-panel-no-program = Open a program to use this panel.
extension-panel-rows-empty = No rows
