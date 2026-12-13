# 0006: Commands

**Status:** Draft. The `extensions` branch registers extension commands in the command palette and runs them. The `applies-to` field and the `run-command` name are not built yet.

## Summary

A command is the basic contribution of an extension: an action with an ID, a label, and a description that the user runs from the command palette, a menu (0008), or a keyboard shortcut. Kirin registers each command in the same registry as its own commands, so every place that lists commands shows extension commands without code of its own.

## In the manifest

```wit
record command {
    /// Unique within the extension, such as `rename-thunks`.
    id: string,
    /// Text of the item, such as `Rename thunks`.
    label: string,
    /// One-line summary that the palette shows.
    description: string,
    /// What the command needs in order to run.
    applies-to: applies-to,
}

enum applies-to {
    /// Any open program.
    program,
    /// An address inside a function.
    function,
    /// A selected range.
    selection,
}
```

`applies-to` maps to Kirin's command requirements (`Requirement::Program`, `Requirement::InFunction`, and a new requirement for a selection). Kirin uses it to disable the command where it cannot run, with the same reason text that built-in commands show, and to decide which context menus offer it (0008).

## In Kirin

- The command's ID in Kirin is `extension.<extension id>.<command id>`. The command palette shows it as "Extension name: Label".
- The command has no default keyboard shortcut. The user assigns one in the shortcut editor, and the binding is saved under the command's ID like any other. Extensions cannot claim keys, so two extensions never fight over a shortcut, and Kirin's own shortcuts are never taken.
- The command runs in the main window in which it was requested.

## Running

When the user runs a command:

1. Kirin checks the permissions (0005) and asks if needed.
2. Kirin takes snapshots of the program, its references, and the project knowledge, and starts the host.
3. The host calls `run-command(command, invocation)`.
4. While the command runs, Kirin shows an activity in the status bar with its label and the latest `progress` report. Analysis → Cancel extension command stops it.
5. When the command returns `ok`, Kirin commits the staged edits as one undo step (0007) and shows the returned message, or "finished" if there is none. When it returns `err`, traps, or is cancelled, Kirin discards the edits and shows the error.

### The invocation

```wit
record invocation {
    /// Address of the cursor, or of the item the user right-clicked.
    address: address,
    /// Selected ranges in order of address. It is empty when the user selected no range.
    selection: list<address-range>,
    /// Place from which the user ran the command.
    source: invocation-source,
}

enum invocation-source {
    palette,
    shortcut,
    main-menu,
    context-menu,
}
```

The invocation describes where the user is, not what is there. An extension reads what is at the address through the other sections. This keeps the record small and stable while the sections grow.

### One run at a time

Only one extension command runs at a time in the whole application. A second command is disabled with the reason "Another extension command is running." Running several commands at once would be possible, because each runs in its own process, but their edits would race at commit time, and the status bar would need to show several activities. This limit can be lifted once 0007 resolves conflicting commits.

### Results

A command returns `result<option<string>, string>`: an optional message on success, or an error message. The message is shown as a toast. Results that need more room, such as a list of matches the user can click through, are left to a later results section, which would show them in a panel.

## Changes to Kirin

- `kirin_app::commands::Command` gained `provided` text for commands whose label does not come from Kirin's message catalog. This is built.
- The command registry in `kirin::state::commands` needs a way to remove commands, so that an extension can be disabled or reloaded without restarting Kirin (0010). Commands should be registered with an owner, and removing an owner removes its commands.
- `Requirement` needs a variant for a selection, if `applies-to: selection` is accepted.

## Open questions

1. Should a command be able to ask for input before it runs, declared in the manifest, so that Kirin can show a form without starting the extension? 0009 covers asking during the run, which is more general but starts the process first.
2. Should commands that only read the program be allowed to run while analysis is still running? They see a snapshot either way, but the references may be incomplete.
