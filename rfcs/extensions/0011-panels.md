# 0011: Panels

**Status:** Draft. Not built. Depends on the resident host (0001), which does not exist yet.

## Summary

An extension can contribute dock panels. A panel's content is a tree of Kirin's own components, such as text, tables, trees, address links, buttons, and form fields, which the extension describes and Kirin renders. The extension never draws. While a panel is open, one instance of the extension stays alive in a resident host and answers the panel's events with a new tree. The same component vocabulary describes the forms of 0009, so dialogs and panels share one renderer.

## Kirin today

Panels are registered by kind. `Panels::register_kind` takes a kind ID and a `KindSpec` with functions for the panel's title, tooltip, view, menu, and saving and restoring its state (`workspace/panel_kinds.rs`). The session file stores each panel as its kind and a JSON state. A saved panel of a kind that the running build does not know is restored as a placeholder that keeps the saved state unchanged, so a later session can restore it again.

An extension panel fits this design without changes to the dock: it is one more registered kind, `extension.<extension id>.<panel id>`. It uses the default placement and key that 0002 adds to panel kinds, so it can open detached like Kirin's own Types and Strings panels. If the extension is missing or disabled, the placeholder keeps the panel's place and state until it returns.

## In the manifest

```wit
record panel {
    /// Unique within the extension, such as `findings`.
    id: string,
    /// Title of the panel's tab.
    title: string,
    /// Area of the window where the panel opens the first time.
    placement: panel-placement,
    /// If true, Kirin sends the panel an event when the cursor of the active program view moves.
    follows-cursor: bool,
}

enum panel-placement { left, right, bottom, center }
```

For each panel, Kirin registers the panel kind and a command, "Show <title>", that opens or focuses it. The command appears in the palette and in the Extensions menu (0008).

## The view tree

The `ui` section defines the components. They are records and variants, so every language can build them:

| Component | Use |
| --- | --- |
| `column`, `row` | Layout of children, with spacing from Kirin's theme. |
| `heading`, `text` | Text, with a style such as muted, monospace, or error. |
| `address-link` | An address that navigates the program view when clicked, shown with its name. |
| `table` | Columns and rows, sortable by column. Cells are text or address links. |
| `tree` | Expandable rows. |
| `button` | Sends an event with the button's key. |
| `text-field`, `check-box`, `select` | Inputs that send an event when they change. |
| `code` | Read-only monospace text, such as a generated report or decompiled code. |
| `empty-state`, `progress` | Kirin's standard empty and busy states. |

Every node that can change has a key chosen by the extension. Kirin keeps focus, scroll position, and expanded rows across updates by key.

Large tables are not sent whole. A `table` gives its row count, and Kirin asks the instance for the rows that are visible (`panel-rows`), as the listing does for its own rows.

The components are rendered with Kirin's widgets and theme, following `agents/docs/ui.md`. An extension panel looks like a Kirin panel.

## Lifecycle

```mermaid
sequenceDiagram
    participant UI as Kirin UI thread
    participant H as Resident host (one instance)
    UI->>H: open-panel(panel, saved state)
    H->>UI: view tree
    UI->>H: panel-event(button "scan")
    H->>UI: view tree
    UI->>H: panel-event(cursor moved to 0x401160)
    H->>UI: view tree
    UI->>H: save-panel
    H->>UI: state to keep in the session
    UI->>H: close-panel
```

The extension exports a `panels` interface with `open-panel`, `panel-event`, `panel-rows`, `save-panel`, and `close-panel`. Kirin starts a resident host for an extension when the first of its panels opens, and stops it when the last one closes.

Each event is handled like a command run: it reads snapshots taken when the event was sent, it can call the other sections, and the edits it stages are committed as one undo step when it returns (0007). Edits need the same permissions as commands (0005).

Events of one panel are handled one at a time, in order. While an event is being handled, the panel shows its previous tree, and input events are queued.

### Saving

`save-panel` returns a string that Kirin stores as the panel's state in the session file. `open-panel` receives it when the session is restored. Kirin does not interpret the string.

### Failures

If the instance traps or the host crashes, the panel shows an error state with a Reload button, and the other panels of the extension are reloaded with it. The project is unchanged, because the failed event's edits are discarded.

## Changes to Kirin

- The resident host mode from 0001, with request IDs and a lifetime tied to the open panels.
- A renderer in `kirin::widgets` that builds a view from a `ui` tree and updates it by key. The form dialog of 0009 uses the same renderer for its fields.
- Cursor events for panels that follow the cursor. The Context panel already follows the cursor of the active program view, and extension panels can use the same signal.
- The registries of 0010 remove an extension's panel kinds when it is disabled. Its open panels then become placeholders.

## Open questions

1. Should Kirin send knowledge changes to panels, so that a panel can refresh when the user renames something? That belongs to the events part, and panels would subscribe to it like any other handler.
2. Should a panel be able to show a listing or decompiler view of Kirin's own, such as a small listing of one function? Reusing Kirin's views would be more useful than a `code` component, but they need a program view model.
3. How large may a tree be before Kirin refuses it?
