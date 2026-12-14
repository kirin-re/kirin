# 0004: API interfaces and conventions

**Status:** Draft. The `extensions` branch has one WIT file with the interfaces `types`, `host`, `program`, `project`, and `extension`. This part replaces that layout.

## Summary

The API is divided into *interfaces*. A interface is one WIT interface that covers one area of Kirin, such as functions, annotations, menus, or dialogs. Every interface has a module of its own in each layer (0001): a WIT file, a protocol module, an adapter module in the host, and a service module in Kirin. Adding a interface adds one file to each of those places and does not touch the other interfaces.

## Sections

| Section | Kind | Contents | Part |
| --- | --- | --- | --- |
| `common` | types | `address`, `address-range`, `permission`, `error`. | this part |
| `extension` | export | `manifest` and `run-command`. | 0006 |
| `log` | import | Writing to Kirin's log. | this part |
| `commands` | import | The `command`, `subject`, and `invocation` records, plus `progress` for a running command. | 0006 |
| `program` | import | Facts about the program, its regions and bytes, and the name shown at an address. | this part |
| `functions` | import | Listing functions, finding the function at an address, and querying a function's address ranges. | this part |
| `instructions` | import | Decoded instructions (by address range or within a specific function). | this part |
| `references` | import | References to and from an address (with paged incoming references). | this part |
| `annotations` | import | Reading and setting names and comments. | 0007 |
| `menus` | types | Places where commands appear, used by the manifest. | 0008 |
| `dialogs` | import | Asking the user during a run. | 0009 |
| `ui` | types | Components that describe forms and panel content. | 0011 |
| `panels` | export | Opening, updating, saving, and closing the extension's panels. | 0011 |
| `preferences` | import | Reading the values of the preferences the manifest declares. | 0012 |
| `storage` | import | Values the extension keeps per user, per project, and per address. | 0012 |

Later interfaces are expected for user types, data items, strings, the decompiler, and events. The shared interface is called `common` rather than `types` so that a later interface can be called `types` and cover data types.

The world lists every import interface. An extension that does not use a interface still links against it, but a interface it never calls costs nothing.

## One module per interface in each layer

| Layer | Location of the `functions` interface |
| --- | --- |
| WIT | `kirin-extension-api/wit/since_vX/functions.wit` |
| Protocol | `kirin_extension_protocol::functions`, with its own `Call` and `Return` enums |
| Host | `kirin-extension-host/src/interfaces/functions_vX.rs`, implementing the generated `functions::Host` trait |
| Service | `kirin_app::extensions::functions`, answering `functions::Call` against Kirin's state |

The protocol's top-level `Call` and `Return` enums have one variant per interface, each wrapping that interface's own enum:

```rust
pub enum Call {
    Program(program::Call),
    Functions(functions::Call),
    Annotations(annotations::Call),
    // …
}
```

The service layer dispatches on the outer variant and hands the inner call to the interface's module. The interface modules share the run's state, such as the snapshots and the staged edits, through one `Session` type, and each adds its own `impl Session` block in its own file.

### Adding a interface

1. Write `<section>.wit` in the unreleased version's directory and import it in the world.
2. Add `kirin_extension_protocol::<section>` with its `Call`, `Return`, and data types, and a variant for it in the top-level enums.
3. Add the host adapter module under `kirin-extension-host/src/interfaces/`.
4. Add the service module in `kirin_app::extensions`.
5. If the interface needs the UI, add it to `kirin::extensions` (0009 describes how a call reaches the UI thread).
6. Add the interface to the extension that the tests build, and test its calls end to end.

## Conventions

These rules apply to every interface so that an author who has used one interface can guess how another works.

### Names and identifiers

- Functions that only read are named for what they return: `functions`, `info`, `references-to`.
- Functions that change something start with a verb: `set-annotation`, `remove-address-data`, `run-command`.
- Exported functions are named for what Kirin asks of the extension: `manifest`, `run-command`.
- **Extension IDs** are 1 to 64 ASCII characters of lowercase letters, digits, `-`, and `.`. They must start and end with a letter or digit, must not contain `..`, and must not be `kirin` or start with `kirin.`. These rules prevent namespace collisions with Kirin's own data and path traversal in storage folders (0012).
- **Local IDs** (commands, panels, preferences, menu groups) are 1 to 64 ASCII characters of lowercase letters, digits, and `-`, starting and ending with a letter or digit, and unique within the extension.

### Addresses and non-contiguous functions

An `address` is a virtual address in the program that the command runs on. A run sees one program: the program view in which the user ran the command. Programs with several address spaces or images are an open question.

A function's `extent` is a single bounding `[start, end)` range and can overlap other functions in binaries with non-contiguous or split function bodies. Because walking `instructions(function.extent.start, ...)` can therefore visit instructions of another function, the `functions` and `instructions` interfaces provide `function-blocks(entry)` (returning the function's disjoint `list<address-range>`) or `function-instructions(entry, start, limit)` so extensions can iterate a function's own instructions accurately.

### Pages

Lists that can be long are read in pages. Every paged function takes both a starting cursor and a `limit`:

- Address-ordered lists (`functions`, `instructions`, `references-to`, `addresses-with`) take `start: address` and `limit: u32`, returning items whose key is at or after `start` in ascending order. For `references-to(target, start, limit)`, items are sorted by `source` and `start` is the minimum `source` address.
- String-ordered lists (`storage::keys`) take `after: string` and `limit: u32`, returning keys strictly greater than `after` in lexicographical order (pass `""` for the first page).

Kirin returns at most `limit` items, capped at 4096 per call. The extension continues after the last returned item (stopping if the last address is `u64::MAX`) until a page comes back empty. Lists that are short by nature, such as the regions of a program, are returned whole.

### Errors

- A call that can fail for a reason the extension should handle returns `result<T, error>`. `error.denied` means a permission is missing (0005), and `error.invalid` means an argument is wrong, with a message for a developer.
- A call that cannot fail returns its value directly. An address with nothing at it is `none`, not an error.
- A trap ends the run. Kirin traps only when the extension uses the API in a way that can never work, such as calling `program` while Kirin reads the manifest.

### Snapshots and staged edits

Read calls answer from snapshots taken when the run started. Edits are staged and committed when the command returns successfully (0007). A read after an edit in the same run sees the edit.

### Text

Strings are UTF-8. Text that an extension shows to the user, such as command labels, dialog text, and messages, is shown as given, because Kirin's message catalog does not contain it. Localizing extension text is an open question.

### Records, not resources

Sections pass plain records rather than WIT resources (handles to objects that live in the host). Each call crosses a process boundary, so returning a whole record in one call is cheaper than reading a handle's fields one call at a time. A interface may use resources later for large or streamed data, such as the lines of decompiler output.

### Phases

Each function states when it may be called:

- while Kirin reads the manifest, only `log` is available;
- while a command runs, every interface is available (for commands with `applies-to: always` and no open program, `program` and project-editing interfaces trap or return `error.invalid` as documented);
- while a panel handles an event, every interface is available (0011);
- later parts may add phases, such as an event handler, with their own rules.

## Open questions

1. Should an extension be able to read programs other than the one in the active view, such as the other images of a project?
2. How should extension text be localized? One option is a table of strings per locale in the manifest.
3. Should the world be split into several worlds so that an extension that only reads the program cannot import `dialogs` at all? That would let Kirin show what an extension can do before it runs, but it multiplies the worlds that every version must keep.
