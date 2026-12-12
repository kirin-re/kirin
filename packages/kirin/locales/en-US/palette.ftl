# The command palette and the finder (Go to or find in program).

palette-title = Command palette
palette-command-placeholder = Run a command…
# Accessible name of the field where the user types a command.
palette-command-input = Command
palette-commands = Commands
palette-all-commands = All commands
palette-recently-used = Recently used
palette-unavailable-now = Unavailable now
palette-no-command-matches = No command matches
palette-command-count =
    { $count ->
        [one] { $count } command
       *[other] { $count } commands
    }
palette-result-count =
    { $count ->
        [one] { $count } result
       *[other] { $count } results
    }

palette-find-placeholder = Go to an address or offset, or find a symbol, value, or annotation…
# Accessible name of the field where the user types what to find.
palette-find-input = Find
palette-results = Results
palette-find-hint = Type a name, a value, an annotation, an address, or an offset such as main+10 or +20.
palette-find-nothing = Nothing in this program matches
palette-find-truncated = Showing the best { $count } matches. Refine the search to see others.
palette-find-stale = The program changed after this search. Run it again.
palette-find-program-closed = The program of this search was closed. Search again from another program view.
