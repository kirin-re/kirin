# Project management plan

Status: phases 1–3 implemented (2026-11-28); phase 4 (recovery) is open.
Opening (`kirin.open-project`, Ctrl+O) and importing (`kirin.import`, Ctrl+I)
are separate commands. Replaces the hidden, autosaved per-binary
projects under `$XDG_DATA_HOME/kirin/projects/<hash>.kirin`, which are
ignored from now on (not read, moved or deleted).

## Decisions

- **Explicit save.** Importing a binary creates an *untitled* project.
  Edits mark it modified; Save / Save As write a `.kirin` file the user
  chooses; closing or quitting with unsaved changes asks Save / Don't Save /
  Cancel.
- **Sources are embedded.** A project file contains the bytes of every file
  it uses, so it opens anywhere on its own. Original paths are remembered as
  hints only.
- **Several file backings per project.** Storage, identities and APIs
  assume a project holds a *set* of sources and that memory regions name
  the source they are backed by.
- **Several programs per project** only for static libraries: the chosen
  members share one project (see "Static libraries" below).

## Storage (project schema 2)

```sql
CREATE TABLE sources (
    id TEXT PRIMARY KEY,            -- "sha256:<hex>" of the bytes
    name TEXT NOT NULL,             -- display name ("wine64", "boot.bin")
    original_path TEXT NOT NULL,    -- hint for relinking; may be stale
    size INTEGER NOT NULL,
    bytes BLOB NOT NULL
) STRICT;
-- images gain: primary_source TEXT NOT NULL REFERENCES sources(id)
```

- Sources are content-addressed and deduplicated: adding the same bytes
  twice is one row. Identity is the hash, never the path.
- The program's loader interpretation keeps referring to its primary source.
  Memory-layout backings become `Backing::File { source, offset,
  initialized }`; `source` is optional in stored JSON and defaults to the
  primary source, so today's layouts stay valid. Adding a second file to a
  project is "add source" plus regions that name it; nothing else in the
  schema changes.
- Engine access: Kuna needs a path. Each source is used from its original
  path when that file still hashes the same, otherwise materialized once to
  `$XDG_CACHE_HOME/kirin/sources/<hash>` (atomic write, verified). The raw
  container generator (`kirin-kuna/src/container.rs`) already assembles an
  ELF from regions; with several sources it reads each region's bytes from
  its own source.
- The analysis cache stays outside the project (derived, rebuildable, keyed
  by image identity). Workspace layout stays in the session file.
- Schema 1 files are refused with a clear message, unchanged on disk. No
  migration: Kirin is prerelease (see AGENTS.md).

## Working copy and saving

- Every open project has a private working database,
  `$XDG_STATE_HOME/kirin/working/<random>.kirin`. Edits, undo and redo
  commit there immediately, exactly as today, so a crash loses nothing.
- **Save** writes the working copy to the project file atomically
  (`VACUUM INTO` a temporary file beside the target, fsync, rename). Untitled
  projects go through Save As.
- **Modified** means the working revision differs from the revision last
  saved or opened. Shown as `•` on program tabs and in the window title.
- The working copy is deleted when its project is closed (saved or
  discarded). A leftover working copy at startup means a crash: the welcome
  screen offers *Recover unsaved work* (open it as modified, or discard).
  An index file beside the working copies records each one's project path
  and display name.

## Flow

| Action | Behavior |
| --- | --- |
| **Open project… (Ctrl+O)** | Opens a `.kirin` project, as saved. Only project files are offered. |
| **Import binary… (Ctrl+I)** | Imports a binary into a new untitled project (headerless files go through the raw-import wizard). Never opens a project file. |
| **Import as raw binary…** | Unchanged entry point; result is an untitled project. |
| **Save (Ctrl+S)** / **Save As… (Ctrl+Shift+S)** | Act on the active program view's project. |
| **Close project** | Closes every view of that project after the unsaved-changes prompt. Closing its last program view does the same. |
| **Quit / window close** | One prompt listing every modified project. |
| **Recent** | The welcome screen lists recent *projects* only (`.kirin` files saved or opened); imported binaries are not listed until saved. Raw projects show their interpretation. |
| **Session restore** | Restores views of saved projects; untitled ones were either saved or discarded at quit. |

Opening a project or binary whose program is already open focuses the
existing project instead of opening a second copy (panels and knowledge are
keyed by image identity; keying them by project is a later step if two
projects of one binary must be open at once).

## Phases

1. `kirin-project`: schema 2 with `sources`; create with sources, add and
   read sources, atomic save-to; tests for dedup, atomic save and schema 1
   refusal.
2. `kirin-application::project`: working copies, create from import, open
   from file, save, modified state, source materialization, recovery index.
   `Knowledge` is given its working path; `Knowledge::storage_path` and the
   hidden-project fallbacks in `open.rs` go away. Raw-import settings move
   from the `kirin.raw-import` extension lookup by hidden path to the
   project itself.
3. `kirin-desktop`: Open project…, Import binary…, Save, Save As, Close
   project commands and
   bindings; modified markers; prompts on closing a last view, Quit and
   window close; recent entries; session restore; welcome screen.
4. Recovery of leftover working copies on the welcome screen.
5. Docs (AGENTS.md storage section, ui-specification, status), fakeland
   checks of import → edit → save → reopen, discard, crash recovery and a
   moved original binary.

## Implementation notes (2026-11-28)

- Session restore needs the analysis cache; without it the view says to open
  the project again (opening reruns analysis off the GUI thread).
- Closing a project's last tab with changes asks; Cancel puts the same view
  back. Window close and Quit share one prompt.
- Untitled projects are closed at quit, so the session never restores a
  view it cannot reopen. Leftover working copies (crashes) remain on disk
  until phase 4 offers recovery.
- The modified mark compares revisions, so undoing back to the saved state
  still shows `•`.
- Verified in fakeland with `target/debug/kirin`: import → rename → `•` →
  Quit prompt → portal Save dialog → saved file; restart restored the view
  with the original binary moved (unpacked source); close-tab prompt with
  Cancel; Ctrl+S on a saved project clears `•`. Screenshots:
  `target/ui/proj/`.

## Several files per project (2026-11-28)

Done. Regions in the Memory regions window and the raw-import wizard choose
their file (the program's own, or one added with Add file…), which the
project embeds. Verified with the live raw-import test (a raw image whose
second region reads another file, through Kuna, saved and reopened with
both originals deleted) and in fakeland with `target/debug/kirin`: a
region added from `rom.bin`, saved, `rom.bin` deleted, the session restored
the region's bytes from the unpacked copy (`target/ui/proj/2*-*.png`,
`3*-*.png`). The wizard's Add file… is covered by the shared editor and the
live test, not yet clicked through in fakeland.

## Static libraries (2026-11-28)

Done. Importing an `ar` archive asks which members to import; they become
the programs of one untitled project (one embedded source, an image per
member, selectors in the `kirin.members` extension), each in its own view,
titled "project › member". Save, close, quit and session restore act on the
whole project. Verified with the live `archive` test and in fakeland with
`target/debug/kirin` on `/usr/lib64/libsysprof-capture-4.a`: picker,
filter, Select none, two members imported, all eleven imported, Save As,
quit and restore (`target/ui/ar/`, `target/ui/ar2/`). Not yet: adding
members to an open project later, and cross-member navigation (a call to
another member's export lands in External symbols).

## One project per window (2026-11-28)

Done. Each main window holds at most one project. Import binary in a window
with a project asks Add to it or New window; added files (any format,
archive members, raw images) become more programs of that project, with raw
settings stored per image (`kirin.raw-import` schema 3). Open project and
recent projects use the window unless it is occupied, else a new window; a
project or file open already is shown where it is. New window, Close window
(and the title bar's ×, which used to skip the unsaved prompt) close the
window's project first; the last window quits. The session saves every
window (`workspace.json` version 2; older files reset to the default
layout with a notice). Verified in fakeland with `target/debug/kirin`
(`target/ui/mw/`): old layout notice, project opened from recent, new
window, reopening an open project from another window, CLI import asking
Add/New window both ways, `true` added to the sysprof project, saved and
restored, closing a modified non-last window (Don't save) and the last
window's quit prompt. Not yet: raising another window is up to the
compositor (fakeland ignores it, so a toast says where the project is).
