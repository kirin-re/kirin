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

## The question asked before an extension gets a permission.

extension-permission-title = Allow { $extension } to change the project?
# $permissions is a list of extension-permission-* messages joined with commas.
extension-permission-description = { $extension } asks to { $permissions }. Without permission, the command still runs but cannot make these changes. All changes of one command can be undone in one step.
extension-permission-deny = Run without
extension-permission-allow = Allow
# Completes "{ $extension } asks to …".
extension-permission-edit-project = change names and comments in the project

## Extensions management window and reloading (RFC 0010).

extension-reloading = Reloading extensions…
extension-reloaded = Reloaded { $count } extension(s)
extensions-window-title = Extensions
extensions-reload-all = Reload all
extensions-open-folder = Open folder
extensions-empty = No extensions installed in { $folder }. Place .wasm files there and click Reload all.
extensions-status-loaded = Loaded
extensions-status-disabled = Disabled
extensions-status-failed = Failed
extensions-contributions = { $commands } command(s), { $menus } menu item(s), { $preferences } preference(s) · Storage: { $storage }
extensions-sha-changed = Component hash changed since permissions were granted
extensions-enable = Enable
extensions-disable = Disable
extensions-reload = Reload
extensions-clear-storage = Clear storage
extensions-remove = Remove

## Extension dialogs (RFC 0009).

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
extension-panel-rows-range = Showing { $start }–{ $end } of { $total }
extension-panel-prev-page = Previous
extension-panel-next-page = Next
