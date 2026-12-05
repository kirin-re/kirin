# Working on Kirin

## Start here

Kirin is a native Rust binary-analysis application using GPUI Kit (on its
gpui-fast backend, Longbridge's GPUI fork; see the workspace `Cargo.toml`)
and Kuna. Read
`agents/docs/ui-specification.md`, `agents/docs/implementation-status.md`, `agents/docs/polish-audit.md`,
and the relevant parts of `agents/docs/program-view-plan.md` before substantial changes.
`agents/docs/graph-design-review.md`, `agents/docs/ui-review.md`, and `agents/docs/themes.md` provide
additional context. Older planning sections describe historical gaps; compare them
with current code and recent audit entries before treating them as outstanding.
Follow `agents/docs/writing.md` for all prose: interface text, comments, docs,
commit messages and reports.

The user prioritizes polish, responsiveness, intuitive behavior, and maintainable
boundaries. Complete authorized work, but respect an explicit stop immediately.
Do not interpret a pause or a new conversation as permission to resume old work.

## User preferences and collaboration

- Spawn subagents only for explicitly requested subtasks. Permission to use agents
  is not blanket permission to delegate unrelated work. Do not let child agents
  delegate further without authorization.
- Agents share the working directory. Assign narrow file ownership, communicate
  overlapping edits, and coordinate builds and screenshot captures.
- Preserve user edits. In particular, the main-window minimum was changed by the
  user to **400 × 320**, and the Inventory's (formerly Explorer's) memory-management button to **Edit**.
- Do not revert unfamiliar changes merely because they differ from a previous
  screenshot, plan, or agent's assumptions.
- Use short, concrete progress updates during sustained work. Explain actual
  findings and limitations rather than announcing plans repeatedly.
- Prefer action within the authorized scope. Avoid unnecessary approval prompts.
- Do not send external messages, publish, or perform destructive cleanup without
  appropriate authorization. Never broadly delete `/tmp` or shared build caches.

## Workspace and tooling

The working directory is `/home/tropical/Projects/kirin`. It was not a Git checkout
at the latest handoff; inspect the environment rather than assuming Git commands,
worktrees, diffs, or commits are available.

Cargo is available. Check `CARGO_TARGET_DIR` before builds:

- With it unset, the executable is `target/debug/kirin`.
- Earlier work used `CARGO_TARGET_DIR=/dev/shm/kirin-target`, producing
  `/dev/shm/kirin-target/debug/kirin`.
- These are separate build trees. A successful build in one does not update the
  other. Always state which executable a screenshot or manual check exercised.

Common checks:

```sh
cargo fmt --all -- --check
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo build -p kirin
```

Use targeted tests during iteration and required broader checks before delivery.
Avoid repeated full verification without a new change or unresolved concern.
Live engine tests are intentionally ignored by default:

```sh
KIRIN_KUNA="$PWD/runtime/kuna/kuna" cargo test -p kirin-analysis --test live -- --ignored
KIRIN_KUNA="$PWD/runtime/kuna/kuna" cargo test -p kirin-application --test raw_import -- --ignored
KIRIN_KUNA="$PWD/runtime/kuna/kuna" cargo test -p kirin-application --test user_types -- --ignored
```

Inspect other integration tests for their fixture/tool requirements. Do not claim
ignored tests passed merely because a normal workspace test run succeeded.

In desktop modules importing `gpui_kit::*`, use `#[core::prelude::v1::test]` for
ordinary Rust tests when the imported `test` macro causes recursive expansion.

Prefer `rg` and bounded file reads. Some research files, especially
`target/kuna-printer-research/tree.json`, contain enormous single lines: parse them
and print selected fields rather than emitting an entire matching line. Give
network probes explicit timeouts and clean up only processes you started.

## Package boundaries

- **kirin-model**: semantic locations, selections, immutable program snapshots,
  backing bytes, functions, references, pseudocode metadata, loader interpretation.
  Keep it independent of GUI, filesystem, process, and runtime APIs.
- **kirin-analysis**: the pinned engine protocol, process cancellation/budgets,
  loader metadata, validation, instruction conversion, decoding and
  decompilation. Do not make desktop widgets construct engine command lines.
  Its modules are grouped by what they do:
  - `kuna/`: running the engine. `mod.rs` holds `Kuna` (discovery, version,
    queries); `process` is one bounded, cancellable run, `memory` the
    memory policy and watchdog, `gate` which runs may start and how many,
    `server` the resident servers, `wire` the engine's JSON, and `input`
    the file the engine is given to read (raw-image and decode containers).
  - `load/`: a file as its loader reads it, before analysis. `mod.rs` holds
    `load_object` and the relocated bytes; `container`, `segment_memory`,
    `linkage` and `data_evidence` read objects, `relocatable` lays out
    object files, `archive` lists static libraries, `raw_image` maps raw
    images and `unwind` reads `.eh_frame`.
  - `decode/`: instructions and flow. `mod.rs` holds `Kuna::decode_*` and
    `Decoding`; `window` is one linear run and the cache of windows,
    `convert` turns a listing into instructions, `computed` resolves
    computed calls and jump tables, `descend` is recursive descent and the
    crawl, `session` is `DecodeSession`, beside `flow`, `constprop` and
    `isa`.
  - `signatures/`: matching signature files (`mod.rs`) and writing them
    (`export`).
  - At the top level: `analyze` (opening a program: `Kuna::load`,
    `Kuna::analyze` and their raw-image and archive-member forms),
    `decompile`, `source`, `paths` and `identifier`.

  `lib.rs` holds only `Error`, `TESTED_VERSION` and re-exports. Other
  packages name `Kuna`, `Cancellation`, `DecodeSession`, `archive`, `isa`,
  `server` and the memory and engine-count settings at the crate root, so
  moving an item between groups does not change their paths.
- **kirin-project**: SQLite persistence, assertions, revisions, undo/redo, durable
  extension data. Keep user knowledge separate from replaceable derived analysis.
- **kirin-application**: headless workflows, commands, knowledge composition,
  selection/navigation behavior, caching, background scheduling, projections.
  Its modules are grouped by subject:
  - At the top level: what the application itself keeps (`commands`,
    `keybindings`, `preferences`, `session`, `recent`, `diagnostics`),
    which view each panel follows (`navigation`, `context`, `identity`),
    what an address is called and refers to (`symbols`, `references`,
    `linkage`, `search`, `goto`) and the rows of other panels and windows
    (`inventory`, `strings`, `reference_listing`).
  - `analysis/`: derived facts. `open` imports and analyzes a program and
    keeps the analysis cache, `decode/` decodes in the background, `data`
    infers data and scans strings, `signatures` exports signature files.
  - `project/` (the `.kirin` file; `working` holds working copies, their
    locks and recovery), `knowledge/` (the user's assertions) and `types/`
    are the user's facts. `classification/` composes them over the
    analysis.
  - `program_view/`: the program view's model, as the desktop's
    `panels/program`. `mod.rs` holds `ProgramView`; `linear/`, `cursor`,
    `sticky`, `branch_arrows/`, `minimap`, `preview` and `copy` are the
    listing, `graph/` the graph, `assembly` and `bytes` the text of rows.
  - `memory/`: the memory map (`layout`, `overview`, block captions in
    `mod.rs`).
  - `decompile/`: `mod.rs` holds `DecompileRequest` and its runs, `edits`
    the edits a request saves, `annotations` what a request tells the
    engine, `selection` the addresses text stands for and `draft/` the
    text being typed; its other modules read or rewrite the output.

  Paths follow the folders (`kirin_application::analysis::open`,
  `kirin_application::program_view::linear`). A module split across
  files keeps its API at the module (`project::recover`,
  `decompile::engine_types`).
- **kirin** (the desktop application): GPUI entities, windows, focus, rendering and interaction.
  Its modules are grouped by kind:
  - At the top level, what the process shares: `assets`, `fonts`, `themes`,
    `keybindings`, `command_actions`, `retire`, `panel_hub`.
  - `workspace/`: a main window. `workspace/mod.rs` holds `Workspace`; its
    children hold every other `impl Workspace` (`commands`, `layout`, `tabs`,
    `menus`, `detached`, `project_files`, the import flows) and
    `workspaces`, the registry of windows.
  - `project/`: project state shared by the windows (`knowledge`,
    `analysis`, `recovery`, `cleanup`).
  - `panels/`: the dock's panels (`program`, `decompiler`, `companion`,
    `welcome`, `placeholder`); `panels/mod.rs` registers each kind for
    saved layouts. The program view's parts (`graph_view`, `decode`,
    `classification`, `linear_*`, `listing_selection`, `context_menu`) are
    children of `program`.
  - `windows/` (windows of their own: `types`, `strings`, `references`,
    `memory`, `preferences`, `shortcuts`, `about`), `forms/` (dialog forms
    that edit one thing: `function`, `field`, `signature`,
    `classification`) and `widgets/` (components the others share).

  A module's folder says what kind of thing it is, so names carry no `_ui`,
  `_panel` or `_form` suffix. Several share a name with the
  `kirin_application` module they present (`project::knowledge`,
  `windows::types`, `panels::program::decode`): where both are in scope,
  write the desktop one by its `crate::` path. Below, such a module is
  named with its group (`project::analysis::start`); the rest by file name
  alone (`detached.rs`).

  `Workspace`'s fields are private to `workspace/` and `ProgramPanel`'s
  (all but `view` and `focus`) to `panels/program/`: put a new `impl`
  block of either in that family instead of widening a field. `main.rs`
  holds startup only. Prefer small feature modules over growing panel
  implementations.

In every package, a module with children is `name/mod.rs`. Do not put
`name.rs` beside a `name/` folder; the user prefers the module's code inside
its folder.

Kuna is the sole analysis backend. Ghidra is a comparison/reference implementation,
not a second backend or a project-format compatibility target. Do not build a
speculative multi-backend abstraction.

## Storage, identity and history

Kirin is prerelease software. Breaking changes are fine: do not add
migration or compatibility code for earlier project, cache, layout,
preference or keybinding formats, and do not add version numbers merely to
reject older files. Do not avoid a rename or redesign because it breaks
saved state.

Projects are SQLite `.kirin` files. The user explicitly rejected a JSON project
format and did not request migration from the discarded format. Separate cache,
workspace-layout, preferences and recent-file JSON are not the project database.
Structured extension payloads can live inside SQLite.

Projects are saved explicitly (`agents/docs/project-management-plan.md`). Import binary
(`kirin.import`, Ctrl+I) makes an untitled project, or adds to the window's
project (see one project per window below); Open project
(`kirin.open-project`, Ctrl+O) opens a file; Save / Save As / Close project and
Quit act on it, asking Save / Don't save / Cancel when it changed. Each open
project edits a private working copy under `$XDG_STATE_HOME/kirin/working`
(`kirin_application::project`), so edits and undo history are durable at once
while the project file changes only on Save (`Store::save_to`, atomic `VACUUM
INTO`). The file embeds every backing file in the `sources` table
(content-addressed, deduplicated; a project may hold several). The engine
reads the original file while it still hashes the same, else a copy unpacked
to `$XDG_CACHE_HOME/kirin/sources`. Every embedded file is registered by
identity (`kirin_analysis::source::register`/`by_identity`) when a project opens
or a file is added, so anything can read a file by its hash.

Memory regions may read any embedded file. `MemoryBlock::source`,
`RawRegion::source` and `memory::layout::Backing::File::source` name the file
by identity; absent means the program's own file (keep that the default so
plain layouts are unchanged). A raw image's identity hashes its settings, so
the files its regions read are part of it. The raw-import ELF wrapper and
`raw_image::inspect` read each region from its own file. The region editor's
File choice and Add file… embed files (`project::add_source`; the import
wizard uses `project::identify`, and `project::create` embeds what the
import's regions read). Remapping an object's region to another file excludes
that range from native analysis, like any other remapping.
Desktop project state (file, saved revision, modified) is `project::knowledge::State`
keyed by image; `workspace/project_files.rs` holds the commands and prompts. Session restore
reopens saved projects only (an untitled project's window comes back empty). The old hidden per-binary projects under
`$XDG_DATA_HOME/kirin/projects` are ignored: never read, move or delete them.
A working copy in use is locked by its process (`COPY.lock`, `File::try_lock`),
and `COPY.json` (`project::Owner`) names its project file and the revision
that file holds; Save rewrites it. At startup `project::orphans` lists
unlocked copies whose revision differs (unchanged ones are deleted quietly)
and `project/recovery.rs` offers Recover (`project::recover`: opened as its
project, changes still unsaved; untitled stays untitled) or Discard (two
clicks). Copies left as they are are offered again.

Diagnostics (`kirin_application::diagnostics`, initialised first in `main`):
a `flexi_logger` logger writing `$XDG_STATE_HOME/kirin/logs/kirin.log`
(Kirin's targets at info, GPUI and others at warn; rotated past 4 MiB, the
previous file kept as `kirin_<time>…log`; echoed to stderr when it is a
terminal) and a panic hook writing `logs/crashes/crash-<time>-<pid>.txt`
(versions, OS, thread, location, message, backtrace, the process's last 300
lines of the log file; 20 kept). The next
start shows the newest unseen report in the same dialog (Copy report, Show
report) and marks it seen (`.seen`). Help → Show logs opens the folder.
Log events, not frames: engine runs stopped for memory, time or output or
killed by a signal (`process::log_outcome`), server failures, imports,
analyses, project open/save/close, and every Warning/Error toast and
banner. Use `log::warn!(target: "kirin::…")` rather than `eprintln!`.
Nothing is sent anywhere. A native crash (a signal, not a panic) writes no
report; recovery still covers its projects.

A project may hold several programs: the members of a static library, or
any files added to it. The store's `images` keep insertion order (`ORDER BY
rowid`); `project::open` returns `Opened::programs` (each with name, source,
raw settings from `kirin.raw-import` and `member` selector from
`kirin.members`, both keyed by image) and `project::add_program` adds one,
embedding its source and the files its raw regions read. The desktop's
`hub.knowledge` is `project::knowledge::Projects`: one `State` found by any of its
images (`State::images`, per-image `sources` and `names`); closing a project
closes every view of all its programs, and their tabs read "project › member".

One project per main window, as VS Code holds one folder per window
(`workspaces.rs`). `State::window` is the window's id (`workspaces::id`,
the `WindowId` of `navigation::Sources`; program views register under the
window the dock placed them in, so never hard-code a window). Import binary
in a window with a project asks Add to it or New window
(`import_target.rs`; `Workspace::import_into` carries the choice through the
raw and archive wizards). Open project uses the window unless it is occupied,
then a new one; a project or file open already is shown where it is, with a
toast in the asking window, since compositors may refuse to raise another.
New window (Ctrl+Shift+N) and Close window (Ctrl+Shift+W, also the title
bar's ×) exist; closing a window asks about its unsaved project, and closing
the last one quits. The session (`workspace.json`, version 2) lists every
window's size and dock layout; an older single-window file is replaced by
the default layout with a notice. Recent files are app-wide too. Files dropped on a window (`file_drop.rs`) take
the same paths: a project (by its SQLite header, `project::is_project`)
opens as Open project, each further project in a new window, and the first
other file imports as Import binary; the rest are named in a toast. Drops
are ignored while a dialog is open. Events on
the shared `PanelHub` (`RevealProgram`, `ViewsClosed`) are handled only by
the workspace of the window they concern.

Detached windows (`detached.rs`, an experiment the user may drop): one
item in each panel's ⋯ menu (`detached::menu_item`: Detach panel, or
Reattach panel in a detached window) and one command (`kirin.detach-panel`,
View menu, acting on the focused panel) put a panel, live, into a window of
its own that belongs to its main window, or back (program views in the
middle, others in their sidebar). The panel is taken
out without being closed (`detached::take`; `ProgramPanel::on_removed`
checks `detached::moving`). `workspaces::id` answers the main window's id
for a detached window (`own_id` is the window's own), so its panels count
as that window's project and follow its views. A detached window has its
own dock and no title bar: its tab bar moves the window
(`detached::title_area`, used by the dock skin), double-click maximizes,
and the top corner groups (`detached::corner_groups`) end with the window
buttons the desktop's layout and the window manager allow
(`detached::window_buttons`). A window's only panel has no close button
of its own there. A tab dragged out of any
window of the family (`detached::drag_out` on both roots) lands, after
the release, in the tab group under the pointer of another window of the
same main window (`GROUPS`, painted bounds by window and node), else that
window's usual place, else, released outside, in a new detached window.
Wayland keeps the drag's events with its source window, even over a
window above it, so the window under the pointer is found once it hears
the pointer entered: at once on most compositors, at the next motion on
Smithay's (fakeland), so `released` waits up to half a second. A detached
window's only panel is dragged by its title text (`dock_skin`'s
`TITLE_DRAG`, handed from the tab bar to `tab_title`). Everywhere in a
detached window, a press on a panel's handle (a tab, or the title text of
a panel alone in its group: `detached::handle_pressed`, keyed by the
press position) drags the panel and any other press on a tab bar moves
the window; the move starts in the capture phase, ahead of the dock's
drag of a lone panel's header, which spans all of it. No drop preview
shows in another window: Wayland tells an app neither where its windows
are nor, during a drag, anything in the window under the pointer.
Its commands run through the main window's `execute_command` with the
detached window, except those that arrange the main dock or open the
sidebars, which run in the main window; the command palette opens where it
was asked for (`Palette::window`). Closing it (its ×, Ctrl+Shift+W, the
compositor) closes its panels as their tabs would, asking about a
project whose last view it holds (`Workspace::close_detached`); Reattach
panel is the way back. Closing its project or main window closes it; one
left without panels closes. Reset layout first gathers every detached
window's panels into the main window (`detached::gather`), since detached
windows are part of the layout. The session saves it under its main window
(`WindowState::detached`). The decompiler re-subscribes to its editor in
each window (`on_added_to`), since those handlers read the window's focus.
Windows open from a task, never `cx.defer`: deferred effects can run inside
a Wayland callback and panic. fakeland ignores move requests, so moving a
window by its tab bar is unverified there, and it reports no minimize or
maximize, so only close shows.

Preserve these distinctions:

- Immutable source bytes and their content hash.
- Loader interpretation: architecture, ISA mode, base, entry and initial mapping
  (a raw image's entry is an analysis option instead, `AnalysisOptions::entry`).
- Derived facts, which may be rebuilt.
- User assertions, which survive reanalysis and cache loss.
- Workspace view state, which should not become semantic project knowledge.

The same bytes interpreted at different bases or for different architectures must
not collide in caches, panel source bindings, or project knowledge. Never compare
a configured raw-image ID directly with a source-file hash. Use
`Program::source_identity()` for source verification.

User mutations require revision checks and coherent undo/redo. Range disassembly
and undefine already participate in project history. Workspace shortcuts are
scoped away from Input/Dialog contexts so text-field undo stays local. Preserve
history across reopening and recompose facts over the immutable baseline.

The analysis cache is rejected unless its Kuna version and
`open::ANALYSIS_VERSION` match. Raise `ANALYSIS_VERSION` with any change that
makes fresh analysis differ (discovery, decoding, crawling, data inference):
caches are reloaded and saved again every session, so without it results from
older analysis code survive every later fix.

Avoid serializing full mapped byte buffers into the analysis cache. Cache writes
must not allow an older snapshot to overwrite a newer published revision.

## Analysis and performance

Kuna is pinned to **1.1011-kirin.15**, bundled at `runtime/kuna/kuna`. Verify
compatibility rather than silently accepting a different executable.
`KIRIN_KUNA` selects an explicit engine for tests. The bundled binary embeds
processor specifications; `kuna specs` is not a language catalog.

That version is a private fork, `~/Projects/kuna` (GitHub
`tropicaaal/kuna-kirin`, private; pushing to upstream is disabled there). It is
upstream v1.1011 plus a short patch series on branch `kirin-server`; read its
`kirin/README.md` before changing it. Every patch but one is opt-in, so
default output stays upstream's. Today there are twelve:

- `--tokens` adds a verified token map to `decompile --json`. Field tokens name
  their owning type and offset.
- `--types-first` parses `typedef` directives before the load-time passes, so
  a caller's layouts win over those Kuna's DWARF pass interns (it does so even
  with `--option dwarf off`, which Kirin passes for C).
- `kuna serve` keeps one program loaded and answers decompile requests over
  newline-delimited JSON on its standard streams. Its first request installs
  types as exact layouts (size, alignment, every field's offset, bit-fields
  by unit and bit) before the load-time passes, so packed and padded records
  need no grammar extension. On Unix each request runs in a forked
  copy-on-write child, so answers equal a fresh `kuna decompile`, requests run
  in parallel, and `cancel` or a crash loses only that request.
  Its `identify` request (PATCHLEVEL 4; 5 adds each name's file) runs the engine's FLIRT and
  function-ID matchers at function starts the caller lists, over a listing
  grown from them, so raw images and later finds are matched too.
  `signature-records` and `write-signatures` (PATCHLEVEL 6) are its
  reverse: they fingerprint named functions with the same code and write
  a `.fid` or `.sig` (address-encoding operand bytes left variable).

- `raw-pcode --past-undecodable` (PATCHLEVEL 7) goes on past code units
  that do not lift, listing them as `skipped`, instead of stopping at the
  first; rows are still what the engine lifts at their own addresses.

- Splitting a merged variable (PATCHLEVEL 8), Ghidra's "Split Out As New
  Variable": `--tokens` gives each token of a variable whose values carry
  more than one merge group a `split` (data-flow hash, its anchor address,
  size; one per group), and `serve`'s `decompile` takes `splits`, mapped as
  unnamed, unlocked, isolated Symbols before the first pass, so the request's
  `name` and `type` directives read the split output. The answer says per
  split whether its value ended up in a variable of its own.

- Forcing a union field (PATCHLEVEL 9), Ghidra's "Force Union Field":
  `--tokens` gives each field token of a union a `facet` (the reading
  edge's data-flow hash and anchor, the union and its field names), and
  `serve`'s `decompile` takes `facets` (edge plus field index), mapped as
  `UnionFacetSymbol`s. The answer says per facet whether it held.

- Constants (PATCHLEVEL 10): `--tokens` gives each integer constant token
  a `constant` (reading instruction, value, size), the identity upstream's
  `format <addr> <format> <value>` directive takes; its format word may be
  `equate:NAMES` (`READ|WRITE`, `~EXEC`), which the C printer shows as those
  names (Ghidra's `pushEquate`, unported upstream), with Rust's `!` and
  Go's `^` for `~`; `char:ascii` prints an ASCII character literal valid
  in the output language (C and Go `'A'`, Rust `b'A'` on one byte only).
  Go's converted constants take the same path.

- Call sites (PATCHLEVEL 11): `--tokens` gives every token of a call
  expression a `call` (the call instruction, and the prototype it is read
  with as C: a locked one as it is, else the call's own arguments and
  result), which upstream's `callproto <addr> <decl>` directive overrides.

- Decoding on a loaded program (PATCHLEVEL 12): `kuna serve --decode`
  answers `run` requests, a `raw-pcode` or `disassemble` command line, by
  running the command unchanged in a forked child that is handed the
  program the run would load, loaded once in the server. Output equals a
  separate run's, byte for byte.

- Rust v0 names in Mach-O (PATCHLEVEL 13, the one fix to default output):
  the demangler admits `__R…`, Mach-O's spelling of `_R…`.

- Demangling names (PATCHLEVEL 14): `kuna demangle` reads names on stdin,
  one per line, and prints a JSON array of each as the engine names
  functions (`demangle_name`), `null` where it is not mangled. It loads no
  program (6,000 names in ~13 ms). Kirin runs it once per load
  (`Kuna::demangle_names`, input through `process::run_with_input`) over
  import and export names and loader labels, with Mach-O's leading `_`
  dropped as the engine drops it. Imports and exports keep their link
  name as identity and gain `Import::demangled`/`Export::demangled`,
  shown by `display()` in the Inventory (hover shows the raw name), the
  listing's externals and Ctrl+click lookup; labels are only shown, so
  `Program::labels` holds the demangled names.

- Display As on an array index (PATCHLEVEL 15, a fix): Kuna's
  `castarith` makes `((int *)p)[0xd]` from `p + 0x34` after dynamic
  Symbols are bound, so a `format` on that index was always refused as
  not found again; it now anchors to the byte offset the index replaced.

(Branch `kirin`, PATCHLEVEL 2, holds the older grammar patch for
`__attribute__((packed))`; the server replaced it.)

Decompiles go through the server (`kirin-analysis/src/kuna/server.rs`). Servers are
pooled (two at most, ten idle minutes) by engine, input, load flags and
`EngineTypes`, so a type edit loads a new one (about a second for a few MiB
of code; a request after that costs only its function). Requests take an
engine slot (`gate::acquire`) like any engine run, the server runs under
the same memory cap and watchdog, and each child under `RLIMIT_DATA` of its
data segment plus the cap. The last 32 successful replies are kept by server key
and request (`server::REPLIES`), since a reply depends on nothing else: a
rename re-reads results the panel already had (0.23 s to 0.03 s on a
pepakura function) and a retype runs only the annotated decompile. They
go with their program's servers. Closing a project stops its servers
(`decompile::release`). Decoding runs (`raw-pcode`, `disassemble`) go to a
decode server on Unix (`server::decode`, called from
`process::run_output_with_priority`): one per engine, pooled apart from the
decompile servers, stopped when any project closes. Each run still takes an
engine slot, and the child's peak memory is recorded like a background
engine's. Decode containers are then read whole, not as slices. A request
the server cannot answer (it did not start, stopped, crashed or ran out of
memory) runs as a separate process; `KIRIN_DECODE_SERVER=0` turns the
server off. Discovery and strings still run the CLI.

Keep new fork code in `kirin_*` files with marked one-line hooks, and list every
hook in the fork README. Move to a new upstream release with
`kirin/rebase.sh latest`, then `kirin/check.sh`, then
`kirin/build.sh runtime/kuna/kuna`, then update `TESTED_VERSION` and run the
live tests.

- Keep expensive IO, hashing, analysis and indexing off the GUI thread.
- Preserve cancellation and generation guards. Never publish results for an old
  open request, closed source view, or different image.
- Retain original byte backing independently of decoded instructions. Undecoded
  bytes are available bytes with no instruction/data classification, not holes.
- Keep listing rendering virtualized. Avoid scanning full inventories or cloning
  instruction strings on every row/render. Shared `Arc` backing and indexed range
  lookups are deliberate existing optimizations.
- Large binaries (reference: `/usr/bin/dockerd`, 113 MB Go x86-64 PIE,
  109k functions, sha256 `ae2941b9d2d2…`). Never scan `program.functions` or
  `program.data` per row, per render or per function: `Program::functions`
  is `Functions`, a list with a lazily built extent index (`at`,
  `starting_at`, `next_start`, `previous_start`; any mutable access drops
  it), and `Program::data_at` binary-searches data, which is kept sorted.
  Menus evaluate every command's availability while rendering; jumps that
  walk a run of code are memoized per view (`ProgramView::walks`). The
  Inventory groups its rows once per rebuild (`Grouped`), not per frame.
  Replaced snapshots, background batches' snapshots that are not kept (rejected, unchanged or cancelled) and Inventory rows go to `retire.rs`, which frees them
  on a background thread once only it holds them: freeing a large program
  on the GUI thread stalled it for up to a second, often from a stale
  element closure. The desktop binary uses mimalloc (the user approved the
  dependency): glibc's arena locks made the GUI thread wait on background
  threads cloning and freeing programs.
- Background batches decode for four times the previous batch's
  whole-program overhead (clone, call targets, inference, snapshot),
  clamped to 250 ms - 2 s and at most 16 jobs; a prioritized job (the
  function the user is viewing) ends its batch at once. Data inference runs
  at most every 2 s and never more than an eighth of the time.
  `analysis::data::text_at` reads one window and scans each encoding once.
  At 1.1007-kirin.3 / `ANALYSIS_VERSION` 17, warm cache, 60 s headless
  (`analysis_benchmark`, engine plus Kirin): dockerd decodes ~9,100 of
  109,046 functions (700k instructions), 0 failed, batches median 3.1 s,
  snapshot ≤ 0.6 s, `function_at` ~80 ns, 1.2 GB peak. Before: 0
  instructions (every job timed out at a 20 s load). In the GUI (release,
  fakeland, 1400×900, `fakeland ctl scroll X Y DY --smooth 4s`; separate
  `scroll` calls arrive too slowly to measure frame rate) scrolling during
  parallel decoding runs at 57 fps (p99 21 ms); HEAD before this work drew
  ~12 fps.
- Decompiler post-processing (`decompile::syntax::parse`, run by the
  locals, declaration, calls and references steps) receives every function
  name; `project_c_names` indexes them by prefix. Comparing each name at
  every position of the output took 32 s for one dockerd function
  (`net/http.(*conn).serve`), where Go names are mostly not identifiers.
  Now a dockerd decompile spends 0.2-0.5 s in the engine and 0.1-0.25 s in
  Kirin; the first one in a session also starts the server (~3 s).
- Import (the "Importing" banner) is mostly Kuna's function inventory
  (`kuna functions`, 70-90% of it). It runs with `--jobs auto` (parallel
  discovery lanes, the serial inventory byte for byte; serial again if the
  watchdog stops it): typst (30 MB Rust) imports in 3.8 s instead of 9.4 s.
  Go and metadata-driven inventories do not use the lanes. Kirin's own
  share on dockerd is ~1.5 s: hashing 0.4, load and entry decode 0.5,
  inference 0.3, the first cache write 0.4.
- Background known-function decoding is bounded, cancellable, fair and supports
  pause/resume. Large functions may be deferred; do not remove budgets to make a
  fixture appear complete. A job joins touching functions up to 64 KiB; one
  function alone may be up to 1 MiB (`decode::LARGEST_FUNCTION`: Rust
  functions of 70-80 KiB were never decoded), read in one window whose
  output `split_listing` divides as needed.
- Instructions clone without allocating (`kirin_model::encoding`): bytes
  inline (`InstructionBytes`, 22 bytes, heap past that) and memory
  references shared (`References`, none when empty), since every batch
  clones the program. On typst (6.1M instructions) that decoded 16% more in
  60 s and lowered the peak.
- There is no input-size guard. Sources open through
  `kirin-analysis/src/source.rs`: files of 64 MiB or more are memory-mapped and shared as zero-copy `Bytes`, and
  identities are cached per file stamp. Engine memory is the real limit: every
  Kuna process runs under a portable resident-memory watchdog (plus a data rlimit
  backstop on Unix other than macOS, whose allocator it does not limit) set by Preferences → Analysis. Benchmark large inputs only
  inside an external memory cap; an uncapped run here once triggered the kernel
  OOM killer against the user's desktop applications.
- Distinguish loader facts, user overrides and analysis exclusions. Remapping bytes
  must not leave stale instructions or decompile against a different native map.
- Benchmark representative installed binaries. Record
  file size/hash, engine version, cold/warm state and what the timing includes.
  `target/benchmarks/system/run.py TAG [name...]` analyses a corpus of
  installed binaries (C, C++, Rust, Go, static, shared libraries, MinGW and
  Wine PEs for x86-64 and i386, EFI x64/AArch64, PowerPC/SPARC firmware)
  cold until idle, each under a 14 GB cap, and scores function starts
  against symbols (own `.symtab`, Fedora MiniDebugInfo, dynsym; PE COFF
  symbols plus `.pdata`) and instructions against llvm-objdump inside
  symbol extents; `--rescore TAG` scores saved runs again, `extras.py TAG
  NAME` classifies starts no symbol names. PLT stubs are not counted as
  extra. Wine's `__wine_spec_relay_entry_point_N` thunks are reached only
  through Wine's relay table and stay undiscovered; i386 COFF symbol tables
  are incomplete, so their extras are not errors.

## Memory blocks

ELF sections and segments describe overlapping bytes. The resolver produces
nonoverlapping primary blocks: section names take precedence for equivalent
file-to-memory mappings, while containing load-segment permissions usually win.
Segment remainders are legitimate mapped gaps, not duplicate copies. Conflicting
or alternative mappings are preserved in separate overlay address spaces.
Mach-O goes through the same resolver (`kirin-analysis/src/load/segment_memory.rs`),
except that a section narrows its segment's permissions: only sections that
hold instructions are executable, as in Ghidra, so `__cstring` inside the
r-x `__TEXT` is data and its strings are kept.

Never resolve overlaps using addresses alone; file offsets/backing matter. Keep
half-open ranges and overflow checks consistent. Support instructions/functions
across adjacent resolved block boundaries where the backing permits it.

Repeated block names receive address suffixes in display labels without renaming
stored loader/user names. Overlay navigation must not jump into a primary view at
the same numeric address. Manager actions are bound to their own source image,
not whichever unrelated program happens to be active.

The memory overview uses at most 512 paint bins per space plus sorted exact spans
for hit testing. Keep gaps blank, spaces separate, selected blocks visible, and
near-u64-max arithmetic precise. Numeric range arithmetic precedes float scaling.

Primary backing changes currently exclude affected native analysis and disable
decompilation until the original mapping is restored. Do not conceal this limit.

## Static libraries and object files

Import binary on an `ar` archive (`open::is_archive`) lists its members
(`kuna functions LIB --member --json`) in a picker (`workspace/archive_import.rs`:
filter, checkboxes, Select all/none; non-objects disabled) and imports the
chosen ones into **one** untitled project, a view per member. The user
rejected a project-per-member option. Members are named by the engine's
selector (`name`, or `name#K` for duplicate names) and every engine call
passes `--member` (`input::for_program`). A member's image is
`archive::identity` (archive hash + selector); `Program::member` holds both,
and `source_identity()` is the archive's. A thin archive's members are the
files it names (selector = path, resolved against the archive's directory):
`OpenRequest::import_member` imports each as its own object file, so the
project embeds those files and no member selector is stored. Files of one
name are told apart by directory (`project::distinct_names`, at import and
on open), and program tabs and the status file picker read those per-image
names (`State::names`).

Relocatable objects, ELF `.o` and COFF `.obj` (standalone or members, so
MSVC-style `.lib` static libraries too), load through
`kirin-analysis/src/load/relocatable.rs`, which mirrors Kuna's layout: loaded
sections with a size (ELF: allocated; COFF: all but discardable, removed
and informational, so `.debug$S` takes no space; `.bss` does) in section
order from 0x400000, each aligned to its own alignment; every load checks it
against the inventory's
`object_location`s and fails loudly on disagreement. Bytes are the
engine's *relocated* ones (`kuna read 0x400000-END --addr --json`), also on
cache restore (`loaded_memory`). Externals sit after the sections (next 4
KiB boundary plus 4 KiB), 0x10 apart, without bytes. Kuna lists an ELF
object's externals as functions; a COFF object's it places silently, in
symbol table order, so Kirin assigns those itself (`Layout::unlisted_externals`).
When the engine discovers no functions (hand-written assembly: only
untyped labels), the object still opens with no functions: its labels
stay plain labels and its externals are placed as unlisted ones. The first
label of each executable section is decoded along its flow at load, as a
seed is (`Decoding::Seed`, into no function); later labels may name data,
such as a string passed to `printf`, and decode only if flow reaches them
or the user disassembles there (C). Functions the user creates (P) take the
loader label at their start as their name (`knowledge::functions::apply`).
Every named symbol is kept as a plain label (`Program::labels`, the loader's;
functions' own names are dropped from it): `symbols::label` (the user's,
else the loader's) shows inline in the listing, names data analysis only
typed by address (`symbols::name` puts labels before data labels), and the
finder lists labels (`MatchKind::Label`). Objects Kirin laid out are
`Program::relocatable`: their code holds absolute addresses, so in-image
immediates become Address references as in raw images.
They become `Import::address`, an "External symbols" region, and
names in the listing (`symbols::name`), Inventory and decompiler. Their rows
show `??` (no per-symbol labels there yet). Relocations are not read into
data analysis. Mach-O objects are refused: Kuna 1.1007 loads them at their
own section addresses but applies no relocations (every call and data
reference points at the next instruction) and reports no `object_location`. GNU, BSD (long names) and COFF archives list through Kuna.
Live tests: `kirin-analysis --test live` (archive layout) and
`kirin-application --test archive` (one project, save, reopen without cache
or library; thin archives; COFF object and `.lib`).

## Import, then analysis

Importing only loads a program (`Kuna::load`, `OpenRequest::open(path,
None)`): bytes, regions, loader symbols as labels, a relocatable object's
relocated bytes; no inventory, strings, data inference or debug layer.
Background decoding of such a program (it still decodes what the user
disassembles) runs no strings inventory or data inference either.
`Program::analysis` is `None` until it is analyzed. The view opens at once
and the Analysis options dialog (`project/analysis.rs`, modal) appears over it:
DWARF and PDB types (`AnalysisOptions::dwarf`/`pdb`, read by
`types::debug::layer`; DWARF off also passes `--option dwarf off` to the
decompiler; each row appears only when the file has it,
`types::debug::available`, else "No debug information available for this
program."; a PE whose PDB is not found shows its name and Choose…, which
accepts only a PDB of matching GUID and age, `pdb::choose`, registering it
so analysis reads it and the project embeds it; since the engine never sees
that PDB, debug-info function names name placeholder functions,
`debug::name_functions`), library signatures (the fixed folder
`$XDG_DATA_HOME/kirin/signatures` and its subfolders, which the user does
not configure, plus files chosen for this analysis alone), and discovery lanes (`--jobs`). Not now leaves it
unanalyzed: the view's notice offers Analyze…, as does Analysis → Analyze
program… (`kirin.analyze`). The notice's × labels the program by hand
(`project::set_manual`, the `manual` list of `kirin.analysis`; analyzing
clears it), so it stops asking. On an analyzed program the dialog starts
from that program's options (`AnalysisOptions::folder` says whether the
folder was used; its own files are those outside the folder) and offers
Cancel, Reanalyze and Apply: Apply (`project::analysis::apply`) changes only how
functions are named from now on, without analyzing again: a new baseline
revision with the options, `identified` cleared when files were added, the
cache checkpointed and the options recorded. Matches whose file is no
longer used do not name functions created later. DWARF/PDB changes need
Reanalyze, as does a raw image's entry point. Retry function decoding is only in the listing's context menu,
under its Function submenu with the other function commands.
Analyze saves its choices (not the one-off files or an entry point) as the
defaults the dialog starts from; every import asks (there is no preference to skip the
dialog, at the user's request). Raw images too: the wizard only loads them
(`run_raw(.., None)`, `Kuna::load_raw`: no functions, strings or data), and
analysis is asked for like any other import. For a raw image the dialog
asks where analysis starts (Entry point, optional, hexadecimal, checked by
`RawImage::validate_entry`: code from a file, aligned) and hides Function
discovery, which never runs on raw images.

`project::analysis::start` runs `OpenRequest::analyze` in the background
(`PanelHub::analyzing`, a notice with Cancel in the view, Analysis → Cancel
analysis); the result replaces the loaded baseline with a later revision
(`panels::program::decode::replace_baseline`, as a seed rebuild does). The cache is reused
only when its `Program::analysis` equals the options asked for. The project
records each analyzed program's options, with signature files resolved to
paths (`kirin.analysis` extension, `project::record_analysis`, which also
embeds a PDB the analysis read); a program it lacks reopens unanalyzed. On
project open, `OpenRequest::load_program` restores a matching cache, else
loads the program and analysis runs again in the background.

Signatures (`kirin-analysis/src/signatures/mod.rs`): FLIRT (`.sig`) and function-ID
(`.fid`) files are matched by the program's decompile server (the fork's
`identify` request, same `server_key`, so it loads once), over a listing
grown from Kirin's own function starts with the engine's unchanged
matchers; Function ID fingerprinting is split across forked copies
(typst: listing 2.7 s, matching 3 s, after the server's load). Names go only
to functions still named `sub_`/`FUN_`; a name two starts claim, or one the
program already uses, is dropped; FLIRT wins over Function ID, whose
databases keep shorter names (`alloc::vec::Vec::write`). The server
demangles FLIRT names with the engine's `demangle_name` (C++, Rust, MSVC,
Swift; name-only, as the engine names a program's own symbols). Named starts are
`Program::library_functions`, each with its `LibraryMatch` (kind, file,
FLIRT library name), shown by the Inventory's library icon, "matched by
FILE" in headings and hover titles, and Context's Library row; matched
starts are `Program::identified`. Functions the user creates (P) where the
baseline has none are matched too: `Knowledge::created_functions` goes to
`run_batch`, `reconcile_unmatched` wakes an idle analysis, the match is kept
in the baseline's `library_functions` (by start, with its `name`), and
`functions::apply` names the created function from it when no loader label
does.
Analysis matches its inventory (`open::derived`), and background decoding
matches again once its queue drains with unmatched placeholders
(`open::identification_owed`): raw images, objects and functions found later
are named that way. On 32-bit ARM each instruction set gets its own request.
Missing or unusable files become notes. File → Export →
FLIRT signatures… and Function ID database… (`workspace/signature_export.rs`,
`kirin_application::analysis::signatures`, `kirin_analysis::signatures::export`)
write the active program's functions to a file: those whose name is their
own (`Function::name_source`: symbol, debug info or signature match, not
`Generated`, so a symbol spelled `sub_401000` counts) and those the user
named, in any spelling (the files hold names only), never import stubs, by default in the signatures folder; a FLIRT file's
library is its file name. Not yet: Rust signature-bank manifests. Test:
`kirin-application --test analysis_options` (ignored; needs cc, c++ and
Kuna).

## Raw import: implemented at this handoff

Entry point: one Import binary action (File menu, Ctrl+I, welcome screen, or a
path on the command line). `open::needs_raw_import` sniffs the header with the
`object` crate's `FileKind` (first bytes only, on the worker): a recognized
container (ELF, PE, Mach-O, COFF, archives, ...) loads directly, anything else
opens the raw-import wizard with a "no executable header" note. The palette's
Import as raw binary… and `kirin --import-raw PATH` force the wizard for any
file. The wizard is keyboard-driven: Enter advances each step (the dialog's
`on_ok` calls `next` and keeps the dialog open; the wizard holds focus on
steps without a text field).

Steps: processor (with the instruction set below the list on ARM), then the
memory map in the shared region editor (`region_editor/mod.rs`, `spaces:
false`), which adds, splits and removes named regions, places file bytes at
any address, adds zero-filled RAM and leaves parts of the file unmapped.
There is no base address: the map opens as the whole file in one region at
0, open for editing with its Start selected (`RegionEditor::edit_start`), so
`2800`, Enter, Enter imports it at 0x2800. Every `RawRegion` has its own
`address`; `RawImage::validate` rejects an empty map and overlaps. A
region's "From file" is filled in as its length, or what the file holds
past its offset when less (`FileChoice::length`), and follows length,
offset, file and backing until the user types their own value. The entry
point is not part of the import: see the Analysis dialog above.

The memory step guesses the load address on a worker
(`kirin_model::load_address_guess`, best effort, first 64 MiB): on 32-
and 64-bit targets, the 0x100-aligned base where the most pointer-sized
words point at string starts; on 8-bit targets with absolute calls (8051,
6502, Z80/8085, 6809, 6805/HC08, HC12, MSP430), the base where the most
call targets follow a return. Cortex-M entries (`ARM` variants `Cortex`
and `v8-m` only, never Cortex-A's) first read the vector table at offset
0 (a stack pointer, then odd handlers or zeros within a file's length of
the reset handler): the 0x80-aligned base where the most distinct handlers
land past the table on a handler's first instruction (`push`, `push.w`,
`b .`, `bx lr`, `cpsid i`, `ldr rN, [pc]`), with at least 3 and half of
them, or both of a bootloader's two (reset and a shared default). Each base is scored by its matches beyond chance (the values inside
the file at that base times the share of plausible offsets), and a guess
is made only at 8 or more (3 for handlers) and 1.5 times the next.
Matches confined to one 64 KiB window are refused where strings fill
several (ARM `movw`, MIPS `addiu`, PowerPC `li` immediates), and on ARM
words 0xe0000000-0xefffffff are not pointers (instructions with the
"always" condition: branches, `mov`, `str`; they outscored the right base
of VEXos's ARM-mode images). A guess fills
in the Start of the untouched first region and shows as an Info banner at
the top of the memory map, with Use (moves the imported file's regions)
while the map places the file elsewhere; without one, nothing shows.
Measured: right on u-boot (e500, 0xf00000), OpenBIOS (PowerPC, SPARC
32/64), skiboot (0), vn2 (8051, 0x2800), a Cortex-M0 application (0x2000,
12 of 12 handlers; none as v7 or v8) and its bootloader (0, 2 of 2), the
VEXos V5 Zynq partitions MainLoop (0x1000000) and system (0x3400000), and
seven of the nine arch corpus images; no guess, rather than a wrong one,
for OpenSBI, SLOF, the VEXos FSBL (few strings, `movw`/`movt` addresses),
the tiny QEMU boot ROMs and the MIPS corpus images.

A raw image opens without engine work (`raw_image::inspect`): bytes mapped,
nothing classified, as any import. Analyzing it (`Kuna::analyze_raw` adds
the entry as a function named `entry`; `fresh_raw` scans strings and infers
data) is still quick, and the rest grows in the background from its entry,
if it has one, and from **seeds**, as Ghidra's Disassemble does: C
at a cursor on unclassified bytes stores a seed (`analysis.seed` assertion,
`Knowledge::seeds`/`add_seed`, one undo step), as do Disassemble as ARM/Thumb
on ARM raw images, which set the seed's mode. A selection is still
disassembled linearly as classified code. Disassembling is not creating a
function (P, `kirin.create-function`), as in IDA and Ghidra: a seed inside
a function's extent is decoded as part of that function (an extra flow
root; `function_complete` waits for it), and a seed outside every function
(`kirin_analysis::free_seeds`) is a background job of its own
(`decode::seed_job`, `DecodeSession::decode_seed`, `Decoding::Seed`)
whose code belongs to no function. Its calls still name functions and an
analyzed raw image's crawl still goes on after it (a raw image only loaded
crawls no gaps, `job_range`); free seeds bound raw extents like
function starts. The decompiler previews such code read-only
(`decompile::preview`, `DecompileRequest::run_preview`): the run of
contiguous code outside functions holding the cursor, when it starts at a
seed or a label, decompiled against a copy of the program with a temporary
function there. Nothing is saved; editing, comments, the language menu and
the heading prototype are off, and a notice names the create-function key.
Code a run does not start at a seed or label shows "Not in a function". This works on every program, not only raw images. `Program::seeds` records
the seeds a baseline grew from: one the project no longer has (undo, or a
project closed unsaved) rebuilds the baseline from a fresh analysis
(`OpenRequest::reanalyze`, `panels::program::decode::rebuild`) with a later revision. Raw
call targets in the first page count (firmware based at zero).

The processor list is `kirin-model/src/raw_targets.rs`, generated by
`agents/tools/raw_targets.py` from the pinned engine: every byte-addressed Sleigh
language that loads as a raw image (186 at Kuna 1.1007), one entry per language.
Word-addressed targets, Toy processors and x86 real mode are excluded; they need
more modeling than another entry. `raw_image::search` matches every query word
against the start of a word in the description or language ID, in any order,
with LE/little, BE/big and common aliases (x86-64, i386, arm64, ppc); whole
words rank first, deprecated languages last, and typing selects the best match.

ARM and Thumb share a language. `instruction_sets(target)` lists the modes an
import must name; `RawImage::isa` is required for 32-bit ARM and absent
elsewhere (`target_settings` enforces it). The wizard's Automatic choice reads at
most 64 bytes at the lowest executable region with bytes from the file and applies `guess_arm_mode` (the same heuristic
analysis uses per function), falling back to `default_arm_mode` (Thumb for
Cortex, v8-m and v8T). The resolved mode is stored, never "automatic". Persist
stable target/ISA identifiers, not presentation labels; `target_index` also
resolves an older compiler spec of the same language.

The engine never sees the raw file directly. `kirin-analysis/src/kuna/input.rs`
wraps it in a generated ELF (one PT_LOAD and section per region with its permissions,
NOBITS for zero fill, an ARM `$a`/`$t` mapping symbol at the first code, no
ELF entry), cached under
`$XDG_CACHE_HOME/kirin/engine-inputs-v1/<hash>.elf` (`KIRIN_ENGINE_INPUTS`
overrides), keyed by raw identity and written atomically. Discovery, decode,
strings and decompile all pass `--target T`; nothing passes `--raw-image`. The
container cache is never pruned. Kuna's object discovery is not run on raw
images (on such an ELF it follows calls only on x86 and elsewhere gap-walks
into extents spanning many functions); Kirin's own analysis (below) treats raw
extents as guesses.

Raw import settings are persisted in the project's SQLite extension
`kirin.raw-import` (schema 4: settings by image, so a project can mix raw and
other files; older schemas are refused); the bytes are that program's source. Opening a saved
raw project reruns the import from those settings when the cache is gone. Strings come from Kuna's strings
command on the container; pointers are typed by a relocation-free scan.

### Flow analysis (raw images and objects)

`kirin-analysis/src/decode/descend.rs::descend` decodes by recursive descent over one
windowed linear pass per job, resuming (16 calls / 2 s / 4 KiB windows per job)
where reachable code was not decoded. Bytes reachable code reads are data. Shared
across architectures; ARM specifics live in `kirin-analysis/src/decode/isa.rs`.

- Objects keep symbol extents: unreachable bytes inside them stay linearly
  decoded only as filler runs (nop/int3/udf) ending at code or the extent end.
- Raw functions end at their reachable code and may reach up to the next known
  function. The rest is crawled: the next non-padding address becomes a
  speculative function, accepted only if all its flow decodes, stays in
  executable memory, does not fall off its bound, claims nothing and is not
  mostly known strings, does not fall into a known entry and is not a tiny
  run ending in a computed jump. A crawl reads at most two windows past a
  candidate's entry; on ARM a rejected candidate is retried, lifted afresh, in the other
  mode and then its own (never ARM between words), and accepted modes are kept (`Reach::crawled`). The first rejection
  ends that crawl. Background jobs extend into the gap after their group once
  per gap start (`Queue::crawled`); a crawl that runs out of resume budget
  reports where (`Decoded::crawl_stop`) and the function before it is decoded
  again to go on (`Queue::recrawl`, bypassing the "already complete" check).
- `sub_` functions in raw images are weak starts (`weak_starts`): not
  the entry, a seed, a call target, an address reference or a data pointer. They enter
  only by a jump or after a call, never by fall-through, and one inside another
  accepted extent is absorbed (`Reach::absorbed`). Background also absorbs a
  weak start reached only by the previous function's conditional branch
  (`decode::absorb_branch_targets`).
- Noreturn is inferred (no reachable return, tail call or computed jump) and
  stored in `Function::noreturn`; calls to such functions do not fall through.
  Flow never falls into a direct-call target.
- Computed targets come from a symbolic p-code propagator
  (`kirin-analysis/src/decode/constprop.rs`, over `raw-pcode` ops, reset at gaps and
  transfers): constant `CALLIND`/`BRANCHIND` targets become calls/jumps
  (RISC-V `auipc`+`jalr`), a branch while a register holds the return address
  is a call (`LinkedJump`), and a jump bounded by remembered compare branches
  is evaluated for every index into `Flow::Table` (targets as block leaders,
  table bytes as data), covering pointer and offset tables on every
  architecture (`decode::resolve_computed`). Targets must be executable.
  The propagator also reports the addresses an instruction forms from
  values earlier ones set (`Propagator::formed`: a load or store at a
  known address, a register given a new constant computed from a known
  one, as AArch64 `adrp`+`add`/`ldr`), which become the instruction's
  references in mapped memory (`decode::add_formed`). Without them no
  AArch64 or 32-bit ARM string had a reference. A page alone, a copy and
  a call's return address are not addresses formed.
  A table's bytes are runs, not one span: glibc's `vfprintf` reads an index
  byte in `.rodata` and then a pointer in `.data.rel.ro`, and the span
  between them (all of `.text`) once made every function of a job data
  (ldconfig: 36 failed jobs, 28 s; now none, 3.6 s).
- Cold fragments (all linked ELFs, `kirin-analysis/src/load/unwind.rs`): GCC moves
  rarely run paths into `f.cold`, its own `.eh_frame` entry, and the hot
  code jumps into it at several points; Kuna starts an unnamed function at
  each. Kirin reads the unwind table and joins those to the function at the
  entry's start, which reaches the entry's end; the joined starts are flow
  roots (`Program::inner_entries`, like seeds inside a function). Named
  functions inside an entry are kept and bound it. gcc: 604 spurious
  functions to 0; qemu-img 76, sqlite3 11, qemu-system-mips64el 202 likewise.
- Delay-slot ISAs (MIPS, SPARC, PA-RISC, SuperH): Kuna bundles branch and slot
  into one instruction; `unbundle` splits them using `disassemble --as code`,
  the branch falling through and the slot carrying the bundle's flow.
- Background (`kirin-application/src/analysis/decode/background.rs`) adds functions at direct-call targets,
  splitting engine-named or raw extents (`call_targets`), and asks discovery
  about code pointers in data (`pointer_seeds`, `discover_functions`).
- ARM raw images record each function's mode in `Function::isa`: `blx imm`
  switches, `bl` keeps, a pointer's bit 0 selects Thumb. Without evidence, the
  bytes decide (ARM words mostly carry condition 0xE; a halfword-aligned start
  is Thumb), then the image's mode. Every engine call passes `--isa`. Evidence
  that contradicts a decoded mode clears and requeues the function (`set_mode`).

Benchmarks: `target/benchmarks/arch/` (`gen.py` corpus, `build.sh` for nine
targets with clang + rust-lld, `run.py BENCH TAG` scoring ELF, raw and regions
imports against symbols/objdump, `table.py NEW OLD`), and
`target/benchmarks/vexide/score.py`. At `ANALYSIS_VERSION` 14 to 16 (raw images
seeded only by their entry, without engine discovery) every corpus (nine
targets; ELF, raw and regions imports) finds 163/163 functions with 0-1
spurious; x86 raw instruction coverage is 97% (bytes between
functions). ARM raw background (~11 s) is the slowest: `raw-pcode` stops at
the first word that does not lift, so each literal pool costs one engine run
(~0.07 s, mostly startup). Those resume windows depend on what the previous
one found, so fetching ahead (below) does not reach them. Lifting past
undecodable units (below) is off on 32-bit ARM: a run carries context
(mode, IT conditions) from one instruction to the next, and enabled there
1 of 13 served resumes differed from a run of its own (Thumb: 9
instructions against 84). Most of that image's time is the crawl's
other-mode retries (46 Thumb runs, 5.6 s of 14.5 s, on an all-ARM image).

Background decoding fetches engine windows in parallel, but Kirin's flow
analysis consumes them in job order, so results never depend on timing.
- The engine gate (`kuna/gate.rs`) runs two foreground engines at most.
  Background engines start only while no foreground engine runs or waits,
  as many as `background_parallelism` allows, never more than fit in
  memory: that many at twice the largest recent background peak in 40% of
  available memory (with a user-set cap, that many at the cap in 80%). It
  is one until a background run has been measured. A background run a
  job reads (its own window or resume) starts before windows fetched ahead
  for later jobs (`fetch_ahead_here`, `Slots::urgent_waiters`).
- How many is Preferences → Analysis → Engines (`BackgroundEngines`,
  `EngineCount`). Automatic starts at half the ceiling and runs from 1 to
  every core but one (`engine_ceiling`). Each batch calls
  `DecodeSession::adjust_engines`, which calls `adjust_background`
  with what the window cache saw since the last batch: one fewer when
  fetched windows waited for room (analysis is the bottleneck), else one
  more when analysis waited for a window or reached one before the
  fetchers. On dockerd it settles between 4 and 7; past about 6, Kirin's
  sequential analysis limits throughput (4/6/8 fixed: 11.3k/13.6k/13.3k
  functions in 30 s, ~3.9 cores busy at most). Custom is a fixed count,
  still bounded by memory.
- Concurrent background engines divide the automatic cap. One killed for
  outgrowing its share reruns alone under the whole cap. Background engines
  and the prefetch threads run at nice 10. A background window gets 2 s,
  and one that runs out runs again with the foreground limit (120 s):
  niced beside other engines and the user's decompiles, a 64 KiB window
  can pass 2 s, and a timed-out resume once read as bytes that do not
  decode, a timed-out first window as a failed job ("Kuna query timed
  out", seen creating functions). The resume budget is 16 runs or 8 s.
  Speculatively fetching resumes at the known function starts past where
  a job's pass stopped was tried and measured slower (79-112 s against
  ~60 s on pepakura): x86 passes mostly decode through jump tables and
  realign, so most were never read, and the engines were already busy.
  `--past-undecodable` (below) replaced it.
- Each batch predicts its next 32 jobs (`BackgroundAnalysis::upcoming`, sharing
  `job_range` with the real loop) and calls `DecodeSession::prefetch`,
  which replaces the session's queue of first windows (`window_args`, as
  `decode_range_mut` would ask) and keeps that many threads fetching it
  (`fetch_ahead`; each thread rechecks the count after every window, so
  the first measured peak raises it at once). Predicting again after every
  job cost more than its misses saved (tried).
- `decode::window::cache` holds converted windows (`Window`: instructions and
  flow, `convert_window`), so parsing, conversion and constant
  propagation run in the fetching threads. Conversion reads only
  `Program::facts` (identity, layout, regions, shared bytes). A job waits
  for a window still being fetched, so no window runs twice. Windows over
  512 KiB converted are handed over once, not kept. Unread prefetched
  windows fill at most half of 384 MiB (fetching waits for room), are
  dropped when no longer predicted, and expire after 30 s.
- A mispredicted job costs one engine run, never a different result.
- Where a job's own linear pass stopped short (bytes that do not decode,
  as Go's marker words among the code), the first resume past that point
  reads the rest of the job's window in one 64 KiB run instead of 4 KiB
  steps (not on 32-bit ARM). One dockerd job had taken 12 runs, 2 s.
- Background decoding pauses only for memory (`decode::background::
  Allowance`, Preferences → Analysis → Analysis memory): Automatic lets
  Kirin hold 60% of the machine while a tenth of it (at least 1 GiB) stays
  available; Custom sets Kirin's share; No limit never pauses. Resuming
  from the status bar goes on a twentieth of the machine further each time
  (`over_allowance`). It replaced a fixed budget of a million instructions
  per session, which stopped dockerd near 14k functions on any machine.
  Kirin holds roughly 0.85 KB per decoded instruction.
- Measure throughput as the time to decode a fixed amount (instructions
  or a whole binary: `background_seconds` in `analysis_benchmark`'s
  output, `idle` when complete), not as functions decoded in a fixed time
  when something else caps the count. On dockerd (warm cache, 14 GB cap),
  the first million instructions took 11-14 s at ~4.5 cores, against
  20-35 s for parallel windows of the whole decode container; in 60 s it
  decodes 56.6k of 109k functions (4.2M instructions, 3.6 GB peak). QEMU
  (`qemu-system-mips64el`, 14 MB) completes in 15 s. Bash background 8.7 s
  to 2.9 s, with byte-identical analysis.
- A 64 KiB x86-64 window prints ~48 MB of JSON; dense code prints more
  than the runner's 64 MB output limit (`OUTPUT_LIMIT`; QEMU's
  `qemu-system-mips64el`: 81 MB). Such a run is read again in halves
  (`decode::window::split_listing`), the second resuming at the instruction that
  crossed the first's end, which gives the same listing (checked). Before,
  every such job failed and decoding stalled at one function per batch
  (QEMU: 5.9k of 28.8k functions, then ~1 a second; now all of it in
  15 s). A 256 MiB limit measured no faster, so it stays. The strings
  inventory cannot be split and grows with the file (typst, 30 MB: 107 MB
  of JSON), so it may print up to 1 GiB (`process::output_limit`).

Decoding runs (`raw-pcode`, `disassemble --as code`) pass `--mode fast`
plus `--option listing off --option fast_funcdisc off`
(`isa::decode_mode`): Kuna takes its cheap windowed load only for a window
starting at a named entry, else loads the whole inventory (seconds on a
large binary); those options are exactly what the windowed load sets, so
every window takes it with the same output. Kuna's per-run cost is
mostly load-time scans of its whole input (strings, entries), not
decoding or JSON (serde parses a 64 KiB window, ~37 MB, in 0.04 s of a
0.7 s run; simd-json would not pay), so input size is what to shrink.
Native ELFs and PEs (x86-64, i386, AArch64) decode against an ELF
container of only their executable file-backed regions (`input::decode_input`, `<hash>.decode.elf`
beside the raw containers, named by image and layout), whose load costs
~0.05 s instead of ~2.9 s on dockerd; discovery and strings still read
the original. A window of up to 64 KiB reads a slice of that container
instead (`Input::window`, `<hash>.<start>.slice.elf`: the regions within
an address-aligned 1 MiB plus a 64 KiB + 64 byte margin, under the same
header, written on first use and never pruned): 0.2 s against 0.7 s a
window on dockerd, with identical engine output (checked across slice
ends). PEs (x86-64, i386, AArch64) get the same container: on
pepakura6.exe (10 MB MSVC x86-64 PE) a window cost 0.57 s against the
whole PE and 0.16 s on a slice. Neither applies on
32-bit ARM (`Program::arm32`, which recognizes both Sleigh IDs `ARM:…` and
the loader's `Arm`: test architecture with it, never `starts_with("ARM")`
alone), whose mapping symbols and discovery set ARM/Thumb. Fast mode skips
load-time discovery (about 30% of a run) with an identical lift, except on 32-bit ARM, where that discovery sets the
ARM/Thumb context the lift follows (fast mode there cost 84 spurious
functions). Recent decoding windows are kept converted (`decode::window::cache`,
keyed by engine, input file stamp and arguments), since every
background job and recrawl starts with nothing decoded. A linear run can
switch mode mid-way through mixed ARM/Thumb code, so a rejected ARM crawl
candidate is lifted afresh from its own start in the other mode and then
its own (`fresh`), replacing what the earlier run read there.

Flow decoding's first window of a job passes `--past-undecodable`
(`lifts_past`; not on 32-bit ARM, where a run carries its mode from one
instruction to the next). Its listing is cut at the first skipped unit, so
analysis reads what a plain run gives; what the engine lifted beyond it is
kept as printed (`Window::beyond`) and answers resumes (`Window::serve`):
a resume at an instruction there gets the run of instructions from it up
to a skipped unit, one that would cross its end, or its end, which is what
a run of its own prints (checked), converted afresh as that run would be
(the constant propagator's state starts there). Anything else runs the
engine. Served resumes still count against the job's resume budget, so
results are unchanged. A long job's pieces (`split_listing`) stop at the
first piece that skipped a unit, as the plain run did: lifting every 64 KiB
piece of a long extent of data, one after another, doubled Shell.efi's
time. A window too large to keep for a second reader is kept as its plain
run (`Window::plain`, `keep_plain`), so a recrawl reading it again needs
no engine run. Measured with the flag and without (same build, quiet
machine): pepakura 48-50 s against 65 s, typst 150 s against 171 s, gh
and Shell.efi the same, identical functions and instructions. MSVC places jump tables in `.text` after their
functions, so a plain pass stopped before every later function of a job
and each cost a ~0.15 s run (process start and load, whatever the window
size): on pepakura6.exe ~120 serial runs became ~19, and its background
decoding fell from 193 s (HEAD before this work) to 43-48 s. P-code
opcode and space names are interned (`wire::Name`) so kept windows stay
small (peak 1.46 GB against 1.39). What remains is mostly Kirin's
per-batch whole-program work (clone, listing rows, minimap), during which
no engine runs.

Relevant files: `kirin-model/src/raw_image.rs`,
`kirin-analysis/src/load/raw_image.rs`, `kirin-application/src/analysis/open.rs`, `knowledge/mod.rs`, `recent.rs`, and
`kirin/src/workspace/raw_import.rs` (all under `packages/`). Tests cover nine processor
presets, rebasing identity isolation, source changes, background decoding,
undecodable input, SQLite cache-loss recovery, and preserved memory edits.

Recent entries of saved raw projects show the interpretation before the path ("Generic ARM/Thumb
v7 little endian · Thumb at 0x8000000, /path", the lowest region's address), so long paths truncate first and
ARM and Thumb stay distinguishable.

## UI behavior to preserve

- The listing cursor is an address. Unclassified rows are 16-byte aligned, with
  byte cells, so commands act on the cursor byte. Keys follow IDA/Binja (N ; D A *
  Y P C U; C on unclassified bytes seeds analysis there, see raw import), Alt+P to edit a function, Ctrl+U for the next unclassified byte, Escape
  to clear the selection or go back).
- Command shortcuts have one table, `kirin_application::keybindings::DEFAULTS`
  (command, key in GPUI syntax, scope). User overrides live in
  `keybindings.json` beside `preferences.json`; `kirin/src/keybindings.rs`
  rebuilds only command bindings in GPUI's keymap, and menus, the palette, the
  welcome screen and Help → Keyboard shortcuts (the editor, `windows/shortcuts.rs`)
  read the effective table. Never hard-code a shortcut string or bind a command
  key elsewhere. Panel keys that are not commands (cursor motion, zoom, copy)
  stay fixed and are listed in `commands::listing_keys`. A key without
  Ctrl/Alt/Super that types a character applies only in program views.
  Keys say `secondary` for the platform's command key (Cmd on macOS, Ctrl
  elsewhere; `keybindings::display` spells it ⌘ there); only Ctrl+Tab and
  Ctrl+PgUp/PgDn stay Ctrl everywhere. Fixed panel keys use it too, bound
  with `fixed` in `kirin/src/keybindings.rs` (`KeyBinding::new` cannot read it), and
  click-to-follow and wheel zoom check `command_only`/`command_held`.
  Tooltips naming such a key use `COMMAND_KEY`.
- Every command has its own action type (`command_actions.rs`, one table:
  type and ID), so a menu or key dispatches it and GPUI can ask whether a
  window listens for it. Each type carries `hint` (the menubar's inert key
  hint) and `keyless` (a native menu item showing no key); equality
  compares only `keyless`, so a menu item finds its key through the hint.
  `command_actions::listen` adds a window's listeners: the workspace's
  and each detached window's, all run through `execute_command`. App-wide
  commands (`APPLICATION`: new window, open, import, preferences, quit…)
  also have global listeners (`listen_app`, `workspaces::run_app_command`),
  so they work from a window without a workspace, such as Preferences.
- The menubar (`menus.rs`, `Workspace::menus`): Linux and Windows draw it
  in the title bar with the kit's `AppMenuBar`, and a command that cannot
  run says why in a toast. When the title bar has no room for it
  (`menubar_style::Fit`: the menus' width, measured from a hidden copy,
  against the room left beside the wordmark), it collapses into one ☰
  button before the wordmark holding each menu as a submenu
  (`menubar_style::overflow`); first, so a submenu has room even at the
  minimum width. The menubar's container has no minimum width (`w_0`):
  the kit's title bar never shrinks below its content, which once pushed
  the window buttons out of a narrow window. macOS draws it natively (`menus::NATIVE`; the
  title bar has none): the active window, a detached one included,
  publishes its menus with `cx.set_menus` when they change or it becomes
  active (`menus::publish`), adding the application menu (About,
  Preferences, Services, Hide, Show All, Quit Kirin, taken out of Help,
  Edit and File) and a Window menu (Minimize, Zoom). macOS greys an item
  whose action no window listens for, so there a window listens only for
  the commands that can run now (`Workspace::listens`) and keys for the
  rest do nothing. Items whose key a text field would type (no
  Ctrl/Alt/Cmd, not an F-key: `takes_modifier`) use the `keyless` action,
  since macOS lets a menu take a key before a text field. There are no
  key hints on macOS. Unverified on a Mac: this was built and checked on
  Linux only.
- Manual classifications inside a function do not stop background decoding
  of it; composition clears and re-applies them over the derived result.
  Only a function whose start is manually non-code is skipped
  (`decode::automatic_target`). Flow is not walled at undefined ranges, so
  code reachable only through them stays decoded. The decompiler reads raw
  bytes itself: it warns when a function includes manually unclassified
  bytes (`decompile::unclassified_warning`) and shows "Marked unclassified"
  instead of output when the selection itself is.
- Function create, edit and delete are `FunctionEdit` assertions
  (`analysis.function`), applied in `compose` before code is decoded. Keep them out
  of derived analysis.
- Branch arrows are pixel-snapped quads computed per visible window. Only the
  active arrow colours endpoint borders. Keep arrow work off the per-render
  whole-function path.
- Graph view (`graph_view.rs`): camera changes call `graph_changed`, which
  saves the session without notifying the panel hub (that redrew every
  panel per pan step). Below `DETAIL_SCALE` (30%) blocks are painted on the
  canvas, text as word bars; edges are quads, not paths. Clicks, drags and
  the row context menu hit-test the layout (`Graph::hit`) on the surface,
  so rows carry no listeners of their own.
- Listing row heights are whole *device* pixels (`linear_row_height_for_scale`
  with the window scale factor), because GPUI snaps sizes that way; never
  convert listing pixels to rows with a height rounded only in logical pixels,
  or fractional display scaling drifts deep in a listing. Sizes inside listing
  rows scale with the zoom; avoid fixed-size kit controls there.
- Touchpad pinch zooms every zoomable view through `pinch::Pinch`, which turns
  GPUI's absolute-scale deltas into per-event factors. New zoomable views should
  use it rather than multiplying by `1 + delta`.
- The sticky function heading is drawn by the list itself (`sticky::heading`), not
  by an overlay. Use `reveal_top` for navigation targets, and keep `restore_scroll`
  exact for saved viewports so the top row does not creep.
- Sections (functions, headed runs) pin their heading and close with a bottom
  border (`sticky::section`). Long unclassified runs have a `Row::Gap` heading, and filler lines collapse to
  `Row::Padding`. Expansion is view state (`ProgramView::expanded_padding`), never
  project knowledge. Do not read zero-fill tails to find padding.
- Each memory region begins with a `Row::Region` heading (no bytes, not
  selectable). Arrays collapse and expand like padding (`Listing::reshape`,
  `ProgramView::collapsed_arrays`, view state only).
- Padding rows also collapse decoded nop/int3/udf runs outside functions
  (`Fill::Code`), expanding to the real instruction rows.
- Function headings show the decompiled prototype once one is known
  (`PanelHub::signatures`, session only).
- Cursor movement extends on the live Shift state (`window.modifiers()`), not the
  binding, because key repeat re-sends the original keystroke.
- User types live in project assertions (`kirin.types`) and are edited in the
  per-program Types window (`windows/types/mod.rs`), not a dock panel. Decompile
  directives read `Knowledge::types`, not the composed program's table, so
  edits apply before recomposition. Kuna's `data` directive takes no trailing
  semicolon; `type` needs the printed selector (`a0`). Engine `struct_N`
  suggestions match by layout and are applied only through Adopt.
- Types from debug info: the Types window's Import C page has From debug
  info…, which writes the program's DWARF (its file, or its archive member;
  not raw images) as C (`kirin_application::types::dwarf`, gimli with
  object relocations so `.o` files read right) into the import editor, so
  the usual preview, replace-by-name and single undo step apply. Layouts are
  stated (`/* 0x10 */` offsets, `// 0x48 bytes` sizes), not recomputed.
  Only C names are written: C++ templates and other non-identifiers become
  byte arrays (or `void *` behind a pointer); base classes are `_base`
  members; names the parser already knows (`uint32_t`) are not redefined and
  reserved names (`__x`, `_X`) appear only when used. Compressed
  sections (zlib, zstd) are read (`object`'s `compression` feature). Test:
  `kirin-application --test debug_types` (ignored; needs cc).
- Separate debug files (`types::separate`): an ELF without DWARF is read
  from its debug file, found as GDB finds it (`/usr/lib/debug/.build-id/
  xx/yyyy.debug`, then the `.gnu_debuglink` name beside the program, in its
  `.debug` folder and under `/usr/lib/debug` at its folder, then files
  registered by build ID) and accepted only when the build ID (else the
  link's CRC-32) matches and it holds DWARF. A dwz supplementary file
  (`.gnu_debugaltlink`, for split or in-file DWARF) is found by its path
  and build ID; `dwarf::declarations_with` reads the units the program
  imports from it (`DW_TAG_imported_unit`, entries keyed with `SUP`). The
  files go into `DebugInfo::files`, so a project embeds them and registers
  them by build ID on open (`separate::register`, non-primary sources).
  Only a debuglink makes a missing file "missing" (Analysis options:
  Choose…, `separate::choose`); a build ID alone is looked up quietly.
  The engine does not read these files (its own C++/Rust DWARF reading
  sees only the program). Not yet: debuginfod. Test:
  `kirin-application --test split_debug` (ignored; needs gcc, objcopy,
  dwz).
- The same reader runs automatically when a program is analysed
  (`types::debug::layer`, in `open::finish`) into `Program::debug`
  (`DebugInfo`, cached with the analysis): types with IDs from
  `types::DERIVED_BASE`, plus signatures and global types by address
  (relocatable objects match by unique name, since their DWARF addresses
  are section offsets; `DW_OP_addr` plus a constant covers clang's merged
  globals) and each function's named stack locals (`DebugLocal`, offset from
  the stack pointer at entry as Kuna prints it; parameter homes are named
  `name_1`, as Kuna's own pass does).
  - `Knowledge::types` composes that layer beneath the user's type assertions.
  - Editing a debug type stores the edit under the same ID. Setting it back to
    the debug-info definition stores nothing, and deleting one stores a
    tombstone (`"null"`).
  - User IDs (`TypeTable::next_id`) stay below `DERIVED_BASE`.
  - One type system for C (`DW_AT_language` C or assembly;
    `DebugInfo::from_kirin`): Kirin's reading is the one the decompiler uses.
    Kuna runs with `--option dwarf off`. Its DWARF pass still interns record
    layouts by name even when off, so the server installs Kirin's types
    before that pass and the pass adopts them. The server is loaded with the
    whole table (`decompile::engine_types`, cached by table contents: the
    debug table for the baseline, `Knowledge::types` for the display).
    `decompile::type_annotations` (and `debug_baseline` for the baseline run)
    sends, per request, the function's prototype, its callees' prototypes
    (`Annotation::PrototypeAt`, `prototype 0xADDR …`), and `data` types for
    globals it references: directly, inside one, through a literal-pool
    pointer, by a token's `global`, or anywhere inside a referenced sized
    symbol (merged globals), and `char` arrays for the ASCII and UTF-8
    strings it refers to, so the engine prints them as literals. Wide
    strings are left to the engine: it prints them only as its `wchar_t`,
    whose width its compiler spec sets (unset means 2 bytes) and Kirin
    cannot know, and an integer array would suppress the literal. The user's signature or typed global wins over
    the debug info's. Debug locals are retyped with `type` when one engine
    local alone sits at their offset (a saved local type wins). They are named
    in the display step (`local_labels::apply`, matched in the result by
    offset, since a retype resizes them), beneath saved labels; a colliding
    name stays the engine's.
  - Other languages (C++, Rust, Go, …: `DebugInfo::engine_language`) carry
    what Kirin's C model cannot state, so Kuna reads their debug info itself.
    Their types are reference only: `type_changes` refuses edits naming the
    language, and they are never declared to the engine.
  - Records go to the engine as layouts (`TypeTable::kuna_types_beside`,
    `EngineTypes`): size, alignment (its largest field alignment that divides
    its size), each field at its offset with a C declarator type, and each
    bit-field by unit offset, unit size and low bit. Enums and forward
    declarations are plain C (`enum X : T {…};`, `struct X;`; not the
    `typedef` directive spelling). What the engine cannot hold is left out
    and noted: flexible array members, a struct's overlapping fields (a
    PDB's flattened anonymous union), bit-fields outside their unit. An
    unedited record of the program's own DWARF that needs this is left to the
    engine, which holds its exact layout, unless an installed record holds it
    by value; a PDB's never is (the engine reads no PDB). Types refused at
    load are reported on the functions that name them. Scalar debug locals
    are retyped only at their own width; arrays of pointers and zero-length
    globals are not sent (Kuna refuses them). Debug-local retypes are
    advisory: one whose local an earlier retype merged away is dropped
    silently.
  - `Bits::start` counts from the unit's low bit. On big-endian targets C
    fills from the high bit (`TypeTable::storage_order`, applied after every
    packing); C text and listing lines keep declaration order.
  - PDB (`types::pdb`): a PE without DWARF reads the PDB it was linked
    with, found like the engine finds it (the CodeView path, its file name
    beside the program, `<stem>.pdb`) and accepted only when GUID and age
    match. Its type records and module symbols become the DWARF reader's
    entry graph (`dwarf::write`), so the same writer, layer and directives
    apply. The engine reads no PDB types, so this is Kirin's for every
    source language (C++ classes as C). Stack locals are placed from
    `S_FRAMEPROC` (stack pointer after the prologue: minus saved registers
    and frame; x86 EBP: minus 4; VFRAME: minus 4 and saved registers).
    `DebugInfo::files` names the PDB, so a project embeds it
    (`project::other_files`). Opening a project registers embedded PDBs by
    GUID (`pdb::register`), so a moved program still finds its PDB.
    `debug::declarations` is the shared entry point (the Types window's From
    debug info… uses it).
  - Globals are linked to the decompiler's text by the token map's `global`
    first (`references::resolve`), so a debug-info global is renamable
    wherever the code reads inside it; a saved label names it in the `data`
    directive.
  - Parity harness: `kirin-application --test debug_parity` (ignored; needs
    gcc, clang and rust-lld from the Rust sysroot, and for the second test
    g++ and rustc). It builds `tests/fixtures/debug_parity*.c` eight ways
    (gcc x86-64 O0/O2, i386, a `.o`; clang Thumb, AArch64, MIPS BE, RV64;
    clang-cl x86-64 and i686 PEs with PDBs, linked by rust-lld),
    decompiles every function both ways, writes the differences to
    `target/debug-parity/`, and fails on refused directives or lost
    functions. `KIRIN_PARITY_INPUT=PATH` adds a binary. The other tests
    check that C++ and Rust DWARF stays the engine's, and that a PDB is
    embedded and found again from the project after its program moves.
- Decompiler results carry Kuna's token map (`DecompilerOutput::tokens`, byte ranges
  checked against the final text, carried through the preamble strip and the
  comment rewrite; empty when it doesn't check out). Every display rewrite
  calls `DecompilerOutput::shift_tokens`. Member drafts (`decompile::members`)
  resolve fields from field tokens in any output language, by owner, name
  and offset. They fall back to the C syntax tree without a map, and for
  bit-fields, whose tokens carry no owner. The fork is not to be changed
  further without the user's go-ahead: bit-field owners, non-C type names
  (C++ scopes, Rust generics) and a DWARF switch that also stops layout
  interning need engine work. Ctrl+click (`decompile::lookup`)
  follows the engine's callee and global links first.
- Bookmarks were removed at the user's request. Do not reintroduce them until asked.

- Single-purpose forms and reference sheets open as dialog windows through
  `dialog_window::open` (deferred to after the current update; forms close with
  `window.remove_window()`). Keep confirmations, panel moves and the
  raw-import wizard modal. Go to is part of the finder (`kirin.find`, G and
  Ctrl+P): `commands::go_to` resolves `goto::resolve` expressions
  synchronously, so Enter never waits for the background search. Type fields use `type_completion::list` with
  `Input::list`; the decompiler offers types in declaration drafts through
  `panels/decompiler/type_completion.rs`.
- The listing hover card (`panels/program/hover.rs`) is clickable: lines carry
  addresses and assembly tokens (`preview::Line`); keep it open while the
  pointer is inside it.
- Use GPUI Kit components for tabs, toolbars, menus and standard controls where
  their behavior fits. Do not recreate a menubar as independent click-only buttons.
- Alerts share one vocabulary (`kirin/src/widgets/alerts.rs`): tones Progress,
  Info, Warning, Error with toast-matching icons and colours. Workspace banners
  (import progress, import failures, layout/session problems) and panel notices
  are `alerts::strip`; action outcomes are `alerts::toast`. The status bar's
  left segments (`status_segments.rs`) are the program (a search over the
  project's files when it holds several; picking one focuses its view or
  reopens it), the architecture, and the address (a button opening Go to,
  `kirin.find`). Otherwise it shows only ambient state: background analysis
  and running tasks. Slots size to
  content and appear only when occupied: analysis is anchored at the right edge
  (minimum width while running, so counts do not jitter) and a running task
  appears to its left. Do not reserve empty space. Never put errors there.
- Tabs: Ctrl+Tab/Ctrl+Shift+Tab (also Ctrl+PgDn/PgUp) cycle in bar order,
  not by recent use, at the user's request; Alt+1…8 and Alt+9 (last) and
  Ctrl+W are commands in `DEFAULTS` acting on the focused
  group, else the program views' (`tabs.rs`). Ctrl+W closes the focused
  panel as its close button would (`Workspace::close_panel`), including a
  dock's last panel (`dock_skin::close_sole_panel`, shared with the
  standalone title bar's ×); a program's last view asks about unsaved
  changes and leaves the welcome screen. Panels focus themselves on click. The dock tells only its tab-bar
  renderer which group holds a panel, so `dock_skin::render_tab_bar` records
  groups (`tabs::record`). Every panel's tab title is `dock_skin::tab_title`,
  which reaches into the tab's padding so a middle click anywhere closes it
  through the group (unsaved-changes prompt included). It also draws the
  tab's close button (the kit's is turned off), as VS Code does: always on
  the active tab, on hover elsewhere, and an unsaved project's tabs show a
  dot in its place that turns into it on hover; names are cut at the end
  past `TAB_TITLE_MAX`. Active and closable state come from `tabs::record`,
  read as the bar renders, because a title renders while its panel updates. Groups of 2+ tabs show a
  chevron left of the group's controls (built in `render_tab_bar`, handed
  over by each panel's `title_suffix` via `tabs::take_search`, since the
  dock renders that suffix while updating the panel) opening the tab search (`tab_search.rs`, most recent first,
  closable rows). `search_popover.rs` is the shared searchable popover; the
  status file picker uses it too, so reuse it for similar lists. Tabs of a
  multi-file project show only the member (project in the tooltip and the
  window title, `Workspace::update_window_title`).
- Program toolbar controls use a fixed nonshrinking, centered row in Linear and
  Graph modes. Avoid arbitrary icon offsets without measuring control line boxes.
- The Inventory (named Explorer before 2026-11-28; `Companion::Inventory`,
  `kirin.inventory`, saved role `inventory`) has
  top-level groups Symbols, Annotations, Types and Memory regions. Symbols
  is one virtualized list holding subgroups Imports, Exports, Code and
  Data: their headers are rows (`Item::Header`), the current one pinned by
  `SubgroupSticky`, a list decoration; the Symbols header counts distinct
    symbol addresses (stubs and exports also appear under Code/Data),
    collapsed or not; collapsing from the pinned copy
  scrolls that header back to the top. Subgroups open and close in the same
  motion as groups: their rows share one height, so the first rows that fit
  are shown, the last partly, and later rows are drawn that much higher
  (`symbol_shifts` in `inventory_sections`; the sticky header follows them). Heights are computed, not flexed
  (`panels/companion/layout.rs`): each open list gets an equal share of the
  height, up to its rows; an animating group's height moves linearly between
  its layouts before and after, with its content laid out open and clipped.
  The scrollbar gutter follows the computed layout, never a measurement.
  Symbol rows carry a coloured icon by kind (`inventory::Symbol`):
  function, data, string or label. Code lists functions and the labels in
  executable memory (the loader's and the user's names on addresses that
  start no function or data item), in address order; labels elsewhere are
  listed under Data. Icons must be registered in `kirin/src/assets.rs`
  (`icon_assets!`), or they draw nothing. Imports and exports have no icon of their own,
  at the user's request, so linked functions and data stay distinct (a
  stub is a function, a slot data). Imports and exports
  are loader facts (`Program::linkage`, read in `kirin-analysis/src/load/linkage.rs`:
  ELF undefined dynamic symbols with `verneed` libraries and relocation
  slots; PE import and delay-load descriptors with IAT slots; Mach-O
  names with their `__got`/`__la_symbol_ptr` slots and `__stubs` entries
  from the indirect symbol table, `Import::stub`, which placement prefers
  to a function named after the import, since the engine names stubs
  demangled). Data inference places a pointer at each slot named `__imp_<name>`
  (the import's `display()`, so demangled);
  the decompiler shows such analysis labels in place of the engine's
  placeholders (`dat_7ee0`), never Kirin's own `dat_`/`str_` ones, and
  without warnings when one would collide (`decompile/symbols.rs`). A slot
  takes its label whatever the engine printed: it names a slot after the
  import, so a Mach-O stub jumping through one read as calling itself. Likewise
  a function's or external's analysis name replaces the engine's `sub_…`
  placeholder (callees found by the token map's `callee`), and the
  declaration takes its function's name when no label is saved.
  `kirin_application::linkage::resolve` shows each import at the function the
  engine names after it (PLT entry, PE jump thunk), else at its slot; an
  import with neither is not listed. `linkage::at` says what one address is
  (stub, slot or export): listing function headings and hover titles add
  "imported from libc.so.6", the Context details show a Linkage row, and
  pseudocode references to imports use the theme's magenta. Decompiler
  Ctrl+click (`decompile/lookup.rs`) resolves import names where the
  Inventory shows them and export names at their addresses. Selection
  can highlight both the containing function and region. Use consistent, compact
  typography/padding and the same selection color as the program listing.
- Program panels are closable. Closing all programs returns to onboarding.
  Individual program views belong to specific open binaries.
- Default right-side layout includes Decompiler and Context; preserve saved custom
  layouts unless the user explicitly resets them.
- Linked-panel icon toggles following; wording is Follow/Unfollow program view.
  Keep menu and tooltip text consistent and concise.
- Decompiler and program selections represent one shared address selection,
  including disjoint ranges. Never collapse them into a bounding range that selects
  unrelated bytes. Function/block-header selection includes its full range.
- Decompiler member names of user structures are drafts
  (`decompile::members`, `DecompileRequest::rename_member`): saving renames the
  field through `edit_types`, one undo step.
- Split out as new variable (the decompiler's context menu on a variable
  token that carries a `Token::split`) saves the split per function
  (`annotation.local-split.`, `knowledge/splits.rs`,
  `DecompileRequest::split_local`, one undo step). Every decompile of the
  function sends its splits, the baseline included (`run_split`), so local
  records resolve against the split result and the new variable is named,
  typed and commented like any local. Evidence includes printed names, so a
  split carries the function's local names, types and comments over to the
  split result (`carry_locals`: same identity apart from the name, else the
  one part of the split variable that does not hold the token split). A
  split the engine does not apply is refused before saving; a saved one
  that stops applying is a decompiler warning. Undo is the way back.
- Force *union* field (a submenu of the decompiler's context menu on a
  union field token that carries a `Token::union_edge`: Automatic, then
  each field, the printed one checked) saves the field per function and
  edge (`annotation.union-field.`, `knowledge/union_fields.rs`,
  `DecompileRequest::force_union_field`, one undo step); Automatic removes
  it. Forced fields go with the annotated decompile only
  (`prepare_annotations`), not the baseline. A field the engine refuses is
  not saved; a saved one that stops applying is a decompiler warning.
- Display As (Binary Ninja's terms; the decompiler's context menu on a
  token with a `Token::constant`): Default, Hexadecimal, Decimal, Octal,
  Binary, Character (ASCII only, so the output stays valid source;
  `Constant::has_character`, disabled otherwise: Rust's `b'A'` is a `u8`,
  so only one-byte constants there), and Enumeration ▸ listing the enums with members for
  the value (`TypeTable::enum_names`: a member, flags joined by `|` with
  nothing left over, or either after `~`). Saved per function by constant
  (`annotation.display-as.`, `knowledge/constant_display.rs`,
  `DecompileRequest::display_constant`, one undo step) and sent as `format`
  directives; enumerations resolve at each decompile, so enum edits follow,
  and one that no longer names the value is a warning. Not yet in the
  listing's operands.
- Override call signature… (Ghidra's "Override Signature", Binary
  Ninja's "Override Call Type"; the decompiler's context menu on any token
  of a call expression, `Token::call`) opens the signature form
  (`forms::signature::override_call_signature`) starting from the prototype
  the call is read with. Saved per function by call instruction
  (`annotation.call-signature.`, `knowledge/call_signatures.rs`, one undo
  step) and sent as `callproto` directives with the annotated decompile
  only; Remove override clears it. For calls through pointers and variadic
  calls.
- Menus offer only what applies where they open; an action that applies
  but cannot run now is greyed out with its reason. The listing's context
  menu: expand or collapse, where the item leads (Follow target, Go to
  function start, Show references…, Decompile; references only when there
  are any), copying, Rename and comment, classification (Disassemble,
  Create function, Undefine and Restore automatic analysis only when they
  apply, Define data ▸), then Function ▸ (Edit function…, Edit
  signature…, Edit function comment…, Retry function decoding, Delete
  function). Items that are commands carry their command action (`keybindings::command_action`), so their keys
  show; their click handlers still act on the clicked address. The
  decompiler's menu likewise: Rename, Change type of…, structure from
  uses, Split, Display as, Force field only on tokens they concern, then Go
  to and Show references… for what a Ctrl+click follows, then Edit
  signature… (on a call, the callee's: `EditSignature::function`) and
  Override call signature…. Inventory rows (`location_menu`) add Edit
  function…, Edit signature… and Delete function on functions, Change
  type… on data. Delete items use the kit's `.danger()`; the menubar and the
  decompiler's native menu cannot. One verb for setting a type everywhere:
  Change type… (Y, Binary Ninja's word). Edit signature (`kirin.edit-signature`,
  Analysis menu, `forms::signature::edit_function`) works from anywhere, starting
  from the prototype last decompiled this session (`PanelHub::signatures`).
  View's panel items (Program view, Inventory, Context, Decompiler) each
  add a panel of that kind, always. Tab and F5 are Navigate ▸ Show
  decompiler (`kirin.show-decompiler`), which shows and focuses one,
  adding one only when the window has none; Space (`kirin.toggle-graph`, View ▸ Graph
  view, checked while shown) switches Linear and Graph. F11 (`kirin.toggle-fullscreen`, View ▸
  Fullscreen, checked while fullscreen) toggles fullscreen for the window it
  is pressed in, a detached one included. The kit looks a
  menu item's key up from the element focused when the menu opened, then
  from the menu's own path, so every command key is also bound in the
  menubar's context (`keybindings::MENU_CONTEXT`) as an inert hint
  (`command_actions::hint`, ignored by every listener; equality ignores it):
  the menubar shows every key wherever focus is. A pointer click on a
  program toolbar control hands focus back to the view
  (`ProgramPanel::refocus_after_click`), so the view's keys keep working. Keep every menu at 20 entries or
  fewer: the kit scrolls a longer one to its checked item.
- A saved signature (`annotation.signature`) reaches the function's
  callers too: `type_annotations` sends a `PrototypeAt` for every callee
  that has one (call targets, references and the token map's `callee`), over
  the debug info's, so the engine types the arguments a caller builds and
  the results it reads, as Ghidra does. Locals with saved types keep them.
  A callee signature naming a deleted type is left out with a note, since
  the engine would refuse the caller's whole annotation set. Callers
  refresh because the decompiler panel re-runs on any knowledge revision.
- Direct identifier/comment editing is intentional. Preserve cursor position when
  saving drafts. Enter submits; Shift+Enter inserts comment newlines. Keep errors
  actionable and avoid strict C-identifier assumptions for compiler-generated names.
- The decompiler toolbar's language menu (Automatic, C, Rust, Go) replaced
  the per-line Instructions dropdown. Kuna has no C++ printer and picks one
  language per image (Rust whenever it finds Rust in it, so C++ with Rust
  linked in prints as Rust). A choice is a per-function assertion
  (`annotation.decompiler-language`, `Knowledge::edit_decompiler_language`),
  passed as `--language`; edits re-run in the language of the result being
  edited (`DecompileRequest::like`).
- Decompiler warnings belong in a discreet warning affordance. Warning icons use
  warning colors. Do not reintroduce large disruptive banners/modals casually.
- Listing operands (`symbols::operands`, given the instruction's address)
  name a hexadecimal literal equal to one of the instruction's memory
  references when that address has a name (`push 0x400012` reads `push
  pusheen`), outside a trailing `;` comment; the names stay links
  (`reference_ranges`).
- Strings are ASCII, UTF-8, UTF-16 or UTF-32 (`u8"…"`/`utf8`,
  `u"…"`/`utf16`, `U"…"`/`utf32`; Kuna reports UTF-8 for any non-ASCII run,
  kept as ASCII when it is pure ASCII). Kuna's inventory has no UTF-32, so
  Kirin scans non-executable memory of other programs for it
  (`analysis::data::scan_utf32`, in `open::derived`). Raw images' own scan
  (`scan_strings`) and the check at referenced addresses read all four.
  Wide units are printable ASCII; UTF-32 also takes any other non-control
  character while at least half the run is ASCII.
- Strings are listed in a nonmodal window per program view
  (`windows/strings.rs`, `kirin.strings`, Shift+F12), built from the composed
  program's string data items (`kirin_application::strings`), so user
  classifications appear and the table rebuilds when analysis or knowledge
  change, keeping sort, filter and the selected string. Selecting a row
  navigates. Strings are not an Inventory group, at the user's request.
- References use one `windows::references::ReferenceTable` component, both in the Context
  panel's References tab (compact; navigates on double-click/Enter) and in a
  persistent nonmodal table window, preserving selected reference
  identity through sorting. Numeric addresses sort numerically. Following selection
  is optional; table selection must not cause navigation feedback loops.
- The minimap overlays the program view, acts as a scrollbar, uses subtle content
  colors, leaves unavailable memory blank and provides region labels.
- Preferences have one close affordance and Escape closes them. Test focus and
  window lifecycle, not just rendered styling.

## Visual verification

Use a private **dummy headless Wayland compositor**, never the user's desktop.
The test compositor is **fakeland** (https://github.com/zortax/fakeland), cloned
and built at `target/tools/fakeland/target/release/fakeland`. This machine lacks
the `libgbm.so` development link, so rebuild with
`LIBRARY_PATH=$PWD/target/tools/linklib cargo build --release -p fakeland-cli -p fakeland-mcp`
inside the clone (`linklib/libgbm.so` points at `/usr/lib64/libgbm.so.1`).

`agents/tools/fakeland_session.sh DIR [--size WxH] [--app PATH] [-- KIRIN_ARGS...]`
starts Kirin in a private session with its own config, cache, data and state
under `DIR` (never the user's saved layout or recent files), waits for the
window to settle and prints the control socket. Then drive it with
`fakeland ctl --socket DIR/ctl.sock shot|click X Y|key ctrl+o|type TEXT|wait settled|stop`.
Running fakeland without that isolation restores the user's real session.
Kirin has no built-in sample program: pass a real binary after `--`
(`-- /usr/bin/true`) and check the interface on that. The app's own stderr
(panics, `eprintln!`) is not in `serve.log`: pass `--app` a wrapper script
that runs Kirin with `2>>FILE` (and `RUST_BACKTRACE=1`), or a panic on
exit goes unseen.

The older Sway harness `agents/tools/headless_ui.py` relied on unpacked tools under
`/dev/shm/kirin-wayland/root/usr/bin`, which are lost whenever `/dev/shm` is
cleared. Older usage:

```sh
PATH=/dev/shm/kirin-wayland/root/usr/bin:$PATH python3 agents/tools/headless_ui.py \
  --app target/debug/kirin --output target/ui/check.png
```

Run captures sequentially and coordinate the slot between agents. Inspect the
resulting image, app log and compositor log. The harness supports window-size and
session captures; check `--help`. Direct compositor resizing may bypass native
minimum-window constraints, so verify interactive resizing separately.

Temporary scripts under `target/ui/` are research artifacts, not stable product
APIs. `target/ui/memory-manager/harness.py` additionally runs a Python interaction
script; pass at least one `--click` so its pointer helper is compiled. Virtual
pointer focus transitions sometimes require a second click; inspect outcomes
instead of treating an injected event as proof the action happened.

Opening a GPUI dialog during initial Workspace construction is too early for its
component window state. Defer it with `cx.defer_in`; the CLI raw-import path uses
this. Test keyboard focus and actual clicks after layout/window transitions.

Latest evidence is under `target/ui/raw-import/`, `toolbar-alignment/`,
`status-idle-icon/`, `memory-overview/`, `reference-sorting/`, and `range-history/`.
Builds and tests were successful at the handoff, including explicit raw-image live
tests. This is evidence for that revision, not a substitute for checking new work.
