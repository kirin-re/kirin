# Polish audit

2026-11-27. Scope: make existing behavior clearer, faster and easier to maintain
before expanding features. This is an active audit, not a completed quality gate.

## Menus and command consistency

The stock GPUI Kit menubar already supplies hover switching. Its visual treatment
was checked in light and dark themes. Organization still needed work: decoding
retry lived under Edit, Inspect bytes under Navigate, and classification commands
were absent. The menu catalog now lives beside application command registration,
with File, Edit, View, Navigate and Analysis groups. Existing commands are exposed
without adding new operations. A registry test rejects missing or duplicate IDs
and malformed separators. Cancel analysis was misleading: that action cancels
opening a pending binary, so its label now says Cancel opening binary in File.

Remaining checks: actual keyboard traversal, menu shortcut labels, disabled-state
accuracy during drafts and background work, context-menu naming, and empty-workspace
behavior. Menu construction currently runs during Workspace rendering and asks
several availability questions that scan functions. Measure that cost before
introducing caches; cache keys must include selection, project state and analysis
revision, not just the active binary.

## Structure

The five Cargo crates have useful responsibilities: semantic data, SQLite project
storage, Kuna integration, application behavior, and desktop rendering. Keep these
boundaries. More packages alone would not fix the current maintenance problems.

The largest desktop files mix responsibilities: program_panel.rs handles listing
rendering, interactions and view lifecycle; main.rs handles opening, persistence,
menus and layout; commands.rs combines palette behavior and execution. Extract
cohesive responsibilities when changing them, keeping application rules out of
GPUI callbacks. The menu catalog extraction is one such change. Avoid parallel
implementations of selection, command availability or annotation identity.

## Memory and latency

Existing measurements show an unfinished problem: the 40.9 MB `gh` binary reached
about 830 MiB while producing 842,695 instructions in a 90.85s run. This is a dev
build measurement, not a release benchmark or a complete analysis of that binary.
The million-instruction pause limits growth per analysis session but does not
provide bounded storage when the user resumes repeatedly.

Code inspection identifies likely contributors to measure separately:

- Background decode clones the baseline Program before producing a new snapshot.
- Listing spans retain formatted instruction/data strings alongside Program data.
- Published snapshots may overlap in lifetime with background, pinned and cached
  snapshots. Arc avoids copying shared byte backing, but not every owned string.
- `Program::function_at` is a linear scan; menu availability and multiple panels
  call it. Overlapping function extents mean a naive predecessor lookup would
  change behavior, so an index must preserve ownership semantics.

Two interaction-path fixes are already implemented: mapped decompiler selection uses
binary instruction lookup instead of a whole-program scan on each drag, and
Undefine validation reads the Program rather than cloning it for every selected
range. Exact range selections also prevent a sparse hot/cold selection from
accidentally processing the entire intervening span.

Next performance gate: compare release-build startup, steady-state RSS, peak RSS
and selection/menu interaction latency on `ls`, `bash`, `keyd` and `gh`. Attribute
costs to snapshot preparation/publication and index construction before choosing
shared immutable records, incremental indexes or storage changes. Report input
size and instruction/function counts with every result.

## Interaction and visual consistency

Current fixes: fixed status activity slots prevent message-induced horizontal
jumps; shared disjoint selections drive highlighting, copy and classification;
classification commits all ranges as one undoable edit. The preferences window now fits its controls more closely and has an Open themes
folder action instead of a raw path; the path remains available in its tooltip.

Still audit focus and Escape behavior, drafting interruptions, command naming,
empty and failed states, scroll/selection behavior at view boundaries, narrow
layouts, and theme contrast. Verify real interactions in private headless Wayland;
screenshots alone cannot establish keyboard or state-transition correctness.

## Release baseline from this pass

Single sequential runs, fresh application cache directories, OS page cache not controlled. Optimized application benchmark with real Kuna, no GUI. `gh` stops after about 15 seconds of background work and is incomplete. GNU time RSS includes descendant resource accounting; these figures do not isolate the desktop process or distinguish simultaneous heap ownership.

| Input | Open (s) | Background (s) | Instructions | Complete | Max RSS (MiB) | Function lookup p95 (µs) |
| --- | ---: | ---: | ---: | --- | ---: | ---: |
| ls | 0.419 | 1.446 | 23,036 | yes | 138.5 | 0.109 |
| bash | 0.294 | 8.614 | 253,452 | yes | 283.2 | 1.305 |
| keyd | 0.369 | 1.062 | 15,520 | yes | 142.0 | 0.075 |
| gh | 1.204 | 15.048 | 206,940 | no | 368.0 | 32.595 |

The lookup sample spans 1,024 function-entry queries across the inventory. It excludes rendering, event dispatch, project state and command construction. `gh` lookup cost is measurable but does not establish that menu rendering is a bottleneck. Snapshot preparation grows to about 76 ms per batch by the end of the short `gh` run, and 52 ms at the end of the complete `bash` run; it happens on workers. Measure publication latency and live snapshot overlap next. Raw JSON/time results are in `target/benchmarks/polish-release/`.

Visual review: `target/ui/polish-menubar/analysis.png` verifies the new Analysis menu. Preferences captures `target/ui/preferences-compact/appearance-final.png` and `program-recheck-short.png` show both pages fitting; the isolated launcher recorder confirms the requested themes folder was created and passed to the native opener. An earlier concurrent capture had clipped text; two isolated recaptures did not reproduce it.

## Listing lookup and shared text (implemented)

`Listing::row_for_address` previously scanned all preceding spans. It now uses a
lower-bound search on the existing address-ordered spans, without allocating a
second index. Exact function entries still select the heading; interior bytes
select their instruction/data row; unmapped gaps return no row. Tests cover all
bytes in the small fixture and the existing terabyte-sized sparse region.

Instruction mnemonic/operand text is now immutable shared text (`Arc<str>`).
Program snapshots and listing rows retain the same allocation rather than making
fresh string copies. Serialization still emits strings. Replacing text in a new
snapshot does not mutate an earlier snapshot or its listing. Bytes and other
snapshot fields still need further memory accounting; this is not full paging or
an incremental snapshot implementation.

Reproducible synthetic benchmark:
`cargo run --release -p kirin-domain --example listing_benchmark -- 500000`.
It constructs 500,000 four-byte instructions, builds the listing, and samples
2,048 interior-byte address lookups across the entire listing. Single sequential
runs on the same machine; timings are not end-to-end UI frame measurements.
RSS/HWM below come from this benchmark's own `/proc/self/status`, unlike GNU time's
descendant-inclusive numbers above.

| Implementation | Build ms | Lookup p50 ns | Lookup p95 ns | Retained RSS KiB | Peak RSS KiB |
| --- | ---: | ---: | ---: | ---: | ---: |
| Linear lookup, copied strings | 71.858 | 927237 | 1904790 | 208580 | 255236 |
| Binary lookup, copied strings | 63.393 | 804 | 1333 | 208512 | 255236 |
| Binary lookup, shared strings | 55.480 | 640 | 1226 | 163480 | 206328 |

Workspace library/binary tests and all-target warnings-denied Clippy passed.
Tests explicitly check shared allocation identity and snapshot edit isolation,
as well as selection and region-boundary behavior.

## Shared command dispatch and shortcut hints (implemented)

Eleven program navigation/inspection shortcuts now dispatch the same command IDs
used by menus and the command palette. Removed their separate program-local action
handlers; selection and zoom remain local view actions. The program publishes its
identity before propagating a keyboard command to the workspace executor, so the
focused program remains the target. Input/control contexts exclude these bindings.
Preferences uses its existing global action in the menu, exposing Ctrl+, there.

Classification menu/palette actions now require ready project knowledge, matching
the context menu, instead of merely requiring a program. Disassemble also requires
a source binary. The unavailable opening-cancellation reason now says that no
binary is being opened, distinguishing it from background function analysis.

Headless Wayland evidence under `target/ui/polish-commands/`: `goto.png` and its
saved session show G navigating to 0x1040 with a history visit; `back-menu.png`
shows Alt+Left restoring 0x1004 and correct enabled Forward/disabled Back plus
actual shortcut hints; `menu-keyboard.png` shows Down/Enter activating Go To from
the menu; `empty-analysis.png` shows unavailable Analysis operations disabled on
the welcome screen. Build, command-registry tests and warnings-denied all-target
Clippy passed. This does not establish every draft/focus interaction or every
platform's native menubar behavior.

Additional command checks: `filter-input.png` keeps typed `g` in the Explorer
filter rather than opening Go To; `graph-next-block.png` and its saved session
confirm Alt+Down selects 0x1009 while remaining in Graph presentation.

## Fine-grained block scaling

ELF section resolution increases the number of named memory blocks, exposing a
region × instruction loop in listing construction. The benchmark now accepts a
second argument for region count:
`cargo run --release -p kirin-domain --example listing_benchmark -- 500000 1000`.

| Implementation | Build ms | Peak RSS KiB | Retained RSS KiB |
| --- | ---: | ---: | ---: |
| Per-region scan | 5443.243 | 143308 | 143308 |
| Sorted sweep with owned temporary rows | 129.677 | 206320 | 163720 |
| Sorted sweep with borrowed object descriptors | 69.901 | 150772 | 143328 |

These are single synthetic release runs. The final sweep creates display rows
only when publishing listing spans and sorts lightweight references without an
auxiliary stable-sort allocation. Contiguous named blocks may divide an
instruction/backing allocation without duplicating or losing its row; true holes
and overlapping objects remain invalid. An independent domain regression covers
an instruction crossing three named blocks, unordered region metadata, duplicate
instruction rejection and a true hole. All ten domain tests passed.

The finer ELF layout also exposed minimap label collisions: tiny early segment
remainders could displace major section labels. Overview snapshots now cache a
region priority order by listing extent; painting chooses non-overlapping labels
with a bounded occupancy map. All region boundaries/names remain available in
Explorer. `target/ui/elf-resolved/minimap-regions.png` verifies `.text`, `.rodata`
and other substantial sections are visible for the real `ls` binary. Tests cover
priority over tiny fragments, minimum label spacing and small viewport handling.

The real ELF open/restore captures `target/ui/elf-resolved/ls.png`,
`ls-regions.png` and `minimap-regions.png` show 37 resolved primary regions with
section names and retained segment fragments. Installed ELF resolver tests,
classification-refinement tests, the independent cross-block listing tests,
build and desktop all-target Clippy passed. The separate memory-block management
window remains in implementation and is not claimed complete by these captures.

### ELF memory blocks and project memory layouts

ELF loading now resolves allocated sections against `PT_LOAD` mappings rather than
showing duplicate sections and segments. Matching file-to-address mappings share
primary bytes; section names split segment remainders, while permissions come from
the actual load segment. BSS tails remain implicit zero fill. Conflicting mappings
and allocated sections outside load segments are preserved in explicit overlay
spaces; overlays contain only the alternative subranges, and identical alternative
mappings are coalesced. Native Kuna analysis continues to use the primary load map.
Malformed bounds and compressed allocated sections are rejected explicitly. Loader
cache v2 invalidates old region layouts without changing SQLite project intent.

View → Memory regions (formerly Memory blocks) opens an image-bound separate window with a virtualized block
list, address-space/backing/permission details, byte inspection, create/edit/split/
remove, project undo, and Restore loader layout. A versioned SQLite assertion stores
the complete user layout; the original binary and automatic-analysis cache remain
unchanged. File mappings validate source identity and bounds before committing.
Removing the last primary block is rejected. All views compose the same revision;
removed selections fall back to surviving memory and invalid history is discarded.
Metadata changes share byte allocations and retain analysis. Changed primary backing
removes affected facts and disables native analysis of changed ranges; decompilation
is conservatively unavailable until the primary mapping is restored because the
engine may read globals outside a function. Overlay byte inspection cannot navigate
into unrelated primary-space addresses. Saved classifications survive temporary
unmapping and become active again after undo/restoring the loader layout.

Coverage includes deterministic ELF overlap/remainder/BSS/permission fixtures,
10,000-section resolution, installed ls/bash/keyd, cross-block instructions and
classifications, durable layout undo/reset, file identity/bounds rejection,
classification suspension/restoration, and removed-selection history repair.

## Persistent references and application information

References now open in a nonmodal, source-bound window using GPUI Kit's virtualized
DataTable. Direction, kind, destination address, symbol and source instruction are
separate resizable columns. Filtering is cached outside painting. Results remain
anchored while rows navigate the originating program; Follow selection optionally
tracks external selection changes. Reinvoking References retargets the existing
window for that source. Closed or mismatched sources cannot receive navigation;
unmapped references remain visible. No indirect references are inferred.

`target/ui/references-window/navigate.png` shows an anchored 0x1040 query after
keyboard navigation to its incoming call at 0x1009. `filter.png` verifies filtering
and its empty state; `follow-verified.png` shows the query tracking a subsequent
program selection at 0x100e. A floating tool window remains open across navigation;
stacking still follows the compositor's window policy.

Help → About Kirin is available from the welcome screen and command palette. It
shows the build's application version, supported Kuna version and GPUI Kit credit,
with one close button and Escape dismissal. `about.png` and `about-escape.png`
verify opening from the menubar and closing by keyboard without a binary open.

The main window advertises the current configured 400×320 minimum. An interactive
resize in the private headless Wayland compositor stopped at exactly 400×320
(`main-minimum-final.tree.json`). The capture harness now records compositor trees
and supports explicit floating-window resizing; compositor-command resizing may
ignore application minimum hints, so the minimum check used a pointer drag.

Reference projection regressions cover incoming/outgoing destinations, an interior
instruction address, distinct reads/writes to one address, and unmapped targets.
Those tests, menu registration validation, the desktop build and all-target Clippy
passed. Export and a dockable general results surface remain future work.

The default right dock now contains Decompiler and Context tabs, initially showing
Decompiler at 400px width. Reset layout moves existing decompiler entities into
that group and creates one only when absent. Saved custom arrangements are not
rewritten on startup. `target/ui/default-decompiler/fresh.png` and `reset.png`, plus
their saved sessions, confirm both tabs, the active decompiler and the dock width.
Existing layout restoration tests and Clippy pass.

Headless Wayland manager checks: real `ls` metadata rename survived manager close
and full application relaunch (`target/ui/memory-manager/saved-reopened.png` and
`escape-final.cancelled.png`). An `objcopy` fixture with an allocated section outside
all load segments exposes its real `00..3f` bytes in `elf.overlay.31`, with primary
navigation disabled (`overlay-final.png`). At 640×420 the detail controls fit; the
editor scrolls its fields while Save/Cancel and validation errors remain fixed in
the footer. Escape cancels a focused field draft, then closes the window. Final
workspace tests and all-target Clippy pass; the installed ELF resolver check passes.

## Reference sorting and memory-window polish

References columns now support ascending/descending/default order. Address sorting
is numeric, ties preserve reference identity, and filtering retains the chosen
sort. Reordering restores the selected reference without navigating again.
`target/ui/reference-sorting/descending.png` shows three incoming calls sorted by
address with the previously selected first call highlighted in its new last row.
Its saved session retains exactly one navigation for that selection. The focused
sorting/filtering regression, build and Clippy passed.

The memory manager now has a permission-colored overview for the selected address
space. Selection outlines, address bounds, hovered block names and click-to-select
connect the map to the block list. Gaps remain unmapped; overlay spaces have their
own extent. Cached snapshots contain at most 512 paint bins per space and sorted
spans for exact binary-search hit testing. Tests cover gaps, exclusive ends,
overlays, a one-byte space, near-u64-max addresses and 10,000-block inventories.

Explorer's Memory regions header exposes a visible Edit action (Manage memory
blocks) and a matching context-menu item, routed to Explorer's own source image. Manager rows are denser
and use the program selection color. Details separate address range, permissions
and backing; block actions sit below the title, while draft Save/Cancel remain in
the persistent footer. Repeated block names receive address suffixes in Explorer
and the manager without modifying loader or project names.


`target/ui/memory-overview/from-explorer.png` verifies the direct Explorer entry
point and structured inspector; `polished-minimum.png` verifies a 640×420 draft
with selected block visible after resizing and persistent Save/Cancel. The map
selection checkpoint selects `.got` and reveals its list row. `overlay-map.png`
shows the separate 64-byte overlay extent, and `explorer-menu.png` verifies the
header context-menu entry. Memory overview/label tests, inventory tests, build and
all-target Clippy passed. Stored memory names and binary bytes are unchanged by
this presentation work.


### Raw-image import and toolbar follow-up

File → Import raw binary and the welcome-screen action open an import form for
architecture/endianness, ARM versus Thumb, hexadecimal base and entry addresses,
block name and writable permission. `kirin --import-raw PATH` opens the same form.
The initial mapping covers the entire file at offset zero; Memory regions → Edit
opens the existing block manager for names, splits and permission edits.

The domain snapshot carries explicit loader settings and a separate source hash.
Kuna receives those settings during discovery, foreground/background decoding and
decompilation. Project/cache identity includes the interpretation, so one file
imported at different bases or for different processors has separate knowledge.
The source hash still verifies the original bytes. Import provenance is stored in
SQLite extension data, not only in the replaceable cache. Recent entries retain
the source name and interpretation while reopening the project; a missing cache
can be rebuilt from its SQLite settings.

Supported presets are x86-32/64, AArch64, ARM/Thumb, MIPS32 little/big endian,
PowerPC32 big endian and RV64GC. Addresses are bytes; word-addressed processors
and x86 real-mode segment configuration are not exposed. Kuna's raw loader uses
one contiguous executable mapping and native direct-call discovery. Arbitrary
primary remaps retain the existing analysis-exclusion behavior; they are not
silently passed to Kuna as though its mapping had changed. Automatic string
inventory remains unavailable for raw images. The existing 256 MiB input limit
still applies. Failed function discovery does not discard mapped raw bytes.

Validation: workspace tests, all-target Clippy and formatting; live pinned-Kuna
fixtures for all nine presets, decoding/decompilation at two bases, background
decode and source-change rejection; SQLite reopen after cache deletion with a
saved memory-block edit; an undecodable one-byte input. Headless Wayland captures
under `target/ui/raw-import/` show the form, successful import/decompilation at
0x4000 and the matching memory manager.

The idle rightmost status slot now contains a muted information icon. The program
toolbar has a fixed nonshrinking height with vertically centered controls in both
Linear and Graph. Dedicated headless captures are under `target/ui/status-idle-icon/`
and `target/ui/toolbar-alignment/`.

## UI polish pass (2026-11-27)

- Memory regions window and raw import share `RegionEditor`: list, detail with
  colored Read/Write/Execute chips, and an in-place edit page with its own back,
  Cancel and Save buttons. The window footer no longer changes while editing.
- Raw import is a three-step wizard: Processor (inline searchable list),
  Load address, Memory regions. Regions are persisted in `RawImage.regions`.
- Explorer region rows offer "Edit region…" (and double-click) to open the window
  on that region's edit page. Rows reserve scrollbar space only when a group overflows.
- References window: colored kind/address/symbol columns, highlighted
  instructions, and a Follow selection checkbox.
- Tooltips trimmed to at most two short sentences. Shortcut hints use
  "Save (Enter)". Dialog titles use "Dialog: item".
- Welcome page: import action cards, shortcut keys, Preferences in the header.
- Loading, empty and stale states share `kirin/src/panel_state.rs` (built on
  GPUI Kit `Empty`, `Spinner`): centred `loading`/`empty` replace content; a slim
  `notice` strip sits above retained content (refreshing, stale after failure,
  source closed). Used by Decompiler, Graph, Explorer/Context, References and the
  unavailable panel. Titles have no trailing period.

## Large inputs and engine memory (2026-11-27)

The 256 MiB input-size guard is gone. Measured inside a 4 GiB cgroup scope
(`systemd-run` for the benchmark only; the product cap is portable), release
`analysis_benchmark`, pinned Kuna 1.1007, cold application cache:

| Input | Size | Result | Open (s) | Kirin heap at end | Mapped file pages |
| --- | ---: | --- | ---: | ---: | ---: |
| VSCodium `codium` ELF (sha256 in `target/benchmarks/large-inputs/inputs.sha256`) | 214 MiB | Kuna stopped at the automatic 3.0 GiB cap with the memory error | 31.7 | n/a | n/a |
| Sparse 1 GiB raw x86-64 image (fixture at offset 0) | 1 GiB | Opened; function discovery hit Kirin's 120 s query timeout | 123.5 | 0.5 MiB anonymous | 1.03 GiB (reclaimable) |

- Sources are read once, or mapped at 64 MiB and above; memory blocks are
  zero-copy windows. Hashing is chunked and cancellable, and verified identities
  are cached by file stamp, so decode and decompile checks no longer rehash the
  file. The background decoder runs Kuna on the original file and rechecks the
  stamp after every query instead of copying the binary into `/tmp`.
- Every Kuna process has a memory cap: Automatic (40% of available memory, at
  least 512 MiB), Custom (GiB) or No limit, in Preferences → Decompiler.
  `KIRIN_KUNA_MEMORY_MIB` overrides it for tests. A portable watchdog samples
  resident memory every 50 ms. On Unix, a data rlimit at 150% of the cap is a
  backstop, and core dumps are disabled.
- Remaining limits are engine-side. Kuna's first object pass used more than
  4.4 GB on the 214 MiB VSCodium binary, and its raw-image function discovery
  did not finish within 400 s on 1 GiB. Neither depends on Kirin's backing.

## Alerts and status (2026-11-27)

The status bar's right-hand slot mixed running tasks, confirmations ("Layout
reset", "Kuna 1.1007") and errors behind one info icon, while import failures used
a differently styled `Alert`. Now `alerts.rs` defines the tones and both surfaces:

- Strips: import progress (spinner, Cancel), import failure (error, Retry and
  Dismiss), and layout, session and recent-file problems as keyed warning banners
  that replace instead of stack. Panel notices and the Bytes window status use the
  compact density of the same strip.
- Toasts: unavailable commands, failed restores, stale search results and the
  existing knowledge/copy messages, now toned instead of all-Info.
- Status bar: analysis on the left, running tasks with a spinner on the right,
  blank and unframed when idle. Confirmations of visible effects were dropped.

Evidence: `target/ui/alerts/{importing,failure,opened}.png` (`target/debug/kirin`).

## Shared references table (2026-11-27)

The Context panel's References tab used a hand-built two-line button list while
the References window used a sortable `DataTable`. Both now use
`reference_ui::ReferenceTable` (filter, numeric sorting, kind colours, styled
instructions, count footer, row context menus via `location_menu`). The docked
table has compact columns and navigates on double-click or Enter, because the
Context panel follows the selection and navigating on select would replace the
list under the pointer. The window keeps navigating on selection and now also
has row context menus. Evidence: `target/ui/alerts/context-refs.png`.

## Context details (2026-11-27)

The Details tab now leads with what is selected and uses the listing's syntax
colours: the address (number colour) with any range, the containing function and
offset (click selects the function), and the region with `rwx` permissions. An
instruction section renders through `assembly_style` with its bytes and a
clickable direct target. A defined-data section shows its name, type, value
(string or number colour, wrapped to three lines) and size. Annotations have
icon actions in the section header and show the name and comment in function
and comment colours. Program-wide facts move to the end. Knowledge errors use
the compact error strip. Instruction, data and region lookups binary-search
their sorted vectors instead of scanning on every render. The Pencil icon was
added to the embedded Lucide list in `assets.rs`; icons outside that list and
the default set render blank. Evidence: `target/ui/alerts/details-{call,data}.png`.

## Status bar sizing (2026-11-27)

The right-hand status area reserved 58% of the window (up to 560 px) whether
or not anything ran, leaving a large blank framed slot beside "Analysis idle".
Slots now size to content: analysis sits at the right edge, with progress and
pause controls only while running and a minimum width then; a running task's
slot appears to its left. Evidence: `target/ui/alerts/status-{idle,running}-crop.png`.

## Selection-based classification (2026-11-27)

Disassemble, Undefine and Restore automatic classification opened an address
dialog pre-filled from the selection. They now apply immediately to the
selection's ranges (disjoint ranges stay separate), or with only a cursor to
the containing instruction, data item or listing row; Define data presets
already worked this way. C and U are bound in the program view and shown in
the context menu. Undefine is disabled where nothing is defined and Restore
where no manual classification overlaps. Errors are toasts; results show in
the listing and undo normally. "Define data → Other type…" keeps a dialog,
which now asks only for the type. Verified with `target/debug/kirin`: U on a
CALL leaves six unclassified bytes and C decodes the same CALL again
(`target/ui/alerts/classify-{menu,undefine,redisassemble}*.png`).

Remaining: disassembly at a cursor in undefined bytes covers one listing row
(up to 16 bytes) as a bounded linear sweep, as the dialog's default did. A
flow-following "disassemble from here" would need engine support for user
ranges, which `decode_range_mut` deliberately disables.

## Command palette (2026-11-27)

- Commands: one line per command (label, muted description, shortcut as key
  caps, right-aligned). Groups: Recently used (this session, query empty),
  All commands, and Unavailable now, which shows each reason in place of the
  description. The palette no longer lists itself. The footer shows the
  filtered count and key hints.
- Find: results carry a kind (address, function, data, annotation) with an
  icon and listing colours; the address sits in its own right-aligned column
  instead of being repeated in the description. Search ranks exact names,
  then prefixes, word starts, substrings and secondary text. Functions and
  data match user names, with the loader name kept as secondary text ("Function,
  originally main"), and duplicate Name annotations are omitted. Diagnostics
  and truncation use the compact alert strip. An empty query explains what
  can be searched.
- Shortcut key caps are parsed with `Keystroke::parse_with_os`, because
  `Keystroke::parse` only accepts `'static` strings. Command items do not use
  `CommandItem::action`: confirming would dispatch the action and also call
  `on_confirm`, running the command twice.
- Hash, SquareFunction and Database were added to the embedded icon list.

Evidence: `target/ui/palette/{commands,find,commands-filtered}-crop.png`
(`target/debug/kirin`).

## Cross-architecture analysis (2026-11-27)

Raw imports now go through a generated ELF container with user regions, and Kirin
does its own flow analysis (descent, gap crawl, noreturn inference, call-target
functions, jump tables, ARM/Thumb modes; see AGENTS.md "Flow analysis"). Measured
with release `analysis_benchmark`, pinned Kuna 1.1007, cold caches, inside a
4 GiB scope. "Before" is a build of commit `f83a469` (it predates the session's
other uncommitted changes too); it had no region imports.

Corpus: `target/benchmarks/arch/corpus.c` (163 functions: loops, switches,
noreturn panics, a handler pointer table, 67 strings), compiled `-O2` with
clang 23 for each target. Truth is the ELF's symbols and objdump. Raw = the
whole `.bin` as one region; regions = text executable, rodata, bss.

| Target | ELF functions / instructions | Raw functions before → after | Raw instructions before → after | Raw false starts |
| --- | --- | --- | --- | ---: |
| x86-64 | 163 / 100% (unchanged) | 75 → 163 | 100% → 97.1% (padding not listed) | 0–1 |
| i386 | 163 / 100% | 75 → 163 | 100% → 97.3% | 0 |
| AArch64 | 163 / 100% | 58 → 163 | 100% → 100% | 27 (switch case blocks) |
| ARM + Thumb mixed | 163 / 99.9% | 36 → 148 | 17.9% → 82.4% | 25 |
| Thumb | 163 / 100% | 58 → 163 | 100% (1306 bogus) → 97.8% (0 bogus) | 6 |
| MIPS32 BE/LE | 163 / 85%* | 58 → 162 | 85% → 85%* | 34 |
| PowerPC32 BE | 163 / 100% | 58 → 160 | 100% → 98.6% | 0 |
| RV64GC | 163 / 100% | failed → 109 | – → 97.1% | 27 |

\* MIPS truth counts entries objdump lists that neither build decodes; ELF and raw
agree. Raw imports now find 66–67 of 67 strings and all 64 table pointers (before:
none). Background time stays under 0.6 s except mixed ARM (about 9 s, bounded by
the resume budget).

The "before" raw numbers come from Kuna's raw loader decoding everything linearly,
which on separate rodata happened to stop at data. Without the crawl, the
container path alone fell to 3% on AArch64 and PowerPC (Kuna's ELF discovery does
not follow calls there).

vexide `basic.bin` (Thumb, raw, 270 functions): 264 found (5 false), 97% of
instructions, 8 bogus (was 155), 448/469 literal-pool words typed. Background
about 12 s (was 6.5 s): jobs hit the 2 s resume budget. The vexide ELF has
270/270 functions and 99% of instructions. `/usr/bin/bash` (1,543,096 bytes, sha256
`f30311f5eb539aae…`) has 2762 functions, 0 failed, 8.2 s background.

Remaining: offset jump tables other than `tbb`/`tbh`; RISC-V `auipc`+`jalr`
calls; mixed ARM/Thumb functions with no call or pointer evidence and ambiguous
bytes; the container cache is never pruned. The raw-import region editor was
not captured this round: the headless Sway toolchain under `/dev/shm` was gone.

## Import and processor selection (2026-11-27)

- Import object file and Import raw binary are one Import binary action. The
  header is sniffed with `object::FileKind` (first bytes, on the worker); files
  without a recognized container open the raw-import wizard with a note saying
  so. Import as raw binary… stays in the command palette to force the wizard.
- The processor catalog lists each language once (208 → 186 entries): ARM and
  Thumb were two rows for the same language. The instruction set is now a
  separate Automatic / ARM / Thumb choice on the load-address step; Automatic
  reads the entry's bytes with the heuristic analysis already used per function.
- Processor search matches words in any order against the description and
  language ID, with endianness synonyms and common aliases. "v7 le" and
  "arm little" previously returned nothing; they now list the v7 LE languages
  and the 32-bit little-endian ARM languages first.
- Keyboard: the search is focused when the wizard opens (it was focused before
  the dialog took focus), and Enter advances each step instead of closing the
  dialog. Checked in fakeland with `target/debug/kirin`: opening
  `target/benchmarks/arch/arm.bin` without flags, typing "v7 le" and pressing
  Enter three times imports it as ARM (`target/ui/fakeland/merged5/`).

## Program view roadmap (2026-11-27)

Phases 1–5 of `program-view-roadmap.md` and the phase 6 Y key. The roadmap's Status
section lists what landed. These findings came from fakeland checks against
`target/debug/kirin` on `/usr/bin/true`:

- **Down arrow.** It stopped at a function heading that shares its entry's address.
  `cursor::moved` now skips non-selectable rows at the same address.
- **Branch arrows.**
  - Path-stroked arrows varied by a pixel from row to row and sometimes vanished
    while scrolling or zooming. They are now pixel-snapped quads, with dashes phased
    by row position so they run continuously across rows.
  - Coloured endpoint borders on every arrow were distracting. Only the active
    arrow colours its endpoints.
- **Sticky heading.**
  - The overlay drifted on keyboard paging, scrollbar drags, minimap jumps and
    sideways scroll, and it could not take clicks. The list now draws it, and it
    pushes off like CSS sticky.
  - Go to and keyboard movement put their target under the heading. `reveal_top`
    and the cursor reveal now keep the target one row below it. Restoring a saved
    viewport keeps its exact top row, so the view does not creep up after reanalysis.
  - The Xrefs button sat high in its row. It is now centred.
- **Drag over unclassified bytes.** Dragging past the edge no longer auto-scrolled
  over unclassified bytes: the byte cell under the pointer kept resetting the
  selection head. Edge bands now belong to the scroll tick. Checked with a held
  drag from 0x7c50: the view scrolled and the selection grew to 573 bytes.
- **Unclassified runs.** Long runs get one heading row. Filler lines collapse to
  "▸ Padding: 00 × 80 bytes" and expand on Right, double-click or the context menu.
  A terabyte zero-fill region lists as three rows without its bytes being read
  (domain test).
- **Hover previews.** Hovering `dcgettext` previewed its first three instructions.
  The card closes as soon as the pointer leaves the link, and on scroll or click.
  Hovering Xrefs listed `function+offset · call`.
- **Bookmarks.** Removed again at the user's request. They are deferred.
- **Key repeat.** Holding an arrow and then pressing Shift did not start a
  selection: the repeat re-sends the original keystroke. Extension now follows
  the live Shift state. Holding Right from 0x7c50 and then adding Shift selected
  from 0x7c57 onward, 11 bytes.
- **Heading signatures.** Decompiling `dcgettext` put `char * dcgettext(char *a0,
  …)` on its heading.
- **Graph hover.** Hovering `__fprintf_chk` in Graph at 100% previewed its stub.
- **Filler code.** In the raw x86-64 benchmark, disassembling the nine `cc` bytes
  between `sub_0` and `sub_370` collapsed them to "Padding: int3 × 9 · 9 bytes".
- **Region headings.** The boundary of `.got` reads "REGION .got rw-
  0x7e68–0x8000 · 408 bytes". It has no band, just a 2 px rule and text in the
  theme's info colour, so it is distinct from function headings' grey band and
  from the selection fill.
- **Pointer links.** A pointer row's value and `→ destination` are links like
  operands. Double-click (as in IDA and Binary Ninja) or Ctrl+click follows them;
  on `/usr/bin/true` a double-click on 0x7e88's `→ loc_3040` jumped to 0x3040.
- **Zoom anchoring.** Linear zoom keeps one row fixed: the cursor row when visible,
  else the top row (keys), or the row under the pointer (Ctrl+wheel, which
  previously scrolled instead of zooming). The cursor row's top stayed at
  y=392 through four steps in and out. Arithmetic is in f64 rows.
- **Collapsible arrays.** A u8[48] array defined with `*` collapsed to
  "dat_7c50: u8[48] {…}" from the context menu, and expanded again with Right.
- **Section ends.** Functions and headed runs now close with a bottom border, and
  run headings pin like function headings. They are now opaque: the first pinned
  run heading let rows show through. Checked inside the `.dynamic` run
  (0x7c48–0x7e68) on `/usr/bin/true`.

- **User types (2026-11-27).** Types window checked in fakeland on a `-O1`
  fixture (`target/debug/kirin`; `target/ui/types-window/`, `types-decompile/`,
  `types-adopt/`). After adding a field with Enter, the selection clears so a
  second Enter adds rather than overwriting the field just added. A C size
  comment (`// 0x18 bytes`) is a minimum, not a reason to reject a field past it.
  Typed data labels take the symbol (`config`), not `dat_402000`. Retype used
  `param_1` and Kuna rejected it; it now uses the printed `a0`. A field renamed
  in the Types window did not reach the decompiler until reopening, because the
  directives read the composed program's table; they now read the project's,
  and `a0->kind` appeared at once. The suggestions menu named users by
  inventory name (`param_1`); it now uses the printed name. Adopting
  `struct_0` from `score` gave `score_rec0 *a0` and removed the suggestion.
  Import C previewed "3 types: Point, Line, Mode" while typing and imported
  them as one undoable step.

- **Types window, second pass (2026-11-27).** The window was crowded: a
  labelled header with a Save button, a toolbar, a rounded layout bar whose
  segments overflowed its corners, a four-input form under the table and
  icon-only duplicate/delete buttons. Now (`types_ui/`): one header row (kind,
  name, size, enum Flags, a segmented Layout/C `TabBar` and a More menu with
  Copy as C, Duplicate, Pack and Delete), a borderless description that saves
  on Enter or blur, a canvas-painted bar like the memory map (square, blank
  gaps, outlined selection, hover readout), and a spreadsheet table: arrows
  and Tab move a cell cursor, typing/Enter/F2/double-click edits, Enter saves
  and moves down (back to the column the row was started in after Tab), Escape
  cancels, Delete removes, Alt+arrows move a field. A blank last row adds a
  field or member, and typing into undefined bytes makes a field there. Edits
  typed while a save lands queue behind it. Sidebar rows and table rows have
  context menus, and the Explorer **Types** header offers New
  structure/union/enumeration/typedef. A comment written above a type in the C
  view was dropped by the parser; it is now the type's description. A new
  structure was size 0 and failed validation with no visible error; it starts
  at 1 byte, and errors show even with no type selected. Checked in fakeland
  with `target/debug/kirin`, light at 1280×800 and Default Dark at 820×560
  (`target/ui/types-pass2i/`).
- **Type table multiselect (2026-11-27).** Shift+click and Shift+↑/↓ select a
  range from an anchor, Ctrl+click toggles a row, Ctrl+A selects every field or
  member. Delete, the row menu (Copy N fields as C, Delete N fields) and Ctrl+C
  act on the selection; the bar outlines each selected field and reads
  "3 fields selected · 0x8–0x16". Editing a cell or moving a field drops back
  to one row, since saves can renumber rows. Escape clears a multiple selection
  before it closes the window (the window's Escape binding fires before the
  grid's key handler, so the order lives in `CloseTypes`). Checked in fakeland
  with `target/debug/kirin`; fakeland cannot hold modifiers during a click, so
  Shift/Ctrl+click share the keyboard path's code but were not driven there.
- **Type-name completion (2026-11-27).** Typing a type meant guessing what the
  parser accepts. Every type entry now completes (`type_complete.rs` over
  `kirin_application::types::complete`): Type cells, a typedef's target,
  Retype and Edit signature. The list shows the project's types and the
  built-in names with kind and size, ranked by exact, prefix, word-start
  (`kind` finds `node_kind`) and substring match; after `struct`/`union`/
  `enum` it offers only that kind, and it stays quiet where a name rather than
  a type goes (`u32 count`, `Node *n`, a prototype's function name). ↑↓ choose;
  Tab or Enter insert, and pass through when the word already is the choice,
  so a second Enter saves and Tab moves on; Esc hides the list before it
  cancels or closes; clicking an item inserts it without ending the edit. The
  popup uses the kit's popup priority, since a lower one drew under dialogs.
  Retype and Edit signature also read the composed program's type table, which
  lags project edits; they now read the project's. The type description is a
  normal text box with a `//` prefix. Checked in fakeland with
  `target/debug/kirin` (`target/ui/types-complete/`, `types-pass2i/c*.png`).
- **Truncating a record (2026-11-27).** Lowering a struct's or union's size
  below its fields used to fail validation. Now it asks first, Ghidra-style:
  "Truncate Node to 0x10 bytes?" names the fields that no longer fit (a field
  straddling the new end counts) and removes them as one undoable edit; Cancel
  or Escape restores the stored size. Header blurs while the dialog is open are
  ignored so it cannot stack. Checked in fakeland (`types-pass2i/t*.png`).
- **Ctrl+S applies the C view (2026-11-27).** In the Types window's C tab,
  Ctrl+S does what Apply does (`ApplyCode`, bound in the `TypesCode` context,
  so it only acts there and only when the text changed). Apply's tooltip names
  the shortcut. Checked in fakeland (`types-pass2i/s*.png`).
- **Decompiler zoom (2026-11-27).** Ctrl+= / Ctrl+− / Ctrl+0 and Ctrl+wheel
  scale the decompiler's code and gutter (0.6–3×), like the listing. The factor
  belongs to the panel and is saved with the layout. Keyboard zoom checked in
  fakeland (`types-complete/z*.png`); Ctrl+wheel follows the listing's
  capture-phase handler but fakeland cannot hold Ctrl during a wheel event.
- **Declarations are draft regions (2026-11-27).** Retyping and signatures no
  longer need dialogs. The prototype and each lone local declaration are
  editable regions (`decompile::declarations`): typing in `long v1` edits type
  and name together, and typing in the prototype edits return type, name and
  parameters together. A commit is one transaction
  (`Knowledge::edit_declaration`, composed from the existing change builders),
  so one undo takes all of it back; the listing's heading prototype now
  updates after every decompiler edit (it was stale after renames). Checked in
  fakeland (`types-complete/d*.png`): `long v1` → `u64 total` renamed every use;
  `long walk(unsigned int *a0)` → `u64 sum_list(unsigned int *list)` renamed the
  function in Explorer, listing and call site; Ctrl+Z / Ctrl+Shift+Z took the
  prototype edit back and forth in one step; `Nod total` kept the draft with
  "Unknown type Nod". Live test `prototype_drafts_save_and_undo_as_one_change`.
  Retype… and Edit signature… remain in the identifier menu.
- **Forms are windows; type lists are mouse-friendly (2026-11-27).** Retype,
  Edit signature, Define data's type, Edit function, name/comment annotations,
  field rename/comment, the Bytes inspector and Keyboard shortcuts open as
  small dialog windows (`dialog_window::open`: title bar to drag, close button,
  Escape, footer buttons, no close while saving, one window per form key, opened
  after the current update so a form never reads an entity mid-update; that
  last point fixed a panic opening Bytes from the listing). Confirmation
  alerts, Go to, panel moves and the raw-import wizard stay modal. Type-name
  completion is now the kit's input list (`type_complete::TypeList`): it
  scrolls, follows the pointer, inserts on click, and Enter submits when no row
  is chosen. Define data offers the data vocabulary (u8…u64, i8…i64, f32, f64,
  ptr, string, utf16 and project types; `complete::Vocabulary::Data`) and
  checks against the project's current types, not the composed snapshot's.
  Bytes' "Go to selection" now leaves the inspector open. Checked in fakeland
  with `target/debug/kirin` (`target/ui/dialog-windows/11–29.png`); fakeland
  maximizes windows, so sizes were checked by floating them.
- **Type completion in decompiler drafts (2026-11-27).** Typing a type in a
  declaration draft (the prototype or `long v1`) opens the editor's completion
  menu with built-in and project types (`decompiler_panel/type_completion.rs`,
  a `CompletionProvider` reading a scope the panel keeps current, never the
  panel itself). Enter and Escape go to the menu while it is open, so the
  first Enter inserts and the next commits. Checked: `long v1` → `u` → u64 →
  Enter → Enter saved `unsigned long v1` (`dialog-windows/18–20.png`).
- **Clickable, highlighted hover previews (2026-11-27).** The listing's hover
  card (Xrefs counts, operand targets, graph targets) shows lines with
  assembly highlighting and a muted address column (`assembly::Kind::Address`);
  reference lines show the place, the referring instruction and the kind. Each
  line navigates on click. Leaving the source gives 300 ms to reach the card;
  inside it the card stays, and leaving it closes it. Checked: Xrefs (2) →
  moved into the card → clicked `walk+0x3a` → listing at 0x40103a
  (`dialog-windows/3–9.png`).
- **Sidebar collapse buttons stay reachable (2026-11-27).** A sidebar's
  collapse button exists only while that sidebar does, and closing its last
  panel removes it (`dock_skin.rs`). View → Open Decompiler then put the new
  decompiler in the centre, so after closing the right sidebar's panels nothing
  brought it, or its button, back. Open Explorer / Context / Decompiler now go
  through `Workspace::open_in_sidebar`: the panel returns to its home sidebar
  (Decompiler and Context right, Explorer left), a recreated sidebar gets its
  default width (240/400 instead of the kit's 200), and a collapsed one opens.
  `panel_movement` also cleared the wrong side's auto-collapse flag; both now
  use `layout::auto_slot`. Checked in fakeland with `target/debug/kirin`
  (`target/ui/sidebar-toggle/`).
- **Structure fields renamable from the decompiler (2026-11-27).** Typing over
  `a0->val` drafts a rename of the field (`Renaming field Node.val`); Enter saves
  it as one project step ("Rename field val to value") and re-decompiles. The
  owner is resolved from the base's declared or cast type through `->`, `.`,
  `*`, `&` and subscripts (`decompile::members`), handling the engine's bare
  typedef spelling (`Node *a0`); otherwise a name only one user type declares.
  Duplicate and non-C names are refused in the draft. The context menu's
  Rename identifier covers member names too. Live test
  `prototype_drafts_save_and_undo_as_one_change` covers resolution, refusal,
  saving and undo; checked in fakeland with `target/debug/kirin`
  (`target/ui/member-rename/`).
- **Decompiler Ctrl+click never fails silently (2026-11-27).** Links came only
  from native evidence captured when the function was decompiled; a callee or
  global analysis found later, which Explorer already listed, stayed
  unclickable until the function was decompiled again. `decompile::lookup`
  now resolves every unlinked identifier and integer literal by the names
  Explorer shows (user names, functions, data labels, generated
  `dat_`/`sub_`/`fun_`/`loc_`/`s_` labels). Mapped targets join the link list
  (hand cursor, navigation). Others explain on Ctrl+click with an Info toast:
  "dat_12345678 is at 0x12345678, which is not in any mapped memory region.",
  "No function or data in this program is named strlen.", or several places
  with the name. Recomputed whenever the program revision or annotations
  change. Checked in fakeland with `target/debug/kirin`
  (`target/ui/ctrl-click/`; Ctrl held via a scenario, evdev 29).
- **Stale analysis caches no longer outlive analysis fixes (2026-11-27).**
  Decompiling `sub_38061b2` in the thumbv7a vexide `basic.bin` raw import
  failed with "Unable to load 512 bytes at r0x038098ee". The function lay in
  the string table: an earlier analysis had crawled ~50 Thumb "functions"
  over `.rodata`, and the cache, checked only against the Kuna version, kept
  them through every later fix (current analysis of the same project makes
  none). Caches now carry `open::ANALYSIS_VERSION` and are rebuilt on mismatch;
  old ones read as 0. Engine failures that run out of mapped memory now say
  so ("The code at 0x38061b2 (decoded as Thumb) leads to 0x38098ee, outside
  mapped memory, so it probably is not a function…") with Kuna's line kept
  below. Reproduced and verified in fakeland with copies of the user's project
  and cache (`target/ui/vexide-repro/`, `target/debug/kirin`).
- **Customizable keyboard shortcuts (2026-11-27).** Command keys came from
  three hard-coded tables (desktop `commands.rs`, `main.rs`, display strings in
  `builtins()`) plus literals on the welcome screen. Now
  `keybindings::DEFAULTS` is the only table; user overrides persist in
  `$XDG_CONFIG_HOME/kirin/keybindings.json` and the keymap's command bindings are
  rebuilt on change (kit and panel keys kept). Help → Keyboard shortcuts became
  an editor: search, record (keystroke interceptor, so Ctrl+Q being recorded
  does not quit), remove, per-command reset, Reset all, conflict notes. Checked
  in fakeland with `target/debug/kirin` (`target/ui/keybindings/`): Ctrl+O moved
  to Types left Import binary unbound (File menu, welcome card) and showed under
  View → Types; it survived a restart; G still opens Go to in a program view;
  Escape cancels recording without closing the window. Fixed panel keys
  (cursor motion, zoom, copy) are not editable yet.
- **Zoom jumped under fractional display scaling (2026-11-28).** GPUI snaps
  explicit sizes to whole *device* pixels (half toward zero), but listing row
  heights were rounded to whole logical pixels, so at 125% a 120% zoom asked
  for 29px and got 28.8px rows. Every pixel↔row conversion (Ctrl+wheel anchor,
  snapshots, paging, drag selection, minimap, arrows) drifted 0.2px per row,
  thousands of pixels deep in a listing. `linear_row_height_for_scale` now
  rounds in device pixels using the window's scale factor (tracked per render,
  keeping the top row when it changes); a test replays GPUI's snapping across
  100–225% scales and every zoom. Ctrl+wheel also keeps the column under the
  pointer (previously the left edge), and row padding, column gaps and the
  Xrefs label (a fixed-size kit button before) now scale with the zoom.
  Verified in fakeland at output scale 1.25 with `target/debug/kirin`
  (`target/ui/zoom-fractional*/`), deep in `/usr/bin/bash`. Background decoding
  that inserts rows above the view still shifts it by the inserted height;
  that is separate from zoom.
- **Graph rows, drag selection and text drags (2026-11-28).** Graph rows
  overflowed their block and shifted while zooming: each row requested
  `24 × zoom` and was snapped to device pixels on its own, so rows stopped
  summing to the block height, and the 1px border took space the layout's
  block heights never included. Blocks and rows are now placed absolutely on
  device pixels from the same projected layout coordinates (`graph_view::at`,
  `snap_to_device`), so rows tile the block at any zoom and display scale, and
  the border is an overlay. Dragging over instruction rows now selects them as
  in the linear listing (3px threshold), limited to the block where the drag
  began: an address range into another block would select every block laid
  out between them. Text drags inside one instruction did not repaint until
  release: `SelectionText` kept its selection-change repaint subscription only
  for one frame. It now lives with the run, which also fixes the same latent
  bug in the linear listing (masked there by the row drag's repaints).
  Verified in fakeland at output scale 1.25 with `target/debug/kirin`
  (`target/ui/graph-fixes/`), including a screenshot taken mid-drag.
- **Upstream issue: title-bar control hover ignored the window corner
  (2026-11-28; fixed upstream in GPUI Kit 0.12, adopted 2026-12-01).** In the main window, GPUI Kit's window controls
  (`gpui-component` 0.11.0 `title_bar.rs`, private `ControlIcon`) paint a
  square hover background (`danger` for close, `secondary_hover` otherwise)
  flush against the title bar, which only rounds itself (`rounded_tr`). The
  outermost control therefore spills past the rounded window corner. GPUI clips
  to rectangles and the kit exposes no hook, so a fix needs a kit change (the
  outermost control taking `window_corner_radii`) or Kirin-drawn controls; the
  user chose to leave it for now. Kirin's dialog and preferences windows are
  unaffected: their close buttons are inset ghost buttons.
  `gpui-component` 0.12.0 rounds each control group's outermost button with
  the window corner (`control_corner_radii`). Not yet seen on a desktop with
  rounded windows: fakeland draws none.
- **Touchpad pinch zoom (2026-11-28).** The linear listing, the graph and the
  decompiler zoom with a touchpad pinch (GPUI `PinchEvent`: Wayland pointer
  gestures, XInput 2.4, macOS, Windows), about the pinch centre like
  Ctrl+wheel. GPUI's `delta` is the change in the gesture's absolute scale, not
  a ratio; `pinch::Pinch` turns it into per-event factors so a pinch to twice
  the size zooms by exactly 2, and a cancelled gesture restores the zoom.
  Verified with fakeland's synthetic pinch gestures (`target/ui/pinch/`,
  `target/debug/kirin`); not tested on a physical touchpad.
- **Theme tab colours (2026-11-28).** Ten of the thirteen starter themes
  painted the active panel tab with a raised surface colour (often the same as
  inactive tabs), so it did not join its panel. Every starter now sets
  `tab.active.background` to `background` and `tab.background` to
  `tab_bar.background`, as the Ayu themes already did; a test in
  `themes_ui.rs` enforces it. Checked in fakeland with Catppuccin Mocha and
  Solarized Light (`target/ui/theme-tabs/`, `target/debug/kirin`).
- **Region navigation shows the region heading (2026-11-28).** Clicking a
  memory region in Explorer scrolled to its first byte row, one row below the
  `Row::Region` heading, because headings are not byte positions
  (`row_for_address` skips them). `reveal_top` now starts at the region's
  heading (`Listing::region_heading`) whenever the target is a region's first
  address, from Explorer or any other navigation; the cursor stays on the
  byte. Verified in fakeland (`target/ui/region-reveal/`, `target/debug/kirin`).
- **Explorer groups animate (2026-11-28).** Expanding or collapsing an
  Explorer group (header click or the expand/collapse-all menu) eases its
  flex grow factor between 0 and 1 over 160 ms (`GROUP_MOTION`); neighbouring
  open groups give up or take back the space at the same time. A closing
  group keeps rendering its list until the motion ends. Frames requested only
  while a group moves. Checked in fakeland with the duration temporarily
  raised to 2 s (`target/ui/explorer-motion/`, `target/debug/kirin`).
- **Go to merged into the finder (2026-11-28).** G opened a modal Go to
  dialog with exact-name and offset resolution; Ctrl+P a fuzzy finder that
  also took hex addresses. They are one finder now: `kirin.goto` is retired,
  G is a second default key of `kirin.find` (saved Go to key overrides move
  to it on load), and `goto_ui.rs` is gone. The finder resolves the query as
  a Go to expression on every keystroke (`commands::go_to`), so Enter jumps
  without waiting for the 100 ms search. An address with `0x`, an offset or an
  exact name leads the list (an exact name shows as its search result once
  found); a bare hex number such as `ab` follows the fuzzy matches, since it
  may be the start of a name. A query starting with `+`/`-` that fails shows
  the resolver's error. Verified in fakeland (`target/ui/goto-merge/`,
  `target/debug/kirin`): `main+4` with immediate Enter, `+20` from the cursor,
  `ab` ordering, `+zz` error.
- **Offset chains in Go to (2026-11-28).** `goto::resolve` applies any number
  of `+hex`/`-hex` offsets left to right after an address or symbol
  (`0x50+0x10`, `main+10-4`, `+10+10`); it used to split only the last
  operator, so `0x50+0x10+4` failed. The finder no longer shows search's
  plain-hex warning when the resolver succeeds, shows the resolver's error for
  a failing `0x…` expression, and labels arithmetic results with the typed
  expression. Verified in fakeland (`target/ui/goto-offsets/`).
- **Decompiler zoom anchors at the pointer (2026-11-28).** Ctrl+wheel and
  pinch in the decompiler keep the code under the pointer still, like the
  program view; keyboard zoom keeps the top-left. `zoom_by` rescales the
  editor's scroll offset about the anchor, measured from the editor's own
  bounds (`text_bounds`). Horizontally the gutter does not scroll and part
  of it (the fold column) has a fixed width, and `text_bounds` moves with the
  horizontal scroll, so proportional scaling veered right when zooming in.
  The column under the pointer is kept in text sizes from the first column,
  measured with `range_to_bounds` (`text_left`), and the scroll is set so that
  column lands under the pointer; after the next layout `correct_zoom_anchor`
  measures again and removes the gutter's growth. Vertically the content does
  not scale with the font either: GPUI rounds the editor's line height,
  round(1.5 × text size) (gpui-component's private `EDITOR_LINE_HEIGHT`,
  mirrored here), so rows scale by the ratio of the rounded heights, falling
  back to the zoom ratio if the laid-out height ever disagrees. Several wheel
  events arrive per frame while the editor still reports its old offset, so
  the requested offset (`zoom_scroll`) is carried until the next render.
  Verified in fakeland on `main` scrolled to line 80 (`target/ui/decompiler-zoom/`).
- **Byte inspector removed (2026-11-28).** At the user's request, until it is
  reworked: `bytes_ui.rs` and `bytes_ui/menu.rs`, the `kirin.inspect-bytes`
  command and its Ctrl+H default, the View menu entry, the Inspect bytes items
  in the listing and location context menus, and the Memory regions window's
  Inspect bytes button (`region_editor::Options::inspect`,
  `RegionEvent::Inspect`). A saved override for the command is dropped on load.
  A copy of the removed sources is in the session scratchpad
  (`removed-bytes-ui/`); git history also has them. Older plan and review
  entries that describe the inspector are historical.
- **Explorer renamed Inventory; nested Symbols (2026-11-28).** The panel,
  command (`kirin.inventory`; old overrides of `kirin.explorer` migrate) and
  saved role (`inventory`; `explorer` still restores) are renamed. Symbols
  nests Imports, Exports, Functions and Data; symbol rows have coloured icons
  (function, import, export, data, string) coloured from the theme's base
  palette (blue, magenta, yellow, cyan, green), which stays distinct in every
  theme; syntax colours did not (keyword and function are both blue in the
  default light theme). Imports and exports are a design
  mockup derived from function names (`mockup_symbols`). Group animation was
  rebuilt: flex-grow factors barely moved Symbols' share (about four open lists
  against one), squashed subgroups so rows overlapped, and lists toggled their
  measured scrollbar gutter mid-animation (rows jumped 12 px). Heights are now
  computed (`companion_panel/layout.rs`, tested): lists share equally up to
  their rows, an animating group interpolates linearly between its before and
  after layouts with its content laid out open and clipped, and the gutter is
  decided from the layout. The shared height is measured each frame, so a
  window resize is followed one frame late. Verified with a 10× slowed
  animation in fakeland (`target/ui/explorer-nesting/anim2/`).
- **Symbols as one list (2026-11-28).** At the user's request the subgroups
  share one scroller instead of one list each, so Symbols takes a single
  share of the height and small subgroups do not sit in their own scroll
  areas. Subgroup headers are list rows; the current one is pinned at the top
  and pushed up by the next (`SubgroupSticky`). Collapsing from the pinned
  header scrolls the subgroup's header back to the top. Captures:
  `target/ui/explorer-nesting/single/`.
- **Real imports and exports (2026-11-28).** `kirin_domain::linkage::Linkage`
  on `Program` (analysis version 2) holds imports (name, library, kind, the
  slot the loader fills) and exports (name, address, kind), read with
  `object`: ELF from dynamic symbols, symbol versioning and dynamic
  relocations; PE from the import descriptors and IAT; Mach-O names and
  libraries without slots. An import is shown at its stub (the function Kuna
  names after it) or else its slot, and stubs, slots and exported addresses
  carry their mark among Functions and Data. Libraries are shown short
  (`libc`, `KERNEL32`), full in the tooltip; the trailing column truncates at
  45% of the row. Opening a PE with an uninitialized section crashed
  (`image.rs` subtracted pointers of an empty slice); fixed. Captures:
  `target/ui/imports/`. Known gaps: PE delay-load imports are not read;
  Mach-O imports have no slot, so only those Kuna names a stub for appear.
- **Imports in the code views (2026-11-28).** Ctrl+click in the decompiler
  follows every listed import (to its stub, else its slot, even where the
  engine also named the slot) and export names. Import stubs say "imported
  from …" in listing headings and hover titles, the Context details show a
  Linkage row with the Inventory's icon, and pseudocode calls and uses of
  imports are coloured like the import icon. Captures:
  `target/ui/imports-code/`.
- **Strings window (2026-11-28).** View → Strings… (Shift+F12) opens a
  nonmodal table of every string data item of the program view: address,
  name, region, length, xref count and text, filterable by all words and
  sortable by any column. Selecting a row navigates the view; the table
  follows reanalysis and knowledge edits, keeping its sort, filter and
  selected string. Unreferenced counts are muted. Captures:
  `target/ui/strings/`.
- **Import follow-ups (2026-11-28).** Import slots are each their own pointer
  named `__imp_<name>` (analysis version 3); PE delay-load imports are read
  (checked on a Wine DLL: 215 imports including NInput.dll and
  `ext-ms-win-*`); listing operands that name an import's stub or slot use
  the import colour. The graph view's operands are not coloured yet.
  Captures: `target/ui/imports-follow/`.
- **Manual classifications no longer block decoding (2026-11-28).** Any
  manual range overlapping a function made background decoding skip the
  whole function: an 11-byte Disassemble inside wine64's `main` left all
  1.5 KiB unclassified (and its heading missing) while the status bar said
  analysis was complete and the decompiler, which decodes bytes itself,
  still showed pseudocode. Now only a manually non-code function start
  skips it. The decompiler warns "Includes N bytes marked unclassified…"
  when a function contains undefined bytes, and shows "Marked unclassified"
  with the Disassemble shortcut when the selection is undefined. Limit:
  undefined ranges are not flow walls. Captures: `target/ui/wine-fix/`.

## Explicit project files (2026-11-28)

Projects were hidden, per-binary and autosaved. They are now documents:
Import binary creates an untitled project, Open project opens a `.kirin`
file, and Save / Save As / Close project / Quit ask before losing changes.
Edits still land at once in a private working copy (crash safety, durable
undo). Project files embed their binaries, so they open after the original
moves. See `agents/docs/project-management-plan.md`. Open: crash recovery of
leftover working copies.

## Decompiler language per function (2026-11-28)

Kuna prints a whole image in one language; `adb` (C++ with a Rust component)
came out entirely as Rust. The decompiler toolbar's language menu replaces
the Instructions dropdown (the program view already follows the decompiler
selection) and stores a per-function, undoable choice. Rust prototypes in
listing headings no longer show the `#[allow(…)]` line. Verified in fakeland
with `target/debug/kirin` on `/usr/bin/append2simg`: Automatic → Rust →
Ctrl+Z back to C (`target/ui/lang/`).

## Analysis options and library signatures (2026-11-29)

The Analysis options dialog was rebuilt to match Preferences: titled groups
of setting rows with switches, a select for discovery lanes (a Count row
appears for Custom), concise descriptions, and a grammatical folder summary
("1 FLIRT signature and 1 Function ID database in ~/.local/share/kirin/signatures").
Not now and Analyze sit in the kit dialog's footer, so they stay visible
while the options scroll in short windows (checked at 1200×620). The
footer's "use for later imports" and "ask after every import" checkboxes
were removed: choices are always remembered and asking is a preference.
Signature folders are no longer configurable; Preferences shows an **Open
signatures folder** button like the themes folder, and the dialog's row
counts the folder again when Kirin regains focus.

Library matches are now visible: a `square-library` icon in the Inventory,
"matched by FILE" in the heading, hover title and row tooltip, and a Context
**Library** row. The fork's `identify` answer reports each name's file and
FLIRT library name (Kuna 1.1007-kirin.5; `ANALYSIS_VERSION` 21).

Verified in fakeland with `target/debug/kirin` and the bundled engine on a
stripped Rust sample with one `.sig` and one `.fid`: dialog states (Automatic,
Custom, short window), Analyze from the footer, the Preferences page, and a
matched `core::fmt` function in the Inventory and Context
(temporary captures, not kept under `target/ui/`).

## Menu applicability (2026-11-29)

Cancel analysis moved from File to Analysis, beside Analyze program… (it
still also cancels an import in progress). Commands that cannot apply to
the active program are left out of the menu bar and palette instead of
shown disabled (`Workspace::command_applies`): Disassemble as ARM/Thumb
appear only for ARM raw images. Disabled items remain for commands that
apply but are unavailable now.


## Menus and keys (2026-12-01)

An audit of every menu found context menus full of greyed-out items that
could never apply where they opened, one action under several names, and
important actions reachable from one place only. Changes:

- **Only what applies.** The decompiler's menu shows Rename, Change type,
  structure from uses, Split, Display as and Force field only on tokens they
  concern; the listing's hides Follow target without a target, Go to
  function start at the start, Undefine on undefined bytes, Restore
  automatic analysis without a manual classification, references when
  there are none, and Copy bytes or text when there is nothing to copy.
  Back and Forward left the listing's menu (Alt+arrows, toolbar).
- **One name each.** Change type… (Y; Binary Ninja's word) replaces Set
  type and Retype; Override call signature… replaces Override call type
  (stored as `annotation.call-signature.`); D is Define integer, which is
  what it does; menubar labels take the ellipsis when they open a form;
  View lists Inventory, Context and Decompiler without "Open".
- **Reachable.** Edit signature… is a command (Analysis menu, listing
  Function ▸, Inventory function rows) as well as the decompiler's; on a
  call it edits the callee. Function commands are one group in Analysis.
  Inventory function rows offer Edit function… and Delete function, data
  rows Change type…. The decompiler's menu goes to (and shows references
  to) what a Ctrl+click follows. Tab and F5 show and focus the decompiler;
  Space switches Linear and Graph (View ▸ Graph view, checked).
- **Keys shown.** Listing items that are commands carry their command, so
  Enter, Alt+Home, X, P and F5 show beside them.
- **Destructive.** Delete function and Delete type are red (`.danger()`,
  new in GPUI Kit 0.12). The menubar and the decompiler's native menu
  cannot be styled so.

Verified in fakeland with `target/debug/kirin` (Rust 1.100.1) on the small
C sample: each menu by token and row kind, the menubar, Space and Tab
(`target/ui/menu-audit2/`).
