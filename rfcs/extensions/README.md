# Extensions RFC

This RFC specifies how Kirin is extended by code that the Kirin team does not ship: WebAssembly components that add commands, menu items, dialogs, and later panels and analysis passes. It is split into parts. Each part can be reviewed, accepted, and built on its own, but the later parts depend on the earlier ones.

Extensions are also a test of Kirin itself. Every area that extensions touch has to be reachable through a stable, narrow interface, so the work restructures those areas of Kirin rather than adding special cases for extensions. Kirin's own features should be able to use the same interfaces.

## Parts

| Part | Title | Status |
| --- | --- | --- |
| [0001](0001-foundation.md) | Foundation: goals, layers, and the process model | Draft. One-shot transport exists on the `extensions` branch; lazy-resident host is not built yet. |
| [0002](0002-ui-model.md) | Kirin's UI model and vocabulary | Draft. Changes to Kirin itself. Commands and panel kinds already have registries. |
| [0003](0003-versioning.md) | Versioning and compatibility | Draft. One unreleased version, `0.1.0`, exists; per-interface composition is not built yet. |
| [0004](0004-api-sections.md) | API sections and conventions | Draft. Not built: the branch has one WIT file. |
| [0005](0005-permissions.md) | Permissions | Draft. One permission, `edit-project`, exists. |
| [0006](0006-commands.md) | Commands | Draft. Palette commands exist. |
| [0007](0007-project-edits.md) | Project edits and undo | Draft. Only annotations can be edited. |
| [0008](0008-menus.md) | Menus | Draft. Not built. |
| [0009](0009-dialogs.md) | Dialogs | Draft. Not built. |
| [0010](0010-management.md) | Installing and managing extensions | Draft. Only startup discovery exists. |
| [0011](0011-panels.md) | Panels | Draft. Not built. Needs the lazy-resident host of 0001. |
| [0012](0012-preferences-and-storage.md) | Preferences and storage | Draft. Not built. |
| [0013](0013-types-functions-and-data.md) | Types, function edits, and data classification | Accepted. |
| [0014](0014-decompiler-reads.md) | Decompiler reads and annotations | Accepted. |

Parts 0001 to 0005 are the foundation. They define the shape of every later section, so they should be settled before more sections are built.

### Later parts

These areas are expected but not yet specified. Each will get a part of its own when work on it starts:

- **Events:** running extension code when something happens, such as analysis finishing or the user moving the cursor.
- **Decorations:** marks and inline text that an extension adds to the listing or the decompiler.
- **Analysis passes:** extension code that runs as part of analysis and contributes functions, data, or references.
- **Decompiler transforms:** extension code that rewrites decompiler output.
- **Loaders:** extension code that reads a file format Kirin does not know.
- **Other front ends:** a scripting console or an MCP server that reaches the same API sections without WebAssembly (see 0001).

## Terms

| Term | Meaning |
| --- | --- |
| Extension | A WebAssembly component that targets Kirin's world and exports the `extension` interface. |
| Host | The lazy-resident `kirin-extension-host` process, which runs an extension's requests in Wasmtime and exits when idle. |
| Manifest | The description an extension returns from `manifest`: its ID, name, permissions, and contributions. |
| Contribution | Something the manifest adds to Kirin: a command, a menu item, a panel, a Preferences page, and later a pass. |
| Section | One interface of the API, covering one area of Kirin, such as `functions` or `dialogs`. |
| Run | One execution of an extension command or panel event, from the user's action to the commit or discard of its edits. |
| Grant | A permission the user has given an extension. |

## How to change this RFC

Each part has a status line: Draft, Accepted, Implemented, or Superseded. A part is edited freely while it is a draft. Once it is accepted, a change to it is a pull request that explains the change in its description, and the part is updated to describe the new design rather than carrying the history.
