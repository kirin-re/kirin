# 0004: API sections and conventions

**Status:** Draft. The `extensions` branch has one WIT file with the interfaces `types`, `host`, `program`, `project`, and `extension`. This part replaces that layout.

## Summary

The API is divided into *sections*. A section is one WIT interface that covers one area of Kirin, such as functions, annotations, menus, or dialogs. Every section has a module of its own in each layer (0001): a WIT file, a protocol module, an adapter module in the host, and a service module in Kirin. Adding a section adds one file to each of those places and does not touch the other sections.

## Sections

| Section | Kind | Contents | Part |
| --- | --- | --- | --- |
| `common` | types | `address`, `address-range`, `permission`, `error`. | this part |
| `extension` | export | `manifest` and `run-command`. | 0006 |
| `log` | import | Writing to Kirin's log. | this part |
| `commands` | import | The `command` and `invocation` records, and `progress` for a running command. | 0006 |
| `program` | import | Facts about the program, its regions and bytes, and the name shown at an address. | this part |
| `functions` | import | Listing functions and finding the function at an address. | this part |
| `instructions` | import | Decoded instructions. | this part |
| `references` | import | References to and from an address. | this part |
| `annotations` | import | Reading and setting names and comments. | 0007 |
| `menus` | types | Places where commands appear, used by the manifest. | 0008 |
| `dialogs` | import | Asking the user during a run. | 0009 |
| `ui` | types | Components that describe forms and panel content. | 0011 |
| `panels` | export | Opening, updating, saving, and closing the extension's panels. | 0011 |
| `settings` | import | Reading the values of the settings the manifest declares. | 0012 |
| `storage` | import | Values the extension keeps per user, per project, and per address. | 0012 |

Later sections are expected for user types, data items, strings, the decompiler, and events. The shared interface is called `common` rather than `types` so that a later section can be called `types` and cover data types.

The world lists every import section. An extension that does not use a section still links against it, but a section it never calls costs nothing.

## One module per section in each layer

| Layer | Location of the `functions` section |
| --- | --- |
| WIT | `kirin-extension-api/wit/since_vX/functions.wit` |
| Protocol | `kirin_extension_protocol::functions`, with its own `Call` and `Return` enums |
| Host | `kirin-extension-host/src/since_vX/functions.rs`, implementing the generated `functions::Host` trait |
| Service | `kirin_app::extensions::functions`, answering `functions::Call` against Kirin's state |

The protocol's top-level `Call` and `Return` enums have one variant per section, each wrapping that section's own enum:

```rust
pub enum Call {
    Program(program::Call),
    Functions(functions::Call),
    Annotations(annotations::Call),
    // …
}
```

The service layer dispatches on the outer variant and hands the inner call to the section's module. The section modules share the run's state, such as the snapshots and the staged edits, through one `Session` type, and each adds its own `impl Session` block in its own file.

### Adding a section

1. Write `<section>.wit` in the unreleased version's directory and import it in the world.
2. Add `kirin_extension_protocol::<section>` with its `Call`, `Return`, and data types, and a variant for it in the top-level enums.
3. Add the host adapter module for the unreleased version.
4. Add the service module in `kirin_app::extensions`.
5. If the section needs the UI, add it to `kirin::extensions` (0009 describes how a call reaches the UI thread).
6. Add the section to the extension that the tests build, and test its calls end to end.

## Conventions

These rules apply to every section, so that an author who has used one section can guess how another works.

### Names

- Functions that only read are named for what they return: `functions`, `info`, `references-to`.
- Functions that change something start with a verb: `set-annotation`, `run-command`.
- Exported functions are named for what Kirin asks of the extension: `manifest`, `run-command`.
- IDs that an extension chooses (extension, command, menu group) are lowercase, with digits and `-`. The extension ID may also contain `.`.

### Addresses

An `address` is a virtual address in the program that the command runs on. A run sees one program: the program view in which the user ran the command. Programs with several address spaces or images are an open question.

### Pages

Lists that can be long are read in pages. A call takes a start and a `limit`, and returns at most `limit` items, in a stable order. Kirin may return fewer items than asked, at most 4096. The extension continues after the last item until a page comes back empty. Lists that are short by nature, such as the regions of a program, are returned whole.

### Errors

- A call that can fail for a reason the extension should handle returns `result<T, error>`. `error.denied` means a permission is missing (0005), and `error.invalid` means an argument is wrong, with a message for a developer.
- A call that cannot fail returns its value directly. An address with nothing at it is `none`, not an error.
- A trap ends the run. Kirin traps only when the extension uses the API in a way that can never work, such as calling `program` while Kirin reads the manifest.

### Snapshots and staged edits

Read calls answer from snapshots taken when the run started. Edits are staged and committed when the command returns successfully (0007). A read after an edit in the same run sees the edit.

### Text

Strings are UTF-8. Text that an extension shows to the user, such as command labels, dialog text, and messages, is shown as given, because Kirin's message catalog does not contain it. Localizing extension text is an open question.

### Records, not resources

Sections pass plain records rather than WIT resources (handles to objects that live in the host). Each call crosses a process boundary, so returning a whole record in one call is cheaper than reading a handle's fields one call at a time. A section may use resources later for large or streamed data, such as the lines of decompiler output.

### Phases

Each function states when it may be called:

- while Kirin reads the manifest, only `log` is available;
- while a command runs, every section is available;
- while a panel handles an event, every section is available (0011);
- later parts may add phases, such as an event handler, with their own rules.

## Open questions

1. Should an extension be able to read programs other than the one in the active view, such as the other images of a project?
2. How should extension text be localized? One option is a table of strings per locale in the manifest.
3. Should the world be split into several worlds, so that an extension that only reads the program cannot import `dialogs` at all? That would let Kirin show what an extension can do before it runs, but it multiplies the worlds that every version must keep.
