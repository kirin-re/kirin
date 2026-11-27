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

View → Memory blocks opens an image-bound separate window with a virtualized block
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
