# Messages of the Keyboard shortcuts page of Preferences. $key is always a key as shown on screen,
# such as "Ctrl+Shift+P".

# $file is the path of the file that stores the shortcuts.
shortcuts-saved-to = Saved to { $file }
# $reason is an error from the file system.
shortcuts-not-saved = Shortcuts could not be saved: { $reason }
# $keys lists the unreadable keys, each in quotes.
shortcuts-unreadable =
    { $count ->
        [one] 1 key in { $file } could not be read and was ignored: { $keys }
       *[other] { $count } keys in { $file } could not be read and were ignored: { $keys }
    }
# $command is the name of the command that had the key.
shortcuts-removed-from = { $key } was removed from { $command }.
# $uses names what the key does in program views, such as "Move cursor".
shortcuts-overrides-fixed = In program views, { $key } also has a fixed use: { $uses }. This shortcut takes precedence there.
shortcuts-search = Search shortcuts…
# Section of the commands that no menu contains.
shortcuts-other-commands = Other commands
# Section of the keys of the program listing, which cannot be changed.
shortcuts-fixed-section = Program listing (fixed)
shortcuts-no-matches = No command or key matches the search.
shortcuts-press-key = Press a key… (Esc to cancel)
shortcuts-none = No shortcut
shortcuts-add = Add a shortcut
shortcuts-restore-default = Restore the default shortcut
shortcuts-remove-key = Remove { $key }

# Actions that program views run for keys that cannot be changed.
shortcuts-fixed-move-cursor = Move cursor
shortcuts-fixed-reset-zoom = Reset zoom
shortcuts-fixed-copy-selection = Copy selection
shortcuts-fixed-follow-edge = Follow edge
shortcuts-fixed-escape = Clear the selection or go back
