# Extensions RFC

This RFC specifies how Kirin is extended by code that the Kirin team does not ship: WebAssembly components that add commands, menu items, dialogs, panels, background services, and later analysis passes. It is split into parts. Each part can be reviewed, accepted, and built on its own, but the later parts depend on the earlier ones.

Extensions are also a test of Kirin itself. Every area that extensions touch has to be reachable through a stable, narrow interface, so the work restructures those areas of Kirin rather than adding special cases for extensions. Kirin's own features should be able to use the same interfaces.

## Parts

| Part | Title | Status |
| --- | --- | --- |
| [0001](0001-foundation.md) | Foundation: goals, layers, and the process model | Draft. Lazy-resident host and WASI 0.3 capabilities exist; per-workspace scoping and concurrent services are in 0016. |
| [0002](0002-ui-model.md) | Kirin's UI model and vocabulary | Draft. Changes to Kirin itself. Commands and panel kinds already have registries. |
| [0003](0003-versioning.md) | Versioning and compatibility | Draft. One unreleased version, `0.1.0`, exists; per-interface composition is not built yet. |
| [0004](0004-api-interfaces.md) | API interfaces and conventions | Draft. Not built: the branch has one WIT file. |
| [0005](0005-permissions.md) | Permissions | Draft. `edit-project` and RFC 0015 capability grants exist; enable-time approval, `run-in-background`, and `manage-projects` are specified. |
| [0006](0006-commands.md) | Commands | Draft. Palette commands exist. |
| [0007](0007-project-edits.md) | Project edits and undo | Draft. Annotation staging exists; explicit background transactions are in 0016. |
| [0008](0008-menus.md) | Menus | Draft. Not built. |
| [0009](0009-dialogs.md) | Dialogs | Draft. Not built. |
| [0010](0010-management.md) | Installing and managing extensions | Draft. Startup discovery and Extensions window exist; enable-time approval and service controls are specified. |
| [0011](0011-panels.md) | Panels | Implemented. |
| [0012](0012-preferences-and-storage.md) | Preferences and storage | Draft. Not built. |
| [0013](0013-types-functions-and-data.md) | Types, function edits, and data classification | Accepted. |
| [0014](0014-decompiler-reads.md) | Decompiler reads and annotations | Accepted. |
| [0015](0015-wasi-capabilities.md) | WASI 0.3 scoped network and filesystem capabilities | Implemented. |
| [0016](0016-background-services.md) | Background services, notifications, and workspace control | Draft. |

Parts 0001 to 0005 are the foundation. They define the shape of every later interface, so they should be settled before more interfaces are built.

### Later parts

These areas are expected but not yet specified. Each will get a part of its own when work on it starts:

- **Decorations:** marks and inline text that an extension adds to the listing or the decompiler.
- **Analysis passes:** extension code that runs as part of analysis and contributes functions, data, or references.
- **Decompiler transforms:** extension code that rewrites decompiler output.
- **Loaders:** extension code that reads a file format Kirin does not know.
- **Other front ends:** a scripting console or a native MCP server that reaches the same API interfaces without WebAssembly (see 0001).

## Terms

| Term | Meaning |
| --- | --- |
| Extension | A WebAssembly component that targets Kirin's world and exports the `extension` interface. |
| Host | The per-workspace long-lived `kirin-extension-host` process (lazy-started on first use, or auto-started for approved `service` extensions), which runs an extension's requests in Wasmtime until reloaded, disabled, or the workspace closes. |
| Manifest | The description an extension returns from `manifest`: its ID, name, permissions, capabilities, and contributions. |
| Contribution | Something the manifest adds to Kirin: a command, a menu item, a panel, a Preferences page, a background service, and later a pass. |
| Section | One interface of the API, covering one area of Kirin, such as `functions`, `dialogs`, or `workspace`. |
| Run | One execution of an extension command or panel event, from the user's action to the commit or discard of its edits. |
| Grant | A permission or scoped capability the user has approved for an extension (reviewed on first enable). |

## How to change this RFC

Each part has a status line: Draft, Accepted, Implemented, or Superseded. A part is edited freely while it is a draft. Once it is accepted, a change to it is a pull request that explains the change in its description, and the part is updated to describe the new design rather than carrying the history.
