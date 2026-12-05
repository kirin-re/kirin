# Specification status

Audit date: 2026-11-27. This is a current-state overview; the [program-view work plan](program-view-plan.md) records implementation and validation evidence. Neither this overview nor the [UI cleanup checklist](ui-review.md) establishes completion of the entire [UI specification](ui-specification.md).

| Area | Current implementation | Remaining work |
| --- | --- | --- |
| Project ownership | SQLite assertions, transaction history, revision checks, undo/redo and opaque extension data; original engine facts remain separate from user knowledge | Project open/save-as workflows and broader image configuration |
| Backend | Cancellable Kuna workers, mapped byte backing, manual disassembly/undefine/restore and retry. Automatic known-function scheduling, entry-first opening, shared cancellation, pause/resume and coalesced cache checkpoints are implemented and benchmarked. Raw imports support explicit architecture, base, an optional entry and memory regions with durable SQLite settings; they open without engine work and analysis grows from the entry and from seeds (C at unclassified bytes, or Disassemble as ARM/Thumb), as in Ghidra; undoing a seed rebuilds the analysis | Flow-based discovery, resumable giant-function work, arbitrary raw-image engine mappings and bounded storage for very large analysis results |
| Workspace | GPUI Kit docking, keyboard panel movement/splits, stable panel IDs, restoration, responsive sidebars and source-bound companion panels. Welcome screen, persistent recent files and return to welcome after the last program closes | Detached windows, cross-window transfer and display/geometry recovery |
| Panel binding | Follow program view toggle or retained pinned snapshot; source closure is reported without silently rebinding a pin | Pinned project-knowledge snapshots and multiwindow source routing |
| Linear listing | Virtualized sparse code/data/undefined rows, actual byte previews and unclassified hex/ASCII, theme-aware syntax, function headings, user labels/comments, xref counts, multirow, disjoint mapped and character selection, horizontal scrolling and overlay minimap; byte cursor, branch arrows, `loc_` labels, token highlight, sticky headings, run headings with collapsible padding, hover previews (see `program-view-roadmap.md` Status) | Noncontiguous function/chunk ownership, composite items (designed, built with types) |
| Navigation and references | Address/symbol/offset Go To, per-view history, function/block navigation, semantic call/branch/memory-reference index, persistent, filtered References table window with optional selection following and Ctrl-click operands in Linear/Graph | Computed/indirect reference coverage, richer operand actions and broader architecture validation |
| Graph | Background layout, subdued edges, pan/zoom and keyboard zoom, fit/center, block navigation, block-header range selection, shared context actions and saved camera | Function chunks in one graph, selected-block first activation and large-graph performance acceptance |
| Decompiler | Syntax-highlighted editable identifier/comment fields, shared program selection, Ctrl-click references, search toggle, compact diagnostics, draft save/cancel/undo, retained semantic ranges and whole-identifier styling. Detached cold-body navigation retains the parent pseudocode | Global chunk ownership across views, escaped-comment draft handling and additional language/complex-expression resolvers |
| Labeling and comments | Function/global labels use native target addresses; locals/arguments use native variable evidence. Presentation names support qualification/compiler suffixes/Unicode, preserve identity and reject collisions. Function, statement and local comments persist in SQLite | Types are deliberately outside the current labeling task. Broader knowledge editing and bookmark/note workflows remain |
| Typed data | Data items carry a type: u8–u64, i8–i64, f32/f64, pointer (loader-supplied width and byte order), ASCII/UTF-16 strings and arrays of scalars. Users define data from the listing context menu (Define data submenu, Other type… form) or Analysis → Define data; definitions are SQLite classification assertions with undo/redo, tile selected ranges, and redefinition releases only whole touched items. Arrays are one object listed as rows of elements. Pointers into mapped, non-null memory are indexed as Pointer references, show their destination and follow with Enter. Automatic typing (`analysis::data`) rebuilds derived data from loader evidence (ELF/PE data symbols with sizes, REL/RELA/RELR and PE base-relocated pointer words, terminated ASCII/UTF-16 engine strings) and instruction access widths, on open and at most every two seconds during background decoding. It may type executable memory (raw images map everything executable) but never decoded instructions, known function extents, branch/call targets or remapped ranges; background decoding discards automatic items it overlaps. Raw images, which have no object metadata, additionally get: a one-time scan for terminated ASCII/UTF-16 runs of 5+ characters; strings at referenced addresses and at the targets of loaded pointer words; Address references for immediates inside the mapped image and Read/Write widths for constant-base indexed accesses; and function extents bounded by control flow (decoding keeps the prefix through the last reachable instruction unless an indirect jump leaves successors unknown). `tests/fixtures/raw-data` checks a flat x86-64 image against its source. On installed bash it types 6,164 items (699 named) in about 25 ms (debug) | Raw tables are typed by their first element only (no array length inference); split address constants (MIPS `lui`/`addiu`, ARM `movw`/`movt`) need constant propagation; non-returning calls are not modelled, so code after one stays in the extent. Mach-O chained fixups, MIPS/PowerPC/SPARC relocations and relocatable objects are not read for pointers; structs/enums, header import, keyboard shortcuts for common types and 16-byte realignment of undefined rows after an odd-sized item |
| Byte inspection | Virtualized hex/ASCII inspector, byte-range dragging and keyboard selection, address/symbol input, exact hex/UTF-8 copying, source navigation and explicit unavailable-byte errors | Dedicated dockable hex panel and broader large-range interaction acceptance |
| Themes and preferences | Preferences and About windows, custom theme files, live theme reload and 30 starter themes (Catppuccin, Solarized, Ayu, GitHub, Rosé Pine, Everforest, JetBrains, Kanagawa and others) | Full accessibility/contrast audit across every control |
| Analysis and signatures | Import only loads a program; the modal Analysis options dialog chooses DWARF/PDB types, library signatures and discovery lanes, and analysis runs cancellably in the background (Analysis → Analyze program… retries or reruns it). FLIRT `.sig` and Function ID `.fid` files from `$XDG_DATA_HOME/kirin/signatures` plus one-off files are matched by the program's Kuna server at Kirin's own function starts, including raw images, objects and functions found later; matched functions show where they came from. File → Export writes a program's named functions as a `.sig` or `.fid` | Rust signature-bank manifests, choosing a subset of the folder per architecture, and starting the server before the inventory finishes |
| Search and supporting panels | Inventory groups remain visible with virtualized entries; imports (with library) and exports from loader metadata; a Strings window; Context Details/References, background search with revision guards and statusbar activity (the byte inspector was removed on 2026-11-28) | Shared search-result panels, previews/export, types, notes, bookmarks, image overview and dedicated jobs/diagnostics panels |
| Extensions | Registry metadata and persisted opaque extension payloads | Runtime registration, declarative UI, capability grants, scripting and visualization contributions |
| Responsiveness and accessibility | Virtualized listings with binary address lookup, shared immutable instruction text, worker analysis/decompilation, cancellation, source/revision checks and selected keyboard/narrow-window checks | Complete large-project and large-graph acceptance, peak-memory limits and full keyboard/accessibility audit |

Kuna's pinned C, Rust and Go printers have syntax adapters and reference-spelling matchers. Tests cover captured engine output, native identity, qualified names, shadowing and ambiguous names. This does not establish support for every source language or every emitted expression. Unknown or ambiguous references remain unresolved.

Functions are still primarily represented in program inventory as contiguous extents. Decompilation now retains its reported body ranges: selecting a `keyd` cold error path no longer replaces its parent pseudocode. Shared range-set selections now preserve gaps in highlighting, copying and atomic classification. Inventory/graph ownership remains separate work. Cold symbols should retain their names; specialized `.constprop` functions must not be merged merely because their names share a prefix.

The Cargo boundaries separate domain models (`kirin-model`), durable storage (`kirin-project`), engine integration (`kirin-analysis`), application behavior (`kirin-application`), and GPUI rendering (`kirin`). Scheduling, query and project workflows belong in the application layer. Engine printer rules belong in the adapter. Desktop panels consume those APIs.

Project files intentionally have no legacy JSON migration, per the product decision. Layout and replaceable analysis-cache JSON remain separate from SQLite project storage.

Validation includes workspace tests, warnings-denied Clippy, opt-in real Kuna fixtures and selected interactions under a private headless Wayland compositor. The work plan identifies the captures and measured scope. Ongoing subtask results must be reviewed before this document records them as complete.

## Bundled fonts and Appearance settings (2026-12-02)

The interface defaults to the system sans-serif font. Lilex 2.630 is embedded
with its OFL license and registered at startup as the default code font. Preferences → Appearance → Fonts offers separate
interface/code families: system defaults or installed families, plus bundled Lilex
for code,
with a live preview. Choices persist across restarts and override color-theme
families. Missing saved families use the default for their role and remain
visible in the picker.
Technical text now reads the shared theme monospace family throughout the UI.
See `themes.md` for details.

Validation: formatting, workspace tests (live engine suites remain ignored),
warnings-denied workspace Clippy and desktop build passed. Private fakeland
checks of `target/debug/kirin` covered bundled rendering, switching both roles to
system fonts, theme reload, saved choices after restart, resetting to bundled
fonts and the sample listing. Captures are in `target/ui/fonts/`.

## User-defined types (2026-11-27)

See `agents/docs/types-roadmap.md` (Progress) for detail and remaining gaps.

- Types are project assertions (`kirin.types`) with undo, listed in Inventory's
  Types group and edited in a per-program **Types window** (`types_ui.rs`):
  layout table with gaps, layout bar, Pack, a C tab, and **Import C…** for
  pasted declarations or a header file.
- `kirin-application::types::c` is Kirin's C declaration parser. It validates
  while typing, reads Kirin's printed C and headers, and parses the engine's
  synthesized records. Kuna remains the final judge when decompiling.
- The Y form applies user types (`DataType::Typed`), and creates a structure
  over a selection. Typed data lists as a composite with field rows.
- The decompiler receives declarations, typed globals, retyped locals
  (**Retype …** in its context menu) and signatures (**Edit signature…**), and
  reports rejected directives as warnings.
- Engine-recovered `struct_N` records appear in the decompiler toolbar's `{} N`
  menu; **Adopt** creates the type and retypes the locals that used it.
- Live tests: `KIRIN_KUNA="$PWD/runtime/kuna/kuna" cargo test -p
  kirin-application --test user_types -- --ignored`.

## Decoding speed (2026-11-30)

- PEs decode against an ELF container and 1 MiB slices of their code, as
  native ELFs do: pepakura6.exe's background decoding fell from 224 s to
  about 60 s, with the same instructions (wined3d 317 s to 7.6 s, where
  whole-PE windows had timed out).
- A background window that passes its 2 s limit runs again with the
  foreground limit instead of failing the job or reading as undecodable
  bytes; the resume budget's time bound is 8 s. Runs a job waits for start
  before windows fetched ahead for later jobs.
- Kuna 1.1007-kirin.7 adds `raw-pcode --past-undecodable`; a job's first
  window lifts past bytes that do not decode and answers the resumes after
  them (`Window::serve`), so MSVC's jump tables in `.text` no longer cost an
  engine run per function after them. pepakura6.exe: 193 s at HEAD to
  43-48 s, same functions and instructions; the nine-architecture corpus
  scores the same.
- Not yet: the same on 32-bit ARM (literal pools), and Kirin's per-batch
  whole-program work, now the larger part of what remains.

## Detached windows (2026-11-30)

- Detach panel / Reattach panel (each panel's ⋯ menu; View → Detach
  panel) moves a live panel between its main window and a detached window
  (`detached.rs`), keeping
  its state; linked panels in either follow the main window's views, and
  the session restores them. Experimental.
- Detached windows have no title bar: the tab bar moves the window and
  carries its minimize, maximize and close buttons. Tabs dragged out of a
  window land in another window of the same main window, or in a new one;
  a detached window's only panel drags by its title. Closing a detached
  window closes its panels; Reset layout gathers them first.
- Not yet: drop indicators in the window being dropped on (Wayland sends
  it nothing during another window's drag), restoring onto a visible
  display
  when one is missing (moot on Wayland, where windows are placed by the
  compositor), named layouts.

## Callee signatures reach callers (2026-11-29)

- A function's saved signature is sent as a prototype when its callers are
  decompiled, so a caller's untyped locals and results take its parameter
  and return types (`decompile::type_annotations`). Test:
  `user_types::callee_signatures_type_their_callers` (a stack struct passed
  by address becomes `Pair`; `make()->second` through a typed return).

## Diagnostics and recovery (2026-11-29)

- Log at `$XDG_STATE_HOME/kirin/logs/kirin.log` (`diagnostics`), crash
  reports from a panic hook under `logs/crashes/`, shown at the next start
  with Copy report / Show report; Help → Show logs opens the folder.
- Terminal stderr uses colored severity labels; log files and crash reports
  remain plain text. A nonempty `NO_COLOR` disables terminal colors.
- Working copies are locked while open and record their project file and
  saved revision; at startup those a stopped Kirin left with unsaved
  changes are offered for Recover or Discard (`recovery_ui.rs`).
- Not yet: reports for native crashes (signals), a way to send a report.

## Analysis options and library signatures (2026-11-29)

- Importing loads bytes, regions and loader symbols only; the **Analysis
  options** dialog (`analysis_ui.rs`) then asks how to analyze. Its groups
  follow Preferences' setting rows: Debug information, Library signatures (the signature folder switch with its contents and an
  Open button, plus files added for this analysis alone) and Function
  discovery (Automatic or a custom lane count). **Not now** leaves the
  program unanalyzed with a notice offering Analyze…; **Analyze** saves the
  choices (not one-off files) as the next defaults.
- Debug information shows only what the file has
  (`types::debug::available`, read on a worker as the dialog opens): a
  DWARF switch when it has `.debug_info`; for a PE naming a PDB, a PDB
  switch naming the file found, or, when no search finds it, its recorded
  name and **Choose…**. A chosen PDB must match the program's GUID and age
  (`pdb::choose`, which then registers it, so analysis finds it and the
  project embeds it); choosing one needs Reanalyze on an analyzed program.
  With neither: "No debug information available for this program." The
  engine does not see a chosen PDB, so debug-info function names
  (`DebugInfo::names`) name placeholder functions (`debug::name_functions`,
  `ANALYSIS_VERSION` 22); this also names a DWARF program stripped of its
  symbol table.
- Separate DWARF (`types::separate`): found by build ID under
  `/usr/lib/debug` and by `.gnu_debuglink` (beside, `.debug/`, under
  `/usr/lib/debug`), checked by build ID or CRC, with dwz supplementary
  files followed; a program whose debuglink file is missing gets a DWARF
  row with Choose… ("Install its debug package or choose the file").
  Compressed sections (zlib, zstd) are read. Not yet: debuginfod.
- The signature folder is fixed at `$XDG_DATA_HOME/kirin/signatures` (and its
  subfolders); Preferences → Analysis → Signatures only opens it. Every
  import asks how to analyze (raw images take their wizard's choice).
- Matching runs in the program's decompile server (the fork's `identify`
  request) over Kirin's function starts: at analysis, and again once
  background decoding drains with unmatched placeholders. Only `sub_`/`FUN_`
  names are replaced; FLIRT wins over Function ID; names two starts claim, or
  that the program already uses, are dropped. C++, Rust, MSVC and Swift
  names are demangled as the engine demangles a program's symbols.
- Every matched function records what matched it
  (`Program::library_functions`, `LibraryMatch`: kind, file, and the FLIRT
  header's library name). The Inventory draws it with a library icon (the
  row tooltip says "matched by libc.sig"), the listing heading and hover
  title add the same phrase, and Context shows a **Library** row such as
  "rust-std-1.99 · std.sig" with the file's path as tooltip.
- Live test: `KIRIN_KUNA="$PWD/runtime/kuna/kuna" cargo test -p
  kirin-application --test analysis_options -- --ignored` (needs cc and c++).
- Analysis → Analyze program… on an analyzed program opens with its options
  and offers **Apply** (names from now on, no reanalysis; DWARF/PDB need
  **Reanalyze**). Closing the "Not analyzed yet" notice labels the program
  by hand, saved in the project. Retry function decoding left the Analysis
  menu and palette; it stays in the listing's context menu, whose function
  commands now sit in a **Function** submenu.
- File → Export → **FLIRT signatures…** and **Function ID database…**
  write the active program's named functions (the user's names included;
  not `sub_` placeholders or import stubs) through the program's Kuna
  server, which fingerprints them with the matchers' own code. The save
  dialog opens in the signatures folder, so later analyses use the file.
  FLIRT patterns leave variable the bytes that encode addresses outside
  the function. On libc, 1,867 exported functions took 0.7 s; matching
  libc against its own files named 1,288 (FLIRT) and 1,186 (Function ID),
  none wrongly. Live test: `analysis_options`
  (`exported_signatures_name_another_programs_functions`).
