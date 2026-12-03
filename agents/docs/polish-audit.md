# Polish audit

2026-11-27. Scope: make existing behavior clearer, faster and easier to maintain
before expanding features. This is an active audit, not a completed quality gate.

## Indexed instruction coverage (2026-12-03)

Checking whether instructions tile a range walked every instruction in it.
`Instructions` now records positions where consecutive instructions do not
touch. Coverage checks binary-search both address boundaries and the next break;
they still require exact start/end boundaries and reject gaps and overlaps.
This serves both retry eligibility and background decoding's completeness checks.
Functions with many blocks or seeds still walk those lists.

The lazily built break vector is shared by cloned snapshots, invalidated on
mutable access and excluded from serialization. `ProgramView` prepares it before
publication, so UI coverage checks do not build it. A contiguous inventory has
no break entries; a sparse one uses one usize per discontinuity. The regression
compares every pair of test boundaries with the old scan, including gaps,
overlaps, zero-length instructions, empty/reversed ranges and saturated ends
near `u64::MAX`. It also checks clone isolation, mutation invalidation and the
unchanged serialized instruction format. No GUI timing claim is made here.
Workspace tests: 426 passed, 49 ignored; formatting, diff whitespace checks,
warnings-denied workspace Clippy and release build passed.

## Retry-decoding menu checks (2026-12-03)

The retry menu check reparsed every classification and checked instruction
coverage twice. It now checks whether the function was attempted before checking
coverage, then reads the scheduler's prepared classifications. Their exact
baseline and annotation allocation guards reject stale results. If preparation
is pending, Retry is unavailable until a menu is opened with current inputs;
execution rechecks eligibility as before. Preparation is driven by the existing
per-image scheduler worker, not by opening the menu. The remaining coverage
check and classification-range scan are still proportional to their input sizes.

Existing automatic-target and prepared-input tests pass, including manual ranges
and reopened snapshots with equal revision numbers. Workspace tests: 425 passed,
49 ignored; formatting, diff whitespace checks, warnings-denied workspace Clippy
and release build passed. No new GUI timing claim is made for this change.

## Function lookup through overlapping extents (2026-12-03)

The function index's prefix maximum could keep a backwards scan alive through
every short function inside a long outer function. It now stores maximum ends
in a complete binary tree and searches the rightmost eligible subtree, pruning
expired ranges. Lookups preserve latest-start ownership and last-in-list ties;
start navigation and exact-start lookup retain their existing ordering.
`ProgramView` prepares the index before publishing its snapshot, including when
listing construction would not otherwise exercise a function lookup. Mutable
access still invalidates the index, and clones retain their own valid index.

Tests cover scan equivalence on unsorted overlapping ranges, duplicate starts,
gaps, edits, and 100,000 short extents inside a function ending at `u64::MAX`.
A standalone optimized Rust benchmark measured 2,000 warm lookups after the
short extents at 95.173 ms with the prefix scan and 194.244 microseconds with
the tree. Index construction is excluded, and this is not a GUI frame timing.
Source and results: `target/benchmarks/function-index/`. Tree storage uses two
times the next power of two of the function count in u64 entries, versus one
entry per function previously; this trades memory for bounded lookup work.
Workspace tests: 425 passed, 49 ignored; formatting, diff whitespace checks,
warnings-denied workspace Clippy and release build passed.

## Branch lines crossing the viewport (2026-12-03)

After lane assignment, the listing now keeps one representative of each line
that crosses the entire viewport, grouped by lane, direction, conditional style
and active selection. Previously every visible row visited all those branches
before discarding identical Through segments. Endpoint arrows remain intact;
compaction preserves the first representative and original drawing order. Six
lanes need at most 48 representatives for full-viewport crossings. Branches with
an endpoint in the viewport remain additional work, and querying and assigning
all crossing branches still happen before compaction.

Viewport bounds include every visible row's byte extent. Expanded parent data
rows can extend beyond the last child shown, so the first and last row alone
were insufficient for safely removing duplicates. A regression compares the
renderer's ordered segments, styles and navigable endpoints with and without
compaction for 10,000 crossing branches, five cursor positions, ordinary rows
and headings. This is algorithmic verification, not a new GUI timing claim.
Workspace tests: 424 passed, 49 ignored; formatting, diff whitespace checks,
warnings-denied workspace Clippy and release build passed.

## Branch-arrow lane assignment (2026-12-03)

Assigning branches to gutter lanes checked every occupied span in each lane.
Disjoint branches all use the innermost lane, making assignment quadratic when
many appear in a viewport (including a collapsed row spanning many addresses).
Each lane now keeps its disjoint spans in an ordered map. The last span starting
at or before the incoming branch's end determines whether it overlaps, with
inclusive endpoints preserved. Overflow still shares the outermost lane.

A regression compares the complete assignments with the exhaustive algorithm
for mixed directions, duplicate/shared endpoints, overflow, zero lanes and
near-u64-max addresses. Another covers 100,000 disjoint branches. A standalone
optimized Rust benchmark using the production algorithm and its old exhaustive
equivalent measured 80,000 disjoint branches at 1.186 s versus 8.699 ms; 10,000
took 18.152 ms versus 1.405 ms. Both include input-vector cloning, sorting and
assignment, and compare their outputs. This is a synthetic algorithm benchmark,
not a GUI frame measurement. Source and results: `target/benchmarks/branch-lanes/`.
It does not bound the number of crossing arrows or per-row segment processing.

Workspace tests: 423 passed, 49 ignored. Formatting, diff whitespace checks,
warnings-denied workspace Clippy and the release build passed.

## Listing branch-arrow interval index (2026-12-03)

The listing cached branches per function, but a miss scanned all instructions
in that function on the GUI thread. Each viewport update then copied every
cached branch and filtered it. Branch collection now runs with the background
reference-index preparation. The immutable snapshot owns a sorted interval tree
of direct intra-function branches; viewport queries prune subtrees that cannot
cross the visible address range before lane assignment. It retires with the
reference index, so replacing a snapshot no longer clears a per-function GUI
cache. The old 256-function lookback limit is removed.

Function ownership uses sorted starts and prefix maximum ends, allowing an outer
function to own both ends of a jump even when an overlapping inner function does
not. Overlapping functions no longer duplicate the same arrow. Tests compare
100,000 indexed short branches plus long/backward branches against exhaustive
queries, including near-u64-max addresses, and compare collection against the
per-function rules. This still returns every crossing branch: pathological
numbers of crossings and per-row lane/segment processing remain unbounded.
The additional whole-program index consumes memory and background preparation
time. Two smooth-scroll samples during active dockerd analysis measured 58.80
and 58.59 fps, with a maximum presentation interval of 33.33 ms in each.
These used `target/release/kirin`, the fixed warm cache, Kuna 1.1011-kirin.15,
fakeland at 1400×900 and a 12 GiB address-space cap. Artifacts are under
`target/ui/listing-arrow-index/`. These short samples do not establish that
intermittent long stalls are eliminated or measure index preparation overhead.
The process was no longer running at the follow-up inspection; a clean close
was not verified. Workspace tests: 421 passed, 49 ignored; warnings-denied
workspace Clippy and the release build passed.

## Editor selection checks use shared snapshots (2026-12-02)

The decompiler's editor observer constructed the expected whole document and
materialized the toolkit Rope as a second string on every notification, including
selection, scrolling and decoration changes. It now compares the current Rope
with the last accepted shared snapshot in constant time. Accepted input and all
programmatic text replacements record that snapshot; a pending unvalidated edit
does not drive program selection. Old snapshot roots are retired off-thread so
the last buffer release is not moved onto the GUI thread. Actual input validation
still reads the document, but no longer makes a second string copy via `value()`.

The desktop declares a direct dependency on the toolkit's already-resolved
Ropey 2.0.0-beta.1 to use `extra::esoterica::ropes_are_instances`. The helper
guarantees matching unmodified clones and rejects different content; no behavior
is inferred for separately allocated identical text. A regression checks clones,
a same-byte-length Unicode edit, acceptance and restoration.

Release GUI check (`target/release/kirin`, isolated warm cache, Kuna
1.1011-kirin.15, fakeland 1400×900 and 12 GiB address-space cap) used the
`graph-large/block` fixture. Typing a local rename kept draft highlighting;
Cancel restored `v1`; typing into the protected `return` keyword was rejected
and restored the original text. A fresh session confirmed that selecting the
constant in `return v1 + 20000` navigated the listing to its mapped `0x40fa5d`.
The earlier compositor session ended on a signal before the final navigation
check, so it is not counted as a clean close. Artifacts: `target/ui/editor-snapshot/`.
Workspace tests: 419 passed, 49 ignored; formatting, warnings-denied workspace
Clippy and release build passed. This does not bound text replacement or actual
input validation.

## Stable decompiler decoration collections (2026-12-02)

The decompiler rebuilt every semantic decoration on every render and called
`TextDecorationCollection::set`. In the pinned toolkit, `set` normalizes the
whole vector, replaces its indexed entries, advances a revision and notifies
the editor even if the values are unchanged. The panel now keeps semantic
styles in a separate collection, rebuilding only after a document/draft change
or a change to the four relevant theme styles. Selection, hover and edit
highlights use a second collection updated only when its values differ. The
interaction collection is created first because the toolkit gives that one
precedence, preserving hover colors over semantic colors.

Invalidation covers new/empty results, input events, rejected edits, draft
undo/redo, comment insertion, cancellation and saved edits. Tests cover unchanged
keys, theme changes, draft lengths/kinds and explicit document invalidation.
Release desktop check (`target/release/kirin`, isolated warm cache, Kuna
1.1011-kirin.15, fakeland 1400×900, 12 GiB address-space cap) used the
20,001-instruction `graph-large/block` fixture. Renaming `v1` to `counter`
retained draft underlines and other-occurrence highlights; undo restored `v1`,
redo and Save produced `counter` in both declaration and use with semantic
colors retained. An idle five-second trace after saving contained ten frames
at 500 ms intervals, consistent with caret blinking; its reported client time
includes idle wait and is not a frame-work benchmark. No before/after timing
claim is made. Artifacts: `target/ui/decompiler-decorations/`.

Workspace tests: 418 passed, 49 ignored; formatting, workspace Clippy with
warnings denied and release build passed. The editor observer still materializes
and compares full document text on notifications, and replacing a very large
editor document remains unbounded GUI work.

## Decompiler semantic styles prepared off-thread (2026-12-02)

Publishing a decompile or edit result built a set of every function start on
the GUI thread, then called linkage lookup for each reference; linkage lookup
scans imports and exports. Both result workers now prepare semantic spans
before publication. Styling uses the function extent index for function/label
classification and two import sets (addresses and names) built once per result,
so export inventories are not scanned for a question about import colors.
The GUI receives the completed spans with the result, under the existing
publication guards. Styles follow the request's immutable program snapshot.

The regression test covers import slots, explicit stubs, synthetic external
addresses, name-matched stubs, ordinary functions, interior code labels,
non-code variables, declarations, locals and absent program context. Import
color retains precedence over function color. Editor text replacement and
decoration installation still run on the GUI thread; this change does not
claim those operations are bounded for arbitrarily large decompiler output.
Verification: 417 workspace tests passed, 49 ignored; formatting, warnings-denied
workspace Clippy and release build passed. No new GUI timing is claimed. Logs:
`target/ui/decompiler-styles/`.

## Prepared block ownership and address width (2026-12-02)

`Graph::node_at` scanned every block to find the selected instruction on each
render and camera update. Layout now resolves block extents into nonoverlapping
ownership spans on the worker, then looks them up by binary search. The sweep
retains the first block in original layout order for overlaps, matching the old
scan; unsorted blocks, duplicate starts, gaps, empty/reversed extents and
near-u64-max addresses are covered by comparisons with the original lookup.
A 100,000-range nested case resolves to one span. This keeps overlap handling
out of the render path rather than merely indexing starts and scanning backward.

Graph address digits are prepared with layout. The shared program-panel render
path also scanned all memory regions to choose an address-column width; it now
reads `ProgramView::address_digits`, calculated when the immutable snapshot is
built. There is no formatting or address-range policy change. No additional GUI
frame-rate improvement is claimed for these lookup-only changes. Workspace
verification: 416 tests passed, 49 ignored; formatting, warnings-denied workspace
Clippy and release build passed. Logs: `target/ui/graph-lookups/`.

## Bounded graph overview drawing (2026-12-02)

The overview previously painted every block on each pan, even when thousands
of blocks overlapped the same pixel. Layout now prepares its drawing on the
worker. Graphs of at most 512 blocks retain exact projected rectangles; larger
graphs use occupied horizontal pixel runs in the fixed 136×72 content area.
A difference grid takes four updates per block and a fixed-size prefix pass,
so preparation does not scan the projected area of every block. Painting is
bounded by the overview area rather than block count. Gaps stay empty, and the
selected block is painted separately with its exact projected geometry. Click
and drag navigation still use the same graph-to-overview scale.

Tests compare coverage pixel by pixel for overlapping, separated and clipped
rectangles. A 100,000-block overlap case yields 30 runs; empty input yields none.
These verify coverage and bounded output, not complete large-graph performance.
Release GUI check used `target/release/kirin`, the 1,001-block fixture from
`graph-many` (SHA256 `d7693f592a554084b9dd928b21ade4eed21745351f6e7fa18cd610345c2c605b`),
a copied warm cache, Kuna 1.1011-kirin.15, fakeland 1400×900 at 60 Hz and a
12 GiB address-space cap. Clicking the overview moved into the graph's middle;
a four-second 1,000-pixel pan at 15% zoom measured 59.75 fps, 33.33 ms maximum
presentation interval and 6.66 ms median client work. Zooming and selecting the
row at `0x401aa0` preserved its highlight and emphasized incoming/outgoing
edges. Artifacts: `target/ui/graph-overview/`. Workspace tests: 414 passed,
49 ignored; formatting, workspace Clippy with warnings denied and release
build passed. `node_at` still scans block extents.

## Coalesced graph layout requests (2026-12-02)

Changing a graph request used to drop the awaiting task and start a new worker.
That does not interrupt synchronous layout already running. A panel now retains
its one layout task until completion, records the latest desired key, rejects
superseded results and lets the next render start the latest request. Leaving a
function clears the displayed graph without losing the task handle. A stale
completion preserves the newest pending camera action. This bounds layout work
per panel, not across all panels, and does not interrupt triskel mid-layout.

Graph keys now anchor the exact program and knowledge snapshots with weak
references, rather than trusting revision numbers that may repeat across
programs. Weak references prevent allocation-address reuse without retaining a
large program's contents. The regression test distinguishes equal revisions in
different snapshots, preserves equality for shared snapshots and checks that
keys do not keep the program alive.

Release desktop check (`target/release/kirin`, 12 GiB address-space cap,
fakeland 1400×900, Kuna 1.1011-kirin.15, isolated cold cache): a three-function
fixture with 1,001 blocks per function was navigated by five successive
Inventory double-clicks, ending at `third`. The final graph header and rows
show `third` at `0x402b5a`; selection and the decompiler agree. This verifies
latest visible state, not a measured trace of maximum worker concurrency.
Artifacts: `target/ui/graph-scheduling/`; fixture SHA256
`0af0959b9e3d3d9418229d5c961df10a53c626278b26f2f82a6275b1fec5a249`.
Workspace tests: 412 passed, 49 ignored; workspace Clippy with warnings denied
and the release build passed. Overview painting still scales with block count.

## Indexed graph viewport queries (2026-12-02)

Graph layout now builds immutable rectangle trees for nodes and routed edges on
the worker. Each frame queries the viewport with a 40-screen-pixel margin for
arrowheads and labels. Blocks, edge paths and edge-label widgets use the query
results in original paint order, rather than scanning every node and painting
every edge. Edge bounds include the whole route, so a route crossing the
viewport remains visible even when both endpoints are offscreen. An exhaustive
comparison test covers 10,000 rectangles, boundary contact, empty queries and a
crossing line. Long winding routes may still produce conservative candidates.

Release desktop check used `target/release/kirin`, Kuna 1.1011-kirin.15, a cold
isolated cache, fakeland 1400×900 at 60 Hz and a 12 GiB address-space cap.
The 8,184-byte ELF fixture contains 500 conditional branches in one function;
analysis produced 1,001 blocks and 1,500 edges. SHA256:
`d7693f592a554084b9dd928b21ade4eed21745351f6e7fa18cd610345c2c605b`.
After centering the selected block, four-second 1,000-pixel pans measured
59.75 fps at 93% zoom (33.33 ms maximum presentation interval, 6.23 ms median
client work) and 56.88 fps at 15% (50 ms maximum, 8.19 ms median client work).
Screenshots verify visible blocks and routed edges in both cases, with branch
labels at readable zoom. An earlier 93% sample ended over empty canvas and is
not evidence for graph-rendering performance. Artifacts and fixture source:
`target/ui/graph-many/`, valid timings `pan-centered-*-stats.txt`.

The overview still paints every block, `node_at` still scans block extents,
and graph layout scheduling remains unbounded across rapid changes. This is
not complete large-graph acceptance. Workspace tests: 411 passed, 49 ignored;
workspace Clippy with warnings denied and the release build passed.

## Virtualized graph instruction rows (2026-12-02)

Graph rendering culled offscreen blocks, but built every instruction widget and
mouse handler in a block that touched the viewport. One very large basic block
therefore bypassed virtualization. `Node::visible_lines` now binary-searches
block-local row offsets; the desktop builds only intersecting rows, including a
label when its instruction is just below the viewport. A two-screen-pixel
margin covers device rounding. Blocks retain their full geometry, selection,
context actions and overview position. Completed graph snapshots also register
with the retirement worker before publication, so discarding an old graph does
not free all of its assembly strings on the GUI thread.

Tests cover partial rows, label-only intersections, empty views and a
100,000-instruction block whose 600-pixel viewport returns only 25 rows.
Release desktop verification used `target/release/kirin` and an ELF fixture built
from 20,000 `add $1,%eax` instructions followed by `ret` in `_start` (one block,
20,001 decoded instructions, analysis completed). The 64,688-byte file has
SHA256 `cea83bae9866dbec397205ceca3e1415c9d73e26bc980cdc55cf30e65ab8a40e`.
Kuna 1.1011-kirin.15, cold isolated cache, fakeland 1400×900 at 60 Hz, external
12 GiB address-space cap. Four-second smooth pans measured 59.50 fps at 15%
zoom and 59.77 fps at 93%, both with maximum presentation interval 33.33 ms.
Median client work was 8.71 and 5.76 ms respectively. Clicking a row deep in
the block selected `0x40f211`, with the correct highlight and status address.
Artifacts and fixture source: `target/ui/graph-large/`.

This validates large single blocks, not large numbers of blocks or edges.
Whole-graph edge painting, block scans, overview painting and layout scheduling
still need work. Workspace tests: 410 passed, 49 ignored; no live engine tests
were enabled by the workspace run.

## Scheduler lock duration (2026-12-02)

The background decoder held its queue mutex while checking whole-program
instruction coverage at initialization and while planning prefetch windows.
The GUI takes the same mutex for progress, pause and navigation priority.
Coverage and code-pointer scans now run outside it. Prefetch snapshots at most
16 candidates per requested window, then checks coverage and plans windows
without holding the queue; membership probes take short locks. This bounds
prefetch lookahead only, without dropping analysis jobs. Memory sampling also
runs before the batch's queue lock.

Initial publication preserves pause and navigation changes made during
preparation. If classifications changed, it leaves candidates queued for the
usual current-range checks instead of publishing old exclusions. Eight scheduler
tests pass, including preparation/edit ordering and non-consuming prefetch.
This removes a source of GUI contention; it has not yet been shown to explain
the observed 733 ms dockerd frame. Other queue operations, including assertion
reconciliation, still need review.

Release GUI check (`target/release/kirin`, isolated fakeland 1400×900 at 60 Hz,
12 GiB address-space cap): `/usr/bin/dockerd`, 112,789,944 bytes, SHA256
`ae2941b9d2d2d28e7be5c7574d6ec4ddc83f9df541326229f363a6f1b16f5bfc`,
Kuna 1.1011-kirin.15, analysis version 26, the same warm cache seed recorded
in `dockerd-bounded/cache-seed.sha256`. Five four-second smooth-scroll runs
with analysis active measured listing 59.40 and 55.38 fps, Inventory 56.57,
55.37 and 55.96 fps. Maximum presentation intervals were 50–83.33 ms;
median client work was 5.62–9.49 ms. The 733 ms stall did not recur in these
samples, which is not proof that all intermittent stalls are resolved.
Artifacts: `target/ui/dockerd-scheduler/`. At 66 seconds the app held about
4.26 GiB RSS and 11.04 GiB virtual memory and continued decoding (6,587 of
46,102 queued functions in the screenshot). The test process has exited and its
working-copy close is recorded in the isolated log. Workspace verification:
408 tests passed, 49 intentionally ignored; formatting, workspace Clippy with
warnings denied and the release build passed.

## Background working-copy cleanup (2026-12-02)

The triggered Quit stack showed working-copy deletion on the GUI thread.
`project_cleanup` now owns background discard tasks for normal project close
and the final Quit flow. Completed handles are pruned as jobs are added. Quit
awaits all queued jobs while the regular event loop is still running, then calls
GPUI's quit; its 200 ms shutdown-handler timeout is not used to bound deletion.
Saved-project metadata remains available for session persistence. Duplicate Quit
flows, command actions and knowledge mutations are suppressed during the final
cleanup wait. Filesystem deletion semantics remain those of `project::discard`.

The workspace tests (405 passed, 49 ignored), Clippy and release build passed.
`target/release/kirin` imported dockerd in an isolated 12 GiB-capped session,
creating a 108 MiB working copy. A breakpoint during Quit / Don't save hit
`remove_working_files` on Worker-7, through `project_cleanup::discard`; the GUI
thread was rendering buttons. After resuming, the app exited with code 0 and the
working directory was empty, including all sidecars. The trace is
`target/ui/project-cleanup/cleanup-stack.txt`; its compositor was stopped.
Other stale-open/import rejection paths still call discard synchronously;
they are separate from normal close and remain to be moved off the GUI thread.
Decompiler-server release also remains synchronous and has not been profiled here.

## Triggered GUI pause captures (2026-12-02)

Temporary instrumentation in `target/ui/stall-trace/stall_capture.rs` updated an
atomic heartbeat from a GUI task every 20 ms. A separate thread stopped only the
isolated test process after a delay above 120 ms, allowing GDB to inspect it.
The source hooks in `main.rs` were removed after compiling each test build; no
instrumentation is part of the shipping source changes. The normal release binary
was rebuilt successfully after these captures. Measurements from these runs are not
performance comparisons: the heartbeat and debugger alter scheduling.

The first run armed after 20 s and caught a 123 ms heartbeat delay during Quit
at 81 s. `triggered-stack.txt` places the GUI thread in `unlink`, through
`project::remove_working_files`, `project::discard`, and `knowledge_ui::close`.
Working-copy cleanup is synchronous on the GUI thread. Moving it off-thread
must also ensure Quit waits for cleanup, so discarded copies do not reappear as
recoverable projects; the background cleanup change above handles normal close
and Quit.

A second run armed after 5 s and caught a 125 ms delay at 19.5 s while scrolling.
`early-stack.txt` places the GUI thread in GPUI `dispatch_mouse_event`, invoking
mouse-move listeners for a scroll event. The installed gpui-fast 0.1.20 code
iterates the frame's listeners in capture and bubble phases and downcasts each
event. This is a useful capture location, not proof of excessive listener count
or proof that dispatch caused the entire preceding delay. The next trace needs
listener counts or timing around dispatch/publication to distinguish those cases.
Both stopped processes were resumed, then exited normally (code 0); their
compositor was stopped. Ordinary sampling had missed these paths.

## Shared-storage runtime check (2026-12-02)

`target/ui/dockerd-shared/` exercised the rebuilt `target/release/kirin` from the
same `dee6d438…` warm cache seed, 12 GiB virtual cap and 1400×900 output.
The program-view scroll measured 57.38 fps, median client work 5.91 ms, maximum
presentation interval 100 ms. Inventory measured 46.71 fps with a 733.33 ms
presentation interval (715.17 ms client time). The intermittent stall is still
unresolved; average frame rate does not establish responsiveness.

After timing, 24 GUI-thread debugger samples mostly found idle polling or
normal GPUI painting, plus one menu-construction sample. They did not directly
identify the long frame. Debugger attachment affects timing and throughput, so
later progress and memory readings are not a controlled comparison with the
previous run. At 1 min 47 s the app was still decoding, showed 19,665/46,102
completed, and held 5,370,936 KiB resident / 12,245,784 KiB virtual memory.
No allocation failure was observed before a normal Quit / Don't save (exit 0).
This is a bounded observation, not proof that it can finish analysis under the cap.

Rapid filter replacements (`runtime`, `net/http`, `runtime.main`) settled on the
last query. Enter navigated to `runtime.main` at `0x2b88600`; screenshots capture
the result. The next profiling step needs timing around GUI publication/render
work or a capture triggered by a long frame, since ordinary sampling missed it.

## Shared instruction snapshots (2026-12-02)

`Program.instructions` is now `Instructions`, a transparent, serialized shared
vector. Cloning a program shares instruction backing; mutable access detaches it
so older snapshots retain their instructions. Read-only classification views and
checkpoint copies no longer clone the full instruction vector. The decoder's
bounded reservation explicitly detaches shared storage using a fallible reserve
before splicing. If allocation fails, the original and edited snapshots still
share unchanged backing and the existing allocation-pause path receives the error.
Other ordinary mutations retain copy-on-write behavior and are still infallible.

Tests verify shared pointers before mutation, isolated instruction edits,
unchanged JSON array encoding, round-trip decoding, transactional failed
reservation, and bounded private capacity when the decoder starts from a shared
snapshot. Workspace results: 405 passed, 49 intentionally ignored; Clippy with
warnings denied passed. No analysis-version bump is needed: instruction content
and serialized format are unchanged. Not yet: rebuilt dockerd measurements.
Program metadata, data objects, listing construction, and the private vector
needed for a mutating batch can still consume substantial memory.

## Verified allocation pause and retained Inventory scroll (2026-12-02)

`target/ui/dockerd-checkpoint/` retested `target/release/kirin` with the redundant
checkpoint clone removed and Inventory scroll retention. It copied the same
`dee6d438…` cache seed as `dockerd-bounded`, under the same 12 GiB virtual cap,
1400×900 output and bundled engine. Program scrolling during decoding measured
55.77 fps (100 ms maximum presentation interval); Inventory scrolling measured
54.10 fps (33.33 ms maximum presentation interval). Inventory stayed in Code
around address `0x2b9a300` across subsequent publications instead of returning to
Imports. Screenshots show its later position and increased symbol count.

The app reached allocation pressure and paused automatic analysis without
aborting. `paused-notes.png` shows the exact instruction-inventory allocation
failure and the paused status. Scrolling after the pause measured 59.00 fps
(50 ms maximum presentation interval), and Quit / Don't save exited with code 0.
The compositor was stopped. This proves recovery for the exercised instruction
reservation, not every allocation or every large input. Resume under actual
allocation pressure has unit coverage but was not clicked in this GUI run.

Next memory issue to address: snapshots and the remaining checkpoint copy still
clone `Program.instructions` in full. Sharing immutable instruction backing would
reduce that pressure; mutation must retain snapshot isolation and use fallible
reservation where analysis grows it. Large graph view and long-frame profiling
also remain open.

## Dockerd follow-up and checkpoint clone (2026-12-02)

`target/ui/dockerd-bounded/` tested `target/release/kirin` with compact Inventory
ranges, coalesced indexing, and bounded instruction growth, before the checkpoint
clone and scroll-retention changes below. Same 12 GiB virtual cap and 1400×900
output. This run copied the warm cache into its own directory; the original
seed remains in `target/ui/dockerd-current/cache` and its SHA-256 is recorded in
`cache-seed.sha256` (`dee6d438…`). Program scrolling measured 57.38 fps, maximum
frame interval 50 ms; Inventory scrolling measured 49.36 fps, maximum 83.33 ms.
These samples include background decoding. Inventory repeatedly returned to its
first rows when new analysis was published.

The run aborted again. `core-info.txt` identifies the instruction-vector clone
inside `open::save_cache`, called from `checkpoint`. Checkpoint constructed an
owned snapshot, then the writer cloned it again to omit mapped memory. Checkpoint
now clears mapped memory in its own snapshot and the writer borrows snapshots
that already omit it. Cache serialization and revision ordering stay unchanged;
the checkpoint regression also compares the borrowed path's bytes with ordinary
serialization. One full checkpoint clone remains; eliminating it is still open.
The memory-pause path has unit-test coverage but this run did not exercise it.
The isolated compositor was stopped after the crash.

Inventory publication now resets scrolling only when the published image or
filter changes. Ordinary analysis revisions retain the scroll handles' positions.
This fixes the repeated reset observed during the Inventory scroll. These two
follow-ups still require a rebuilt GUI check.

## Instruction growth under memory pressure (2026-12-02)

The dockerd core stack in `target/ui/dockerd-stream/core-info.txt` identified
`Vec::splice` growing the instruction inventory by 1,089,188,672 bytes. Each
batch starts from a tightly sized cloned snapshot; geometric growth on its
first insertion can double the entire vector. `decode::reserve_instructions`
now uses fallible exact reservation with at most 4,096 extra instruction slots.
If that allowance cannot be reserved, it retries only the required extent.
Failure returns an out-of-memory IO error before splicing the instructions.

Automatic analysis recognizes that failure, requeues all unpublished batch jobs,
clears their failed/in-flight markers and pauses for memory. The desktop keeps
the last published snapshot and uses the existing Resume path. It does not
classify the function as undecodable or keep trying more jobs in that batch.
Tests check bounded growth, reuse of spare slots, deterministic capacity-overflow
failure preserving the inventory, and pause/requeue/resume behavior. This is
recovery for this allocation path only: snapshot clones and other allocations
remain infallible and require further work. A GUI retest is still required.

## Inventory render ranges (2026-12-02)

Inventory's `items::Items` shares its grouped row index and stores one run per
visible subgroup. Rendering no longer builds an `Item` and animation-shift entry
for every symbol on each frame. Rows and shifts resolve from the runs only when
visible. Sticky subgroup headings binary-search these runs instead of scanning
backwards and forwards through all entries. The empty-state check reads the
existing group index. Rejected Inventory jobs register their results for background
retirement before returning, so rejection or a closed panel cannot free hundreds
of thousands of row strings on the GUI thread.

Tests cover entry ordering, empty and collapsed headers, partial animation shifts,
end offsets, and a million-entry group sharing one index/run. Workspace checks:
400 tests passed, 49 intentionally ignored; formatting, Clippy with warnings
denied and `cargo build -p kirin` passed. Manual checks exercised
`target/debug/kirin` on `/usr/bin/true`: collapsed Imports, subsequent Exports and
Code headers, and scrolling into Data with its sticky header. Screenshots are in
`target/ui/inventory-ranges/`; that isolated app exited normally and its compositor
was stopped. Not yet: release performance measurements on dockerd.

The remaining `visible_indices` vector was used only for Enter in the filter.
It has been removed: the worker records the first navigable address per group,
including whether another row at that address identifies a function. Enter now
checks at most the number of groups; it skips types and collapsed groups,
including children of collapsed Symbols. Publishing results and toggling groups
no longer scan/copy all row indices. A regression covers empty headings, type
identities, function aliases, and parent/child collapse. Inventory runs one job
per panel at a time, rejecting superseded results and starting only the latest
requested key on the next render. An in-progress job is still allowed to finish.
The three Inventory projection/navigation tests and Clippy passed after this
follow-up. Rapid-input and close/reopen runtime checks remain outstanding.

## Compact instruction listings (2026-12-02)

`Listing` stores ordinary instructions in shared chunks of at most 4,096
compact records. Function, region and data headings split runs. Visible rows
are materialized on request; address lookup binary-searches the run and its
instruction records. Cloning a listing shares these chunks. Construction no
longer reserves a full `Span` for every instruction before adding headings.

A 20,000-instruction regression checks every instruction byte, variable lengths,
function headings, chunk boundaries, row contents and clone sharing. Its retained
vector storage is 1,444,224 bytes versus 3,040,456 bytes for individual spans
without spare capacity. This excludes shared text and allocator overhead.
The domain tests and all 238 application unit tests passed. Collapsed filler
still stores full instruction rows.

The rebuilt `target/release/kirin` was tested on dockerd under the same 12 GiB
virtual-address-space cap, 1400×900, Kuna 1.1011-kirin.15, analysis version 26.
It reused the isolated warm cache, which earlier runs had advanced, so these
samples are not a controlled before/after comparison. Two 8,000-unit smooth
scrolls over four seconds measured 56.79 and 48.89 fps; maximum frame intervals
were 83.33 and 450 ms. At 53 seconds the process held about 4.38 GiB resident
and 11.86 GiB virtual memory and reached another allocation failure. The stack
now points to `save_cache` serializing the complete checkpoint into a `Vec<u8>`,
not listing storage. Artifacts: `target/ui/dockerd-compact/`, including
`allocation-stack.txt`. The GUI thread was waiting for events at that breakpoint;
the 450 ms stall remains untraced.

Cache writes now serialize through a 64 KiB buffered file writer, flush and sync
before atomic rename, and keep the existing revision ordering. A failed-stream
regression checks that the old destination survives and the partial file is
removed. All 239 application unit tests passed, including checkpoint revision
ordering. Saving still clones the program to omit memory backing; that allocation
remains a scaling concern.

The streaming build (`target/release/kirin`) was retested under the same cap and
isolated cache in `target/ui/dockerd-stream/`. Scroll samples before and after a
separate debugger sampling interval measured 57.18 and 54.78 fps, both with
116.67 ms maximum frame intervals. The cache had advanced again, so these are
workload observations, not controlled comparisons. The run aborted about 64 s
after launch on a 1,089,188,672-byte allocation. The initial live debugger attach
missed it; `core-info.txt` captures the system crash stack: `decode_range_mut`
growing `Program.instructions` through `Vec::splice`. The process lingered while
its core was written, so process existence after the crash was not evidence of
continued progress. The compositor has been stopped.

Sixteen GUI-thread samples did not capture the long stall directly. One landed
in Inventory rendering; inspection found `inventory_sections` rebuilding the
entire symbol item and shift vectors each render, plus linear subgroup-heading
searches. Next: compact those per-frame projections, and address instruction
snapshot growth without treating a larger memory cap as a fix.

## BOOT project rendering (2026-12-02)

Measurements in this section were taken before moving the generic fixes to
`optimize/ui-responsiveness`, based on `origin/main` (`71c6099`). That branch
excludes the experimental Ghidra commit (`0a54f9e`).

The experimental V5 1.1.5.0 BOOT project exposed costs proportional to the
whole project inside frame rendering. The fixes are independent of its importer:

- `Project::assertion` searched all 175,308 assertions for each annotation.
  It now binary-searches the snapshot's existing key order; deserialization
  restores that order too. The real project's 2,000 mixed hit/miss lookups
  took 470 ms before and 1.2 ms after (release `lookup_benchmark`).
- `Knowledge::classifications` parsed and validated the same memory layout
  for each of 26,089 ranges. It reads it once. The decompiler's empty-state
  check also used to reconstruct these ranges on every redraw; it caches
  its unclassified result by location, program revision and knowledge
  revision. A debugger sample caught the GUI thread in this path.
- After analysis arrived, every displayed unknown byte scanned all decoded
  instructions and data. Another GUI-thread sample caught `byte_at` from
  `raw_row::Cells::hex`. The fallback now searches the sorted inventories.
  A regression checks 4,096 unavailable bytes against 100,000 instructions;
  another compares retained decoded bytes and holes with the previous scan.
- Function headings use the shared saved-prototype map and look up the
  decompiler's override only for the visible function. Rendering no longer
  copies every saved prototype, and building that map uses indexed function
  lookup.
- Sticky section ends use a bounded binary search. Previously, an end in
  an unmapped hole started a backward walk from the listing's bottom.
  A regression puts a terabyte region after such a hole. Sticky headings
  are placed directly at the viewport origin, with a small push-off offset:
  adding and subtracting billion-pixel offsets in layout had displaced the
  heading at `0xe0001000` by about 130 pixels.

Fixture: `/home/tropical/Projects/ghidra/VEXos-V5-1.1.5.0-BOOT.kirin`,
178,622,464 bytes, SHA-256
`18a3ba5cedeaa88a09f0905e9d81be7d529d72c3e6d213e3281fbed12fbdb945`.
Kuna `1.1011-kirin.15`. UI checks use `target/release/kirin`, an isolated
fakeland session at 1400×900/60 Hz, a 12 GiB address-space cap and a warm
raw-image cache while the imported classifications compose. Initial
scrolling measured 3.5 fps (283 ms median presentation interval).
After the fixes, an 8,000-pixel scroll over four seconds through the early
code reached 54.6 fps (16.7 ms median, 33.3 ms p99 presentation interval;
12.7 ms median input-to-present). Captures and logs are under
`target/ui/boot-performance`; `verified-start.png` shows the actual scrolled
instructions and pinned function heading.
After the imported classifications and all 5,564 types appeared, the same
scroll through code near `0x03401000` reached 51.5 fps (16.7 ms median,
33.3 ms p99 presentation interval; 16.2 ms median input-to-present), with
background analysis/decompilation still active. `composed-system.png` and
`composed-system-stats.txt` record that check.
After composition, a 128,000-pixel/four-second scroll through unavailable
MMIO bytes reached 35.2 fps (33.3 ms p99 presentation interval, 26.2 ms
median input-to-present); `composed-mmio.png` confirms that the rows moved
and the header stayed aligned. This uses large deltas deliberately, since
small ones hit the precision limit below.

Validation: formatting, warnings-denied workspace Clippy, debug and release
builds, and workspace tests (379 passed, 51 ignored). The ignored integration
tests were not run. The snapshot lookup regression covers image, address-space,
property and unsigned-address ordering, deserialization, undo and redo.

The desktop listing now uses `linear::scroll` through `program_panel::scroll`:
an integer global row and a fractional local row, with an 8,192-row window.
GPUI receives only local coordinates. Navigation, zoom, sticky headings, arrow
geometry and cached text-selection bounds translate through that window;
the minimap and ordinary scrollbar represent the whole listing. Tests cover
one-pixel movement at BOOT scale and near `u64::MAX`, repeated rebasing,
arbitrary jumps, scale changes, shrinking lists and boundary clamping.
This addresses the earlier loss of small wheel deltas at far offsets.
The BOOT fixture has
2.34 GB of mapped addresses, mostly unavailable, or about 146 million raw
rows despite only 1.6 MB of initialized bytes. Imported
classification replay also remains expensive: a worker sample caught
`decode_range_mut` rebuilding `Program::listing` while replaying ranges.
Classification publication prepares its metadata and constructs `ProgramView`
(listing, references, minimap) on its worker. `classification::Prepared` owns
the parsed ranges, function edits, memory layout and types beside the view;
the GUI shares it by `Arc`. Comparing changed knowledge also runs on the worker.
Annotation-only edits reuse the whole prepared result; reuse requires the same
baseline allocation, not just a revision number. Without overrides it shares
the baseline's indexes. Same-key redraws return before copying a view.
Superseded work is cancelled; close/quit cancels classification
workers, and each completion must match its request identity as well as its
baseline and knowledge revisions. Closing and reopening the same image cannot
accept an old worker's result. Rejected results and closed classification state
are freed off the GUI thread.

Validation after branching: 373 workspace tests passed, 49 ignored; formatting,
warnings-denied workspace Clippy and the debug build passed. Regression tests
cover request identity across reopening and cancellation on state removal.
Headless preparation tests exercise annotation reuse, classification undo/redo,
type/function/layout changes, cancellation before reuse, and distinct baseline
snapshots with the same revision.
An isolated `target/debug/kirin /usr/bin/true` session exercised Define integer,
Undo and Redo, with the data row appearing, disappearing and returning. Captures
are under `target/ui/classification-worker` and `target/ui/classification-prepared`.
These are behavior checks, not large-input timing claims. Saved signature text
is prepared by one cancellable worker per panel, keyed by image, address space,
program revision and knowledge revision. Superseding edits coalesce; stale
results cannot replace the current map. A regression exercises saved and cleared
signatures and cancellation. Workspace tests and warnings-denied Clippy passed.
Preserving expanded listing state still has GUI-thread work to remove, in
addition to the scroll-coordinate limitation above.

Graph edges connected to the selected block use a 2 px stroke; other edges
use 1 px. An isolated `target/debug/kirin --sample` session verified the
distinction (`target/ui/graph-edges/selected.png`).

Snapshot retirement no longer releases still-shared values after 30 seconds.
That deadline allowed a stale element's eventual destruction to free its large
snapshot on the GUI thread. A dedicated worker keeps one reference per allocation
until no other readers remain. Producers queue values without taking the sweep's
mutex; duplicate retirements are coalesced on the worker. Closing a panel also
retires its saved-signature map. Tests cover retained readers, duplicates, nested
allocations and the thread performing destruction. Workspace tests and the debug
build passed; this is a lifetime guarantee for retired values, not a claim that
all large GUI-owned values already use retirement.


The `sparse_listing` example creates a repeatable project from `/usr/bin/true`
(36,424 bytes, SHA-256
`684bc05bc973d1bfec940279475ece99740a78765696fcd3ea2dbd540df16fb5`)
with a one-terabyte unavailable region beginning at `0x100000000`. Kuna
`1.1011-kirin.15`; the saved fixture is 104 KiB. An isolated fakeland session
at 1400×900/60 Hz, under a 12 GiB address-space cap, verified small wheel
movement near `0x8000000000`, continuous scrolling across local windows,
zoom around the selection, and full-range ordinary scrollbar dragging with
the minimap hidden. The warm `target/release/kirin` run scrolled 128,000 input
units over four seconds at 59.0 fps (16.7 ms median, 33.3 ms p99 presentation
interval; 14.9 ms median input-to-present). The debug build measured 9 fps;
these builds must not be compared as a before/after optimization benchmark.
Captures and stats are in `target/ui/window-scroll`.

Validation for desktop windowing: 384 workspace tests passed, 49 ignored;
formatting, warnings-denied workspace Clippy, debug and release builds passed.
Session restore preserves an unresolved saved viewport until its memory region
arrives, instead of snapshotting the temporary baseline's row zero over it.
Explicit scrolling, selection or navigation supersedes that pending restore.
Two adapter tests cover provisional frames, resolution and user cancellation.
An isolated `target/debug/kirin` quit/reopen check returned to the same visible
rows at `0x8000000000` (`restore-before.png` and `restore-after.png` under
`target/ui/window-scroll`).
Selected text retains its original bounds and integer window origin. Repeated
rebases no longer add large pixel shifts to those bounds, which could lose
coordinates on a far jump and return. A regression checks origin differences
near `u64::MAX` and one-pixel movement after rebasing. In `target/debug/kirin`,
selected instruction text copied correctly before a 300,000-row scroll, while
offscreen and after the reverse scroll. Each repeat replaced the clipboard with
a sentinel first, verifying a fresh copy. Captures are `selection-highlight.png`
and `selection-return.png` under `target/ui/window-scroll`.
Not yet: extending text selections across rebases, endpoints and multiple-monitor scale changes need
further UI coverage. Expanded-listing state still rebuilds on the GUI thread.


Window-crossing wheel events are intercepted before GPUI clamps them to the
local list. Small events retain GPUI's usual handling; the capture handler uses
a scroll hitbox so an overlaid menu keeps its input. An adapter regression
checks multiple events before rendering and clamps at both list ends. In
`target/debug/kirin`, one fakeland finger event moved the sparse listing from
`0x8000000000` to `0x8000493e00` (300,000 rows); the reverse returned to the
same address. Sending the event over an open context menu left the listing
still. Captures are `target/ui/window-scroll/overflow-*.png`. Workspace tests (385 passed, 49 ignored), formatting, warnings-denied
workspace Clippy and the debug build passed.


Full BOOT recheck: `origin/main` cannot open the experimental project's raw
interpretation without `0a54f9e`. A detached benchmark checkout at
`target/boot-ui-benchmark` applies the generic optimization diff on that commit;
no importer code was added to `optimize/ui-responsiveness`. Its release executable
is `target/ui/boot-current/kirin-with-experiment`. `target/release/kirin` was
restored to the current branch executable, verified against `kirin-main` by hash.
The original project hash remained unchanged.

With the same BOOT file, warm cache, Kuna `1.1011-kirin.15`, 1400×900/60 Hz
fakeland and 12 GiB address-space cap, classification replay took roughly two
minutes in the background. After all 5,564 types were visible, an 8,000-unit
four-second scroll through decoded code near `0x03401000` measured 58.2 fps,
16.7 ms median / 33.3 ms p99 presentation interval and 15.6 ms median
input-to-present. A matching scroll through MMIO near `0xe0001000` measured
36.0 fps, 33.3 ms median / p99 and 30.8 ms median input-to-present; background
analysis changes were still being applied. A one-unit finger event visibly
moved MMIO rows by three logical pixels while the header stayed pinned.
Captures and reports are under `target/ui/boot-current`.

The MMIO path still needs work: debugger samples during a separate scroll
caught GPUI Div layout/global-ID allocation and interactive prepaint. Raw rows
build 32 interactive byte cells per row (hex and text), roughly a thousand
cells per viewport. These samples point to element overhead but do not yet
quantify the savings of a replacement. Raw columns now use a custom painted element with one hitbox per column,
replacing the 32 interactive Div cells per row. Text, cursor outlines and range
fills use the inherited font/color and the same cell widths. Hit testing compares
painted cell boundaries directly: division rounded a fractional-width boundary
into the previous cell. Tests cover partial rows, fractional widths and addresses
near `u64::MAX`. An isolated debug session verified a 35-byte drag range and
text-column selection followed by Shift-right (two bytes).

The loaded BOOT MMIO run with painted columns measured 41.2 fps (16.7 ms median,
33.3 ms p99 presentation interval), 14.0 ms median client time and 27.1 ms median
input-to-present, compared with 36.0 fps / 18.3 ms client time in the preceding
run. All 5,564 types were visible; replay continued in the background, so this
is a scenario comparison, not a controlled isolated renderer microbenchmark.
The project, engine, display and memory cap were unchanged. Captures and reports
are under `target/ui/painted-cells`. MMIO rendering still needs improvement.

The benchmark now builds separately at `target/boot-only-build/release/kirin`.
Sharing a Cargo target directory between the checkouts left fingerprints pointing
to the other checkout's sources; a fresh main-branch build could therefore reuse
the experimental executable. Main's owned crates were rebuilt from their own
sources, and `target/release/kirin.d` was checked to contain no benchmark-checkout
paths. Future benchmark builds must use the separate target directory.
Listing-width estimation now keeps one worker per panel. A new program or
listing snapshot cancels the old scan; completion starts only the latest request.
The cache keys both immutable allocations and retains weak anchors to prevent
address reuse from matching an old result. Closing the panel cancels its request.
Horizontal restoration waits for the current estimate. The address-width check
also moved into that worker; rendering no longer scans every memory region.
Cancellation is checked between inventory items and a cancelled scan cannot
publish a partial width. This bounds concurrent scans, but a single unusually
large string or the annotation iterator's filtering can still delay cancellation.
No new GUI timing is claimed for this scheduling change.

Expansion restoration used to call a single-item reshape for every saved
padding/array choice, shifting each later span repeatedly. `Listing::restore_expansion`
sets the flags and recomputes row offsets in one pass. `ProgramView::keep_padding`
uses it and retains choices even if the input listing already has their shape;
reclassified or removed items are dropped. Tests compare individual and batched
changes across 1,024 spans followed by a 1 TiB sparse tail, restore defaults, and
check repeated application and removal.

The release `listing_expansion_benchmark` example measured 10,000 synthetic
arrays: individual reshapes 36.20 ms, batched restoration 0.378 ms. It excludes
construction, cloning and minimap rebuilding, uses no engine or input file, and
ran under a 12 GiB address-space cap. Array and padding toggles now prepare a replacement listing and minimap on a
single worker per panel (`program_panel/expansion.rs`). Pending choices coalesce
by item; a second click reverses the pending choice even while the old listing
remains visible. Results require the same source program/listing allocations and
click generation. A changed analysis snapshot retries the choices against its
own listing; changing image or address space drops unrelated choices. Publication
replaces expansion parts only, preserving current navigation and selection.
Expansion sets share immutable backing, and discarded/replaced parts go through
background retirement. Tests cover rapid toggles and immutable batch preparation.
Manual checks in `target/debug/kirin` (fakeland, 1400×900, 12 GiB address-space
cap) expanded a 1 MiB zero-filled run, defined a byte inside it, undid that edit,
and collapsed it. The existing expanded prefix survived the classification
change; undo restored the full expanded run and retained the selected address.
Captures are in `target/ui/expansion-worker/`. The fixture generator also keeps
the 1 TiB unavailable region and embeds `/usr/bin/true`. These are interaction
checks, not frame-rate measurements.

Carrying expansion choices into a newly composed analysis snapshot now runs on
one worker per panel as well. Publication requires the same prepared result,
baseline/knowledge revisions, source listing allocation, and no classification
request in progress. Navigation is read at publication. Stale results retire
off-thread and a later render retries the latest snapshot. With no expansion
choices the prepared listing is shared directly.

The GUI check found that restoring the final collapsed row could hide it
completely beneath its sticky heading. `sticky::restored_top` leaves one row for
that heading only at the end of the listing. A regression test and rebuilt GUI
check cover collapse and session restoration. Other saved top rows stay exact.
Not yet: a reshape already running completes if its panel closes (its result
retires), and forced worker-completion ordering still needs broader testing.

Analysis notes no longer copy their strings and merge them on every frame.
The hub shares immutable note vectors; per-panel weak allocation anchors detect
updates, including copy-on-write changes with only one strong owner. Per-panel
duplicate checks use a hash index instead of scanning the accumulated notes for
each incoming note. The closed toolbar popover captures a weak panel handle and
reads notes only when its content is requested. Checkpoint serialization clones
notes on workers; replaced baseline views and notes retire off-thread. A test
covers unchanged frames, unique/shared mutation and snapshot replacement.
The notes popover uses GPUI's variable-height virtual list with a viewport of
at most 320 logical pixels. Only visible notes (plus overdraw) clone their text
and create elements; text wraps and the list state persists across renders.
Appending notes splices the list index. Inferred sizing initially exceeded the
popover bounds, so the list uses an explicit viewport height.

Manual checks in `target/debug/kirin`, fakeland at 1400×900 under a 12 GiB
address-space cap, opened and scrolled a list of 10,000 synthetic notes with
alternating short and wrapped text. The isolated cache lives under
`target/ui/notes-list/cache`; normal cache files were not modified. Screenshots
`open-fixed.png` and `scrolled.png` in that directory's parent show the bounded
popover and scrolling past note 270. No new frame-rate measurement is claimed.
Not yet: merging a changed note snapshot and building the initial list index
remain proportional to the note count; a single enormous note can still be
expensive to shape.

A later release rerun with all current generic UI changes is recorded in
`target/ui/boot-latest/`. It uses a fresh detached checkout at the experimental
Ghidra commit with the current generic patch applied, compiled to
`target/boot-only-build/release/kirin`; the dependency file points only to that
checkout. Main's release executable was rebuilt separately and has no experimental
checkout dependencies. No commits or pushes were made.

Same BOOT source hash, warm cache, engine 1.1011-kirin.15, 1400×900, 12 GiB
address-space cap, 8,000-unit smooth scroll over four seconds: initial MMIO
56.2 fps before types loaded; with all 5,564 types visible, MMIO runs were
39.0 and 49.7 fps (client medians 14.54 and 13.59 ms, input-to-present medians
26.59 and 14.07 ms). Code at 0x03401000 measured 35.8 fps while decompiling
and 37.0 fps after the decompiler displayed its result (client median 15.08 ms,
input-to-present 31.24 ms). Saved-analysis replay remained active. These results
do not reproduce the earlier 58 fps code run and must not be reported as an
improvement. The program snapshot also continues growing between samples.
One separate debugger sample landed in the event loop, not a hot path.
The source project hash was checked again and is unchanged.

Next investigation: `refresh_decoding` runs from every panel render and reparses
classifications, seeds and created functions before reconciling the scheduler.
That path still scans project knowledge and needs revision-keyed background
preparation. Attribute the observed code-view slowdown with controlled reruns;
neither successful builds nor the earlier peak establishes current responsiveness.

Scheduler-input preparation (`decode/inputs.rs`, `decode_ui/inputs.rs`) now
parses classifications, seeds and created functions and computes seed-reset and
signature-matching flags on a worker. The hub keeps one preparation per image
and caches both successful and invalid results by the baseline and knowledge
allocations. Unchanged renders compare identities; they do not scan knowledge.
A worker publishes only into the request that started it and only if its input
allocations remain current. Replaced and rejected inputs retire off-thread.
Tests cover equal-revision reopened snapshots, seed additions and undo.

Batch startup reads the same prepared inputs. Acceptance now requires that exact
input snapshot; even an annotation edit rejects an in-flight batch, which is
stricter than comparing classification ranges alone. Rejected work returns to the
scheduler. Reconciliation runs once per prepared input, rather than every frame.
Not yet: that one-time range reconciliation still runs on the UI thread, and a
preparation already running completes after its image closes. More forced-order
and live scheduler tests remain.

The following release rerun, `target/ui/boot-inputs/`, isolates this change
against the preceding `boot-latest` run. Same benchmark checkout/build target,
warm cache, engine, BOOT hash, 1400×900, 12 GiB cap and 8,000-unit smooth scroll
over four seconds. All 5,564 types were loaded and the decompiler had finished
before code scrolling; saved-analysis replay remained active.
Code: 59.4 fps, client median 6.90 ms, p99 frame interval 17.67 ms,
input-to-present median 19.43 ms. MMIO: 59.8 fps, client median 7.85 ms,
p99 frame interval 16.67 ms, input-to-present median 18.21 ms.
The immediately preceding runs were 37 fps code (15.08 ms client) and 39–50 fps
MMIO (13.59–14.54 ms client). This supports repeated render-time knowledge scans
as a major remaining cost; it does not establish responsiveness for every input.
The source project hash remains unchanged.

Broader release check: `/usr/bin/dockerd`, 112,789,944 bytes, SHA-256
`ae2941b9d2d2d28e7be5c7574d6ec4ddc83f9df541326229f363a6f1b16f5bfc`.
`target/release/kirin` (generic main-based branch), engine 1.1011-kirin.15,
analysis version 26, isolated copy of a matching warm cache, fakeland 1400×900,
12 GiB virtual-address-space cap. Initial analysis reported 109,047 functions.
An 8,000-unit smooth scroll over four seconds during background decoding measured
37.25 fps, client median 11.79 ms, p99 frame interval 72 ms, and a maximum
833.33 ms frame (client max 817.07 ms). This contradicts broad responsiveness;
BOOT's near-60 fps result does not cover the larger inventory.

The run then aborted on a 1,015,905,680-byte allocation. A second run under the
same cap, with GDB breaking on Rust's allocation-error handler, located it in
`RawVec<(u64, Span)>::grow_one → Listing::push → Program::listing →
ProgramView::new → BackgroundAnalysis::run_batch` on Worker-4. The GUI thread
was in its event loop at that breakpoint. Evidence:
`target/ui/dockerd-current/code-stats.txt`,
`target/ui/dockerd-trace/allocation-stack.txt`. Resident memory had reached
about 3.7 GB and virtual memory about 12.2 GB in the traced run. This is an
allocation failure under the imposed virtual-memory cap, not proof of normal
desktop resident-memory exhaustion.

Next: compact decoded instruction storage in the listing. It currently creates
a full `Span::Single(Row::Instruction)` for each instruction. Visible-row
virtualization alone does not bound this backing index or its snapshot copies.
The long GUI stall remains untraced; do not attribute it solely to the allocation
failure, which occurred on a worker. Both capped app runs terminated with SIGABRT;
their isolated working copies were retained.

Validation after scheduler-input caching: 396 workspace tests passed, 49 ignored; formatting, warnings-denied
workspace Clippy, debug build and both release builds passed.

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

## Graph rendering on large functions (2026-12-03)

Panning a large graph cost 8-10 ms of client time per frame (p99 13-16 ms,
dips to 30 fps) with little on screen. Four causes, each measured:

- **Every pan step redrew the window.** `graph_changed` notified the panel
  hub so the session would save; the hub's observers (every panel, the
  workspace and its menus) then re-rendered and lost their cached frames.
  The camera now saves through `workspaces::save_session` and notifies only
  its own view.
- **Edges were paths.** Each routed edge was tessellated as a stroked path
  every frame: 4.5 ms of an 8 ms frame on `sqlite3VdbeExec` at 15%.
  Triskel's segments are axis-aligned, so they are quads now
  (`paint_edges`), in colours blended over the background so corners and
  shared lanes do not darken; arrowheads are one path per colour.
- **Unreadable text cost as much as readable text.** Below 40% zoom
  (`DETAIL_SCALE`, text under 6 pixels) blocks are painted on the canvas:
  outline, heading, selection, and a bar per word of each row in its token
  colour. Clicks, drags and the context menu hit-test the layout
  (`Graph::hit`) instead of per-row listeners, at every zoom; the heading
  still has no menu.
- **Rows held state forever.** The graph's text selection kept a run (an
  entity) for every row ever drawn in the function; `retain_drawn` keeps
  those on screen and any holding the selection. `linked_text` registers
  its copy callback once per run, not per frame. Block titles and link
  ranges are computed by the layout, off the GUI thread.

Release build with frame pointers, fakeland 1400×900 at 60 Hz, client time
p50 / p99, each a 4 s pan out and back, HEAD (a4431b8) against this change
on the same machine:

| View | HEAD | Now |
|---|---|---|
| `wide` (3 switches × 120 cases, 367 blocks), fit 15% | 9.7 / 16.5 ms, 55 fps | 5.2 / 7.2 ms, 60 fps |
| `wide`, 64% | 8.2 / 12.1 ms | 6.9 / 10.9 ms |
| `wide`, 111% | 7.0 / 9.7 ms | 5.8 / 7.8 ms |
| `sqlite3VdbeExec` (`/usr/bin/sqlite3`, Fedora 3.53.4, 42 KiB), fit 15% | 9.3 / 13.5 ms, dips to 30 fps | 4.0 / 8.0 ms, 60 fps |

A frame of this window with nothing in the graph costs 3.3-3.8 ms; the
rest at readable zoom is GPUI's layout and paint of about five elements
per row (perf: `Div::prepaint`, `BoundsTree::insert`, memmove in
`Window::draw`), not Kirin code. Plain `StyledText` instead of selectable
text measured the same. Checked by hand in both modes: click, Shift and
drag selection within a block, heading selects the block, right-click
menus on rows and none on headings. Fixtures, scripts (`bench.sh`,
`sqfit.sh`, `z45.sh`) and screenshots: `target/ui/graph-perf/`
(`wide` SHA256 `250e1729e0df…`, `sqlite3` `d1f24150af0f…`). Workspace
tests: 428 passed, 49 ignored; formatting and Clippy with warnings denied.

Seen on the way, not changed: decompiling a 12,500-instruction function
held a foreground engine slot for minutes, so background decoding waited
and the function had no blocks (no graph); closing the Decompiler did not
stop the forked child.
