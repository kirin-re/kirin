# Kirin Projects

This document outlines the structure of kirin project (.kirin) files.

A *project* is a file that stores the saved state of a user's work done in Kirin, as well as any resources required to restore that work across sessions.

The interface presented to users when they open a project is called a *workspace*. A single project is editable through a single workspace, and there may be multiple workspaces (and by extension multiple projects) open at once.

## File Format

Kirin projects are [SQLite](https://www.sqlite.org/) databases internally managed by the `kirin-project` crate. They use [`application_id`](https://www.sqlite.org/pragma.html#pragma_application_id) `0x4B49524E` (which is ASCII "KIRN") and also store a [`user_version`](https://www.sqlite.org/pragma.html#pragma_user_version) for compatibility purposes. Any breaking changes to the database schema or project format must bump this version number.

## Sources

Projects are designed in such a way that everything needed to open and edit them is contained inside the project. They shouldn't break when moving across different computers, and they shouldn't store details specific to the enviornment editing them (e.g. hardcoded paths).

Because of this, any files imported into a Kirin project are stored as a *source*, which is a copy of an imported file stored inside the database. Sources a dumb backing store strictly concerned with file contents.

Sources are stored in the `sources` table like such:


| Column | Type | Notes |
| --- | --- | --- |
| `id` | `TEXT` (PK) | Unique identifier hash (`sha256:<hex>`) used to deduplicate identical files and refer to a source. |
| `name` | `TEXT` | Original name of the file when it was imported. |
| `size` | `INTEGER` | File size in bytes (`>= 0`). |
| `bytes` | `BLOB` | Raw file contents (where `length(bytes) = size`). |

> [!NOTE]
> Sources aren't necessarily just for imported program files in kirin. Sources are also used for storing companion files used in analysis, like DWARF/PDB debug infomation and SWD files.
>
> This makes it so the initial analysis pass can be re-run from any system without passing around files.

## Programs

A *program* is an imported file that is (or will be) analyzed within Kirin. Each program is backed by a *primary source* and stores metadata needed to load and analyze it (e.g. display name, target processor, engine version, analysis options).

Kirin has three different flows for importing a program depending on its contents:


- **Known object files and executables** (e.g. ELF, PE, Mach-O, COFF), which contain useful metadata to analysis like segments, symbols, and entry points. Importing creates one `sources` row and one `programs` row whose `id` matches the source's `sha256:<hex>`.

- **Static library archives** (e.g. `.a`, `.lib`), which bundle multiple object files in an `ar` archive. The archive itself is stored as a single `sources` row, and each imported member becomes its own `programs` row pointing to that shared `primary_source`. Each member sets `member` to its `ar` selector (`name`, or `name#K` when duplicate names exist), and its `id` is derived from the archive hash and selector.

- **Raw binaries** (such as firmware images), which have no metadata and require the user to specify details like the processor architecture, memory map, and entry point. These settings are stored as JSON in `raw_import`, and the program's `id` is derived from the source file and import settings so the same file can be imported with different interpretations.

Programs are stored in the `programs` table:

| Column | Type | Notes |
| --- | --- | --- |
| `id` | `TEXT` (PK) | Content identity of the program (`sha256:<hex>`). |
| `name` | `TEXT` | Display name shown in the UI. Renaming a program updates this column. |
| `processor` | `TEXT` | Target processor / architecture reported by the loader or chosen during raw import. |
| `engine_version` | `TEXT` | Engine build tag (e.g. `kirin-v1.1022.1`) used to load the program. |
| `primary_source` | `TEXT` (FK) | `sources.id` backing this program's bytes (`NOT NULL REFERENCES sources(id)`). |
| `member` | `TEXT` | Nullable `ar` member selector for programs imported from a static library. |
| `raw_import` | `TEXT` | Nullable JSON-encoded `RawImage` settings for headerless binaries. |
| `analysis_options` | `TEXT` | Nullable JSON-encoded `AnalysisOptions` once the program has been analyzed. |
| `analysis_manual` | `INTEGER` | `0` or `1`. Set to `1` if the user explicitly chose to label the program by hand without running automatic analysis. |
