# 0002: Kirin's UI model and vocabulary

**Status:** Draft. This part changes Kirin itself. Parts 0006, 0008, 0009, 0011, and 0012 build on it.

## Summary

Extensions can only contribute to Kirin through places that are described as data. This part defines the small model that those places share: the kinds of surface Kirin shows, the subject a command acts on, registries whose entries have owners, and one set of UI components. Kirin's own features use the same model so the extension points are exercised every day by Kirin itself. The part also makes Kirin's terminology a contract, because every term the API uses becomes a name that extension authors depend on.

## Where data replaces code

The rule is narrow: **anything an extension can contribute to is data in a registry, and Kirin's own contributions go through the same registry.** Everything else stays code.

| Becomes data | Stays code |
| --- | --- |
| Menu bar and context menu items (0008) | The listing, graph, and decompiler views |
| Preferences pages (0012) | The dock and its layout |
| Panel kinds, including the windows that become panels | Forms with behavior of their own, such as the type editor and the import wizard |
| Forms built from fields (0009) | The status bar and toasts |

Making the views data-driven would cost a lot and give extensions nothing that the API interfaces do not already give them.

## Surfaces

| Surface | What it is | Belongs to |
| --- | --- | --- |
| Main window | A window with a dock, the menu bar, and the status bar. | The application. |
| Panel | Content in a dock, either in the main window or in a detached window of it. Panels of a program, such as the decompiler, follow a program view. | One main window. |
| Application window | A window that belongs to no project: Preferences and About. | The application. |
| Dialog | Modal content over a window: a prompt, a form, or a picker. | One window. |
| Menu | The menu bar or a context menu. Its items come from menu places (0008). | One window. |
| Palette | The command palette. | One window. |

### Windows become panels

Today, Types, Strings, Memory regions, and Follow target are separate windows. Each opens through the window registry (`app.dialogs.open`) with a key per program view, keeps its own thread-local map of open windows so that a second open raises the first, and is not saved in the session.

- **Types, Strings, Memory regions, and Follow target become panel kinds** that open in a detached window by default. Their commands focus the open panel of the program view, or open one. They are saved and restored with the session, can be docked as tabs or moved into the main window, and no longer need their own maps of open windows.
- **Preferences and About stay application windows,** because they belong to no project, and a detached window closes with its main window. Preferences gets its pages from a registry (0012).

To support this, a panel kind's specification gains:

- a **default placement**: an area of the main window (`left`, `right`, `bottom`, `center`), or a detached window with a default size, and
- a **key** that decides when two requests open the same panel, such as "one Strings panel per program view" or "one panel per application". Opening a panel with a key that is already open focuses that panel instead.

Extension panels (0011) use the same two fields so an extension panel can open detached as easily as Kirin's own.

## Subjects

The **subject** of a command is what it acts on:

- **None**, for commands that do not require an open program (such as a utility or importer).
- **An address**, from the cursor of the active program view (palette, shortcut, or menu bar) or a right-clicked address in the listing, graph, or sidebar.
- **A function**, when the user invokes a command on a function header, function name, or Inventory function row.
- **Selected byte ranges**, when the command applies to a selection in the listing.
- **A decompiler token**, when the user right-clicks a token in the decompiler—which may identify a function, global, address, local variable, parameter, struct field, or type.

Today the command registry's `Invocation` contains only the window. Context menus pass the right-clicked item to their actions through closures, so a command in a context menu cannot inspect what was clicked. The invocation therefore gains the subject, and a command's requirements and state functions are evaluated against it. Extension commands receive the subject in their `invocation` record (0006).

"Target" is not used for this, because Kirin already uses it for the target of a reference or a jump.

## Registries and owners

| Registry | Contents | Exists today |
| --- | --- | --- |
| Commands | Commands and the functions that run them and report their state. | Yes (`kirin::state::commands`). |
| Panel kinds | Panel kinds with their views and their saving and restoring. | Yes (`Panels::register_kind`). |
| Menu places | The entries of each menu place. | No (0008). |
| Preferences pages | The pages of the Preferences window. | No (0012). |

Every entry records its **owner**: Kirin, or an extension ID. Removing an owner removes all its entries, which is how an extension is disabled or reloaded without restarting Kirin (0010). An open panel whose kind is removed becomes a placeholder that keeps its state. Kirin already does this for saved panels of an unknown kind.

Registries are reactive: menus, the palette, and Preferences update when an entry is added or removed.

## UI components

One set of components, the `ui` interface of the API, describes all content that is built from data:

- the fields of a form (0009),
- the rows of a Preferences page (0012), and
- the content of an extension panel (0011).

Kirin renders them with its own widgets, following `agents/docs/ui.md`, so data-built content looks like the rest of Kirin. Kirin's own simple forms, such as the annotation form, move to the same components over time. That keeps the renderer tested by real use, not only by extensions.

## Vocabulary

Once a version of the API is released, the names in its WIT cannot change. The terms of the API are therefore a contract:

1. Every term in the WIT has one meaning, written in the glossary.
2. The UI text and the docs use the same word for the same concept, and no other.
3. A new API term is added to the glossary in the same change that adds it to the WIT.

The glossary is the Terminology table of `agents/docs/architecture.md`, extended with the terms below and a column that marks the terms of the public API.

| Term | Meaning |
| --- | --- |
| Address | A virtual address in the address space of a program. |
| Region | A mapped range of memory with a name and permissions. The UI says "memory region". |
| Function | A function found by analysis or created by the user, with an entry and an extent. |
| Instruction | One decoded machine instruction. |
| Reference | A reference from a source address to a target address, with a kind. |
| Annotation | A name, a comment, or a function comment that the user attaches to an address. |
| Selection | The cursor or the selected ranges of a program view. |
| Subject | What a command acts on (see above). |
| Command | An action the user runs from the palette, a menu, or a shortcut. |
| Place | A named spot in a menu where commands appear. |
| Extension, manifest, permission, grant | As defined in the README of this RFC. |
| Preference | A value the user chooses for an extension in Preferences. |

Before `0.1.0` is released, the WIT and the UI text are checked against this table, and any disagreement is resolved in one direction or the other.

## Order of work

Each step leaves Kirin working and is useful on its own:

1. Owners and removal in the command and panel kind registries.
2. Subjects in the command invocation.
3. Menus from places, starting with the menu bar (0008).
4. Default placement and keys for panel kinds, then Strings, Memory regions, Follow target, and Types as panels, one at a time.
5. The `ui` components and their renderer, first used by one of Kirin's own forms.
6. The Preferences page registry (0012).

## Open questions

1. A detached window closes with its main window. Is that the right behavior for Types, Strings, Memory regions, and Follow target once they are panels?
2. Should About become a dialog rather than a window?
3. Does the glossary belong in `architecture.md`, or in a file of its own that the UI text and the WIT link to?
