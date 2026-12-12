# Data model

This document describes how Kirin represents a program: the layers of information, the identifiers that tie them together, and where each layer is stored.

## Layers

A program on screen is built from five layers. Each layer has one owner and one place where it is stored.

| Layer | Contents | Owner | Stored in |
| --- | --- | --- | --- |
| Source bytes | The files that back memory, unchanged. | `kirin_analysis::source` | The original file, and a copy embedded in the project. |
| Loader interpretation | Architecture, memory regions, imports, exports and loader symbols. | `kirin_analysis` (`load/`) | Part of the `Program` snapshot. |
| Derived analysis | Functions, instructions, data, strings, debug information and library matches. | `kirin_analysis`, run and cached by `kirin_app::analysis` | The analysis cache. |
| User knowledge | Names, comments, types, classifications, function edits and decompiler annotations. | `kirin_project` and `kirin_app::knowledge` | The project file. |
| View state | Window layout, open panels, cursor, zoom and collapsed rows. | `kirin_app::session` and the desktop | `workspace.json` in the state folder. |

The layers differ in how they change. Source bytes never change. The loader interpretation and the derived analysis can be rebuilt from the bytes at any time. User knowledge cannot be rebuilt, so it survives reanalysis and loss of the cache. View state belongs to a window and carries no meaning about the program.

## Program

`kirin_core::program::Program` is an immutable snapshot of one program. It holds the loader interpretation and the derived analysis together: regions, memory blocks, linkage, functions, instructions and data.

- Snapshots are shared as `Arc<Program>`. A change produces a new snapshot with a higher `revision`.
- `Program::analysis` is `None` while a program is only loaded, which means it has bytes, regions and loader symbols but no discovered functions. It holds the analysis options once the program is analyzed.
- `Program::types` holds the user's types. This field is never written to the analysis cache, because the project file is its only source.
- `Program::debug` holds what the debug information says. It is cached with the analysis.

## Identifiers

Every identifier is a content hash written as `sha256:<hex>`.

- **Source identity** is the hash of a file's bytes. `kirin_analysis::source::identity` computes it.
- **Image identity** names one interpretation of bytes as a program. It is `Program::image`, and it is the key for the analysis cache, for project knowledge and for panels.

For an ordinary executable the two are the same value. They differ in two cases:

- **Raw images.** The image identity hashes the source identity together with every import setting: the processor, the instruction set and the memory map. The same file imported at two base addresses is two images.
- **Archive members.** The image identity hashes the archive's identity together with the member selector (`kirin_analysis::archive::identity`). The same object file in two archives is two images.

`Program::source_identity()` returns the identity of the file that backs a program, whichever kind it is.

A `Location` is an image identity, an address space and a virtual address. User knowledge is keyed by `Location`, so it always belongs to one interpretation.

## Project file

A project is a single SQLite file with the extension `.kirin`. `kirin_project::Store` manages it, and the schema is in `packages/kirin-project/src/schema.sql`.

| Table | Contents |
| --- | --- |
| `sources` | The bytes of every backing file, keyed by source identity. A project opens without the original files. |
| `images` | The programs in the project. One project can hold several, such as the members of a static library. |
| `assertions` | User knowledge: one value for each image, address and property. |
| `transactions`, `changes` | The undo history. Each transaction is one undo step with a label. |
| `extension_data` | Structured settings by namespace, such as the raw-import settings and analysis options of each program. |
| `project_meta` | The project revision and the undo cursor. |

An **assertion** is one fact the user stated: a `Location`, a property name and a value. Property names are namespaced. `annotation.*` properties add to the program without changing its code and data, such as `annotation.name`, `annotation.comment` and `annotation.signature`. `analysis.*` properties change what the program contains, such as `analysis.classification`, `analysis.function` and `analysis.seed`.

Every edit is a transaction that checks the project revision, so an edit based on stale state is refused. Undo and redo move a cursor through the transactions.

## Working copies

An open project is edited through a private working copy in the state folder (`kirin_app::project::working`). Edits and undo history are written to the working copy at once. The project file changes only when the user saves.

A working copy is locked by the process that uses it. A copy left behind by a process that stopped is offered for recovery at the next start.

## From bytes to the screen

1. **Import** loads a program: bytes, regions and loader symbols. Nothing is discovered yet.
2. **Analysis** asks the engine for functions and strings, reads debug information, matches library signatures and infers data. The result is the **baseline**: the snapshot that automatic analysis produced, with no user knowledge applied.
3. **Background decoding** (`kirin_app::analysis::decode`) keeps decoding functions after the view opens. It publishes new baselines with higher revisions.
4. **Composition** (`kirin_app::classification`) applies user knowledge to the baseline and produces the snapshot that panels show. The baseline is kept separately, so undoing an edit restores what analysis found.

A **seed** is an address where the user asked for disassembly. It is stored as an assertion, and analysis grows code from it. `Program::seeds` records the seeds that a baseline was grown from.

## Analysis cache

The baseline is cached in the cache folder, in one postcard file for each image identity. `kirin_app::analysis::open` reads and writes it. Mapped bytes are not cached: a restore reads them from the source file again.

The cache folder is named `analysis-<ANALYSIS_VERSION>-<engine version>`, so a cache is used only when all of these match the running application:

- The image identity, which names the file.
- The engine version (`kirin_analysis::ENGINE`).
- `ANALYSIS_VERSION`, which is the version of the analysis code in Kirin and in `packages/kirin-engine`, and of the cached types.
- The analysis options the program was analyzed with.

`ANALYSIS_VERSION` exists because a cache is reloaded and saved again in every session. Without it, results from older analysis code would stay in the cache after the code changed. Raise it for any change that makes a fresh analysis differ, including a change to the engine's output. Postcard is not self-describing, so a change to any type that `Program` holds must also raise it.

After each fresh analysis, Kirin removes every other `analysis-*` folder. It then removes the least recently used caches until the folder fits in 4 GiB, keeping the one it just wrote.

## Folders

`kirin_analysis::paths` names the folders. On Linux they follow the XDG variables.

| Folder | Contents |
| --- | --- |
| Cache | The analysis cache and unpacked sources. Everything here can be rebuilt. |
| Config | `preferences.json` and `keybindings.json`. |
| Data | Files the user keeps, such as library signature files. |
| State | Working copies, logs, `workspace.json` and `recent-files.json`. |
