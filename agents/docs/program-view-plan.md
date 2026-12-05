# Program view work plan

The active goal is to make the program view useful for reverse engineering: syntax highlighting, context menus, navigation commands, function and reference labels, and actual byte display. This replaces the earlier pause on functionality. The comparison is a workflow baseline, not a promise to reproduce every feature of another product.

## Comparison and implementation requirements

| Workflow | Reference behavior | Kirin work |
| --- | --- | --- |
| Read code and bytes | Ghidra combines address, bytes, instruction and annotation fields. Binary Ninja provides linear/graph and hex views. IDA provides a disassembly view and hex dumps. | Retain mapped bytes independently of decoding; display byte columns and a complete raw-byte presentation, with explicit unavailable/unmapped states. |
| Read meaning | Listings distinguish instructions, operands, symbols and comments. | Theme-aware token colors for mnemonics, registers, constants, addresses, labels and comments; preserve readable selected text. |
| Navigate | Address/name jumps, operand following and history are central workflows in all three tools. | Dedicated Go To; follow the selected target; next/previous function and block; function start; Back/Forward. Make commands available through keyboard, menus and command search. |
| Trace references | Ghidra has inline XRef fields. Binary Ninja offers dynamic and pinned reference panes. IDA exposes incoming references through X and jump actions. | Indexed incoming/outgoing references, inline counts and navigable labels, explicit source/target addresses, and a reference chooser. Distinguish branch, call and data references when the engine supplies them. |
| Act at the cursor | Context menus expose operations on the selected item or operand. | Right-click captures the source view and location; offer copy address/bytes/text, follow target, references, rename and comment. Disable unavailable actions with an explanation. |
| Select and inspect | Listing selections support copying and inspecting content. | Character/byte-range selection, accurate copy formats, horizontal overflow, column controls, and byte/ASCII inspection without silently truncating data. |
| Label and annotate | Function/symbol names, comments and references supply context around instructions. | Use user labels as labels rather than appending a `[user: ...]` marker; show function/block boundaries, symbolic targets, comments and reference summaries. Preserve original engine facts separately. |

The forward plan for annotation workflow (byte cursor, annotation keys, editable functions, branch arrows, groundwork for types) is [program-view-roadmap.md](program-view-roadmap.md).

Sources reviewed on 2026-11-26: [Ghidra introductory guide](https://ghidra.re/ghidra_docs/GhidraClass/Beginner/Introduction_to_Ghidra_Student_Guide.html), [Binary Ninja user guide](https://docs.binary.ninja/guide/), [IDA basic usage](https://docs.hex-rays.com/getting-started/basic-usage).

## Sequence and boundaries

1. Byte backing and presentation. Domain owns virtual-memory reads and explicit unavailable bytes; the object-container adapter supplies mapped file contents and zero-filled tails. Desktop does not read binary files during rendering.
2. Semantic listing presentation. Application code owns tokenization, effective labels and reference indexing; GPUI owns layout, colors and interaction.
3. Context actions and navigation. Actions capture a program source and location and share application operations across menus and shortcuts. Preserve independent per-view histories.
4. Rich selection, full raw-byte presentation, reference chooser and column controls. Keep large images virtualized and move expensive work off the UI thread.
5. Verify code/data/undefined/unmapped locations, sparse images, large functions, narrow layouts, dark/light themes, split views, restoration, and real Kuna output.

## Current progress

- Mapped file bytes and implicit zero-filled tails are retained independently of instruction decoding. Unavailable data remains distinct from zero fill; old cached snapshots can only supply bytes they actually retained.
- The linear listing shows all bytes of unclassified spans in virtualized rows of up to 16 bytes, with ASCII and explicit unavailable-content counts. Instructions and defined data show up to six bytes with an ellipsis for longer objects. Unknown bytes are `??`. A virtualized byte inspector provides complete hex/ASCII contents and range copying for every object type. Preferences controls byte/comment/minimap visibility. Horizontal scrolling and viewport restoration are implemented; character selection still has the virtualization limitation documented below.
- Shared theme-aware assembly highlighting now covers the linear listing and graph, including mnemonics, x86/ARM-family registers, numbers, strings, punctuation, symbols and comments. Function headings and data literals also use syntax styles. Unknown architectures retain ordinary symbol tokens.
- Linear and Graph have shared context menus capturing the clicked source/address: follow target, function start, Back/Forward, copy address/bytes/text, rename and comment. Unmapped locations expose only address copying.
- Function start, next/previous function, next/previous block, follow target and history are available through Navigate and command search, alongside program-view shortcuts. Block destinations use analysis facts independently of graph layout. User names now replace function/data display names in the listing, breadcrumb, Explorer and Context, and name graph block headers. Other named linear locations display an inline label. Dedicated Go To resolves addresses, engine/user symbols and offsets. Exact direct operands use symbolic names; indexed references have a searchable chooser, incoming counts, and semantic call/branch/read/write kinds. Character selection works on visible Linear/Graph text, including word selection and ordered copying. Selection across virtualization remains open. Graph interior labels are implemented. Data references currently cover explicit RAM varnodes; computed addresses and indirect accesses remain a coverage limitation. This document does not establish completion of the active goal.

Validation for the byte foundation:

- 35 workspace tests pass. The memory test covers initialized bytes, implicit zero fill, gaps, unavailable bytes, decoded-data fallback, invalid lengths and overflow.
- Both opt-in Kuna live tests pass. The real-binary test compares each retained block with its file-offset range and checks decoded instruction bytes against virtual-memory reads.
- `target/ui/program-bytes-real.png` shows the byte column for the real ELF fixture. Warnings-denied workspace Clippy and formatting pass.

Validation for syntax highlighting:

- Three application tests verify architecture-dependent registers, numeric and memory operands, preserved whitespace, UTF-8 byte ranges, escaped strings and comments. This is presentation tokenization, not a replacement instruction decoder or inferred reference engine.
- `syntax-linear-dark.png` and `syntax-graph-light.png` verify instruction colors and selection readability in the two presentations. `syntax-data-dark.png` verifies function/data labels and a string literal. Colors come from the toolkit's active syntax theme; syntax does not override row selection backgrounds.
- All 38 workspace tests pass; the two engine tests were skipped in this run and passed during byte-backing validation. Build, focused tokenizer tests, formatting and warnings-denied workspace Clippy pass.

Validation for context menus:

- `context-graph.png` and `program-context-menu.png` show the shared actions at the call instruction. Menu chrome uses the UI font while listing and graph text remain monospace; the first linear capture predates that font correction.
- `context-copy-bytes.clipboard.txt` is exactly `e8 32 00 00 00`, read from the isolated compositor clipboard after Copy bytes. No source bytes are synthesized when unavailable. Whole-object copies above 64 KiB are explicitly disabled pending range-copy support.
- `context-follow-target.png` follows the call to helper at 0x1040. The saved history has one Back entry containing the prior viewport and clicked 0x1009 selection. `context-rename.png` opens the existing durable annotation editor at 0x1009 without changing project data.
- `context-unmapped.png` checks the restricted menu for an unmapped gap; `context-unavailable-bytes.png` checks disabled byte copying in the sample's undecoded area.
- Build, formatting and warnings-denied workspace Clippy pass. The headless harness now supports right-click gestures and optional private-clipboard capture.

Validation for structural navigation:

- Four focused program-view tests pass, including address ordering independent of engine vector order, function interiors, data locations, unavailable destinations, unmapped targets and history restoration.
- `navigation-next-function.png` verifies Ctrl+Alt+Down from main to helper, with selection and Context updated. `navigation-menu.png` verifies available and disabled commands at the initial function entry.
- Function start uses Alt+Home; next/previous function use Ctrl+Alt+Down/Up. Existing Alt+Down/Up block shortcuts now work without waiting for graph layout.
- Build, formatting and warnings-denied workspace Clippy pass. Context menus now explicitly disable unmapped direct targets.

Validation for unclassified byte rows:

- The byte formatter test covers printable ASCII, spaces, nonprinting bytes, implicit zero fill, unavailable bytes, partial rows, overflow and bounded row length.
- `unclassified-real-bytes.png` displays actual ELF header bytes at 0x400000, ASCII, and partial rows around defined data and a mapped-region boundary. There are no ellipses in unclassified rows.
- `unclassified-sample-bytes.png` distinguishes unavailable fixture contents from unclassified but available bytes. Selection and mapped/unmapped distinctions remain visible.
- Build, formatting and warnings-denied workspace Clippy pass. Narrow-view overflow and long defined objects remain open work.

Validation for effective labels:

- User names resolve before exact engine function/data names through the application layer. Engine records remain unchanged. Explorer filters accept original analysis names as well as displayed user names, and function tooltips retain the analysis name.
- All 22 application tests pass. The annotation test now checks name precedence, no accidental inheritance by interior addresses, data fallback, original-name filtering and unchanged engine facts.
- `effective-label-linear.png` and `effective-label-graph.png` show checked_entry consistently in the function heading, breadcrumb, Explorer, Context and entry block header, without the former [user: ...] suffix.
- Build, formatting and warnings-denied workspace Clippy pass. Graph instruction labels away from block boundaries, symbolic operands and reference labels still need work.

Validation for indexed direct references:

- Each program view builds an immutable incoming/outgoing reference index, shared with retained panel contexts and duplicated views. Context uses indexed counts and a virtualized reference list. References show direction, endpoint address, effective function name/offset and instruction mnemonic; unmapped destinations are visible but disabled.
- All 23 application tests pass. The reference-index test covers direction, sorted multiple callers, a self-reference and an unmapped target. Existing retained/pinned-context tests still pass.
- `references-incoming.png` shows helper's caller as checked_entry+0x9 at 0x1009. `references-follow-outgoing.png` verifies following the call's outgoing reference selects helper at 0x1040. `references-outgoing.png` predates the final two-line row layout.
- Build, formatting and warnings-denied workspace Clippy pass. The current index contains existing direct instruction targets only; data-reference extraction, explicit reference kinds, inline counts and the keyboard chooser remain open.

Validation for inline xrefs and the reference chooser:

- Linear function headings and referenced instruction/data locations show incoming Xrefs counts without duplicating the function-entry count on its instruction.
- Clicking a count, pressing X in Linear/Graph, selecting References in the context menu, or invoking Show references opens a searchable incoming/outgoing chooser. It captures the original view and analysis snapshot; following an entry navigates that view and restores its focus.
- `reference-chooser.png` and `reference-chooser-follow.png` verify X then Return follows the call at 0x1009 to helper at 0x1040.
- `reference-chooser-filter.png` opens helper's inline count and filters by the caller's user name. `reference-chooser-filter-follow.png` verifies Return selects the caller at 0x1009.
- Build and warnings-denied workspace Clippy pass; the final placeholder adjustment was rebuilt. Multi-result filtering, split-source retention, context-menu invocation and graph invocation still need dedicated UI verification.

Validation for symbolic operands:

- Linear, Graph, Context and Copy instruction resolve exact direct operands to effective labels or function-plus-offset names. Replacement requires the entire engine operand to match its reported target address or original symbol; indirect expressions, multiple operands, mismatched addresses and targets without metadata remain unchanged.
- Graph layout measures displayed operands and named headers. Its cache key includes the annotation revision so label edits invalidate obsolete widths; asynchronous results retain the existing stale-result checks.
- All 24 application tests pass. Symbol tests cover function/data labels, interior offsets, absent/mismatched targets, complex operands, unknown addresses and unchanged analysis text. Annotation tests cover user-name precedence in operands.
- `symbolic-operands-linear.png` and `symbolic-operands-graph.png` show the branch to checked_entry+0x12, with matching Context text and adequate graph width. Build, formatting and warnings-denied workspace Clippy pass.
- Operand-level selection, multiple-operand reference metadata and graph labels on interior instructions still need work.

Validation for raw-byte inspection:

- (Removed 2026-11-28; the byte inspector was withdrawn until it is reworked.) Inspect bytes (Ctrl+H in a program view, command search, Navigate or context menu) opens a virtualized hex/ASCII inspector for the entire containing memory region. It ignores analysis object boundaries, highlights the selected byte, and retains its originating view. A double-click navigates that view to the row address.
- Rows adapt to 16/8/4 bytes at narrower window sizes (two for very narrow 64-bit address displays), retaining every byte and re-revealing the selected address on column changes. Short regions use a shorter dialog.
- `raw-bytes-real.png` verifies actual instruction bytes across object boundaries; it predates the short-region height reduction. `raw-bytes-defined-string.png` shows the full defined string across two rows, including bytes omitted from its listing preview. `raw-bytes-small.png` verifies a resize to 360 × 400 and four-byte rows with unavailable fixture bytes explicitly marked.
- Build, formatting and warnings-denied workspace Clippy pass. Existing byte-formatter tests cover byte semantics; byte/range selection and copying, direct address input within the inspector, and double-click navigation verification remain open.

Validation for byte-range selection and copy:

- The raw inspector now owns a byte selection: click starts a selection, Shift-click extends it, and dragging updates its endpoint. Copy hex (Ctrl+C) captures that range and reads it on a background worker. Any unavailable byte rejects the entire copy, leaving clipboard contents unchanged. Copies above 16 MiB report an explicit size limit.
- Go to selection replaces row double-click navigation, returning to the exact cursor byte in the originating view. It does not publish intermediate drag selections into the main program view.
- Two focused byte tests pass, covering reverse ranges, anchor reset, inclusive endpoints, exact hex values, missing bytes, overflow and the copy size bound, alongside existing ASCII/zero-fill coverage.
- `byte-range-copy.clipboard.txt` is exactly `e8 32 00 00 00`, captured after dragging across 0x1009–0x100d. `byte-range-unavailable.png` reports the missing 0x1013 byte for a mixed known/unknown selection. `byte-selection-navigation.png` verifies returning to 0x100e.
- Build and warnings-denied workspace Clippy pass. The private headless harness supports dragging after keyboard actions. Keyboard range movement, ASCII-column selection, drag auto-scroll, text-copy formats and direct address input remain open.

Validation for keyboard and ASCII byte selection:

- Left/Right move one byte; Up/Down move one displayed row. Shift extends the existing anchor, and keyboard movement reveals the cursor. Movement clamps to the mapped region, including a partial final row.
- Hex and ASCII cells now share pointer selection and highlighting. ASCII placeholders remain display-only; copying reads the selected underlying bytes.
- Three focused byte tests pass, adding forward/backward clamping, anchor preservation/reset and high-address overflow coverage.
- `byte-keyboard-range.clipboard.txt` and `byte-ascii-range.clipboard.txt` both contain exactly `e8 32 00 00 00`, obtained respectively through Shift+Right/Ctrl+C and an ASCII drag/Copy hex. Corresponding screenshots verify synchronized highlights.
- Build and warnings-denied workspace Clippy pass. Drag auto-scroll, direct address input and additional copy formats remain open.

Validation for dedicated Go To (historical: Go to was merged into the finder
on 2026-11-28; G opens Find in program, which resolves the same expressions):

- G in a program view, Navigate, or command search opens Go to address or symbol. It accepts hexadecimal addresses, exact case-sensitive engine/user symbols, symbol-plus/minus-hex offsets, and relative offsets from the captured selection. Explicit 0x syntax disambiguates numeric-looking symbols. Duplicate names require an address.
- Resolution rejects unmapped destinations and overflow without navigation. The form retains its originating view and closes on a successful jump; ordinary view history records the jump.
- All 27 application tests pass, including exact matches, relative offsets, names containing operators, ambiguous symbols, overflow, unmapped addresses and user labels while retaining original engine names.
- `goto-user-offset.png` verifies checked_entry+12 reaches 0x1012. `goto-unmapped.png` verifies an unmapped 0x1800 reports an error and retains the selection. Build, formatting and warnings-denied workspace Clippy pass.
- The raw inspector still needs its own address input using this shared resolver; Go To currently navigates the program view.

Validation for inspector address input:

- Ctrl+L focuses an address/symbol field in the byte inspector. Enter or Go resolves through the shared Go To parser, switches the containing region, resets the byte range and reveals the destination. Relative offsets use the current inspector cursor. The input has its own key context so editing/copying text does not move or copy the byte selection.
- `byte-inspector-goto-region.png` jumps from the call at 0x1009 to greeting in .rodata at 0x2000. The dialog title and bytes change while the program selection and Context remain at 0x1009. Go to selection remains the explicit operation for updating the source view.
- Build and warnings-denied workspace Clippy pass. The preceding UI request is recorded in agents/docs/ui-review.md; program views are now closable again.

Validation for UTF-8 copying:

- Copy UTF-8 decodes the exact selected bytes on the background worker. It preserves valid Unicode and control bytes; an invalid sequence reports its virtual address and leaves the clipboard unchanged. Copy hex remains available for arbitrary binary contents. Both formats share unavailable-byte checks and the explicit 16-MiB limit.
- Four focused byte tests pass, adding multibyte text, newline/tab/NUL preservation, partial sequences, invalid bytes and unavailable contents.
- `byte-utf8-copy.clipboard.txt` is exactly `Hello, Kirin!`. `byte-utf8-invalid.png` shows the error for the call's e8 byte; its clipboard capture remains the prior hex string `e8`.
- Build, formatting and warnings-denied workspace Clippy pass.

Validation for reference kinds:

- Kuna's p-code-derived Call, Branch and ConditionalBranch classifications are retained on instructions and propagated into the immutable reference index. Context and the chooser show these semantic kinds. No mnemonic-based inference is used; snapshots lacking kind metadata remain Unknown and display Direct target with the original mnemonic.
- Workspace tests pass. Both opt-in Kuna live tests pass, including assertions that the real fixture's helper call and conditional branch retain their kinds. Two focused reference tests verify indexed kinds and deserializing snapshots without kind metadata.
- `reference-kind-branch.png` shows a conditional branch in the chooser; `reference-kind-call.png` shows a call in Context. Build, formatting and warnings-denied workspace Clippy pass.
- Data references still require an engine-backed extraction path; this change classifies the existing direct control-flow references only.

Validation for direct memory references:

- Explicit RAM inputs and outputs in Kuna p-code supply Read and Write references during the existing analysis pass. Control-flow targets are excluded from memory reads, duplicate accesses are deduplicated, and constants are not assumed to be pointers. The immutable reference index exposes these through Context, inline counts and the chooser.
- Workspace tests and both opt-in live Kuna tests pass. New tests cover read/write indexing in both directions, duplicate accesses, control targets, and constants. The live fixture verifies a read from its string and a write to mapped storage. Build and warnings-denied workspace Clippy pass.
- `memory-reference-chooser.png` shows a Read from 0x401007 to the real fixture's string at 0x400158.
- Pointer construction such as LEA, register-derived addresses and relocated pointers remain outside this extraction path. Cached snapshots without memory-reference metadata retain their previous coverage.

Validation for graph instruction annotations:

- Graph layout now retains rendered instruction lines, interior labels and comment previews in its immutable geometry. Label rows contribute to block height; rendered text contributes to width. The existing annotation-revision cache key invalidates this geometry after edits. Labels support selection and the shared context menu.
- Reveal uses each instruction's recorded vertical offset and accepts addresses inside its byte range. Selection highlights the containing instruction. Three graph tests pass, covering annotated size/offset changes, comment tokens, interior-byte reveal, visible-row stability and cyclic edge routing.
- `graph-annotations/interior-label.png` verifies prepare_frame inside the entry block and its comment, with adequate space and separated successor blocks. The capture uses an isolated project fixture and Fit function after restoring an older camera.
- Workspace tests and warnings-denied Clippy pass. Full comments remain available through Context and the editor; the graph uses the shared one-line preview.

Reference interaction update:

- The reference chooser now uses a toolkit non-modal popover anchored below the originating program toolbar. It retains search and keyboard confirmation, closes with Escape or an outside click, and does not dim or block other views. This supersedes the earlier dialog behavior. Each program panel owns its transient chooser and captured context.
- Enter, Navigate/command search, context menus and instruction double-clicks follow analyzed memory destinations as well as control-flow targets. Multiple distinct destinations open a target-only chooser; read and write accesses to the same address count as one destination. Interior instruction-byte selections resolve through the containing instruction.
- All 33 application tests pass, including duplicate read/write destinations, instruction interiors, non-reference locations, ambiguity and navigation history. Build, formatting and warnings-denied workspace Clippy pass.
- `xref-popover.png`, `xref-popover-follow.png` and `xref-popover-dismiss.png` verify the unshaded popup, following its reference, and selecting an underlying instruction with one outside click. Multi-destination popup filtering and split-view retention still need dedicated UI verification.

Verification of multiple destinations:

- An isolated synthetic analysis snapshot under `target/ui/reference-multiple` adds read/write destinations to a real instruction. `chooser.png` shows three distinct targets from four references, including a disabled unmapped target. `filter-follow.png` filters to helper and confirms navigation to 0x401020; the saved session records that destination. This tests chooser behavior, not new engine extraction coverage.

Preferences and listing visibility:

- A separate Preferences window uses GPUI Kit Settings, SettingPage, SettingGroup and typed switch fields, including toolkit search and reset controls. Ctrl+, Edit → Preferences and command search open it. An existing live window is reactivated; closing it leaves the workspace open.
- Application preferences own visibility of linear byte previews, comment previews and the minimap. All open program panels observe the same settings. Unclassified rows retain their raw bytes as primary content; disabling the minimap uses the toolkit scrollbar instead. Settings persist outside projects at XDG_CONFIG_HOME/kirin/preferences.json (falling back to ~/.config). Saves use the existing serialized background writer; failures are shown in the preferences window.
- `preferences-check/changed.png` verifies immediate byte/minimap changes. Its saved configuration contains both false values. `preferences-check/reopened-closed.png` verifies those choices after a fresh process and closing only Preferences. The headless harness now isolates XDG_CONFIG_HOME as well as runtime/state/cache/data.
- Workspace tests, build and warnings-denied Clippy pass. Horizontal listing overflow and text selection remain open work.

Theme system (requested during program-view work):

- Preferences → Appearance now selects persistent named themes or Follow system. Five starter palettes cover Catppuccin Mocha/Latte, Tokyo Night, Gruvbox Dark and One Dark. Native GPUI Kit theme sets load from the user configuration themes directory; Reload themes rebuilds the catalog. Missing selections use a visible Default Dark fallback without losing their saved name.
- Omitted colors and syntax entries inherit the appropriate defaults. Invalid colors, empty sets, invalid modes and duplicate names report errors. Three tests cover parsing, inheritance, deterministic collision handling and removal on reload. Workspace tests and warnings-denied Clippy pass.
- Private headless captures under target/ui/themes verify all five palettes, changing Mocha to Latte in Preferences with persisted selection, fixed Tokyo Night surviving a system appearance change, and a valid custom theme loading alongside an invalid file with a visible error. Authoring instructions and palette sources are in agents/docs/themes.md.

Linear horizontal scrolling:

- Linear rows no longer ellipsize assembly/labels or their existing one-line comment previews. The virtualized list uses the toolkit's horizontal scrolling and scrollbar. A conservative width hint is computed on a background worker and cached by analysis/annotation revision and comment visibility; it scans semantic records without expanding sparse byte rows. Byte visibility and font size adjust the resulting extent.
- Horizontal position is part of the saved viewport and navigation history. New jumps reveal the address column; Back restores the prior horizontal position. Restoration waits until layout has established scroll bounds, avoiding first-frame clamping.
- `linear-horizontal-saved.png` and `linear-horizontal-restored.png` verify a 460-pixel offset survives a fresh process; both session artifacts record 460. The narrow 900 × 650 capture exposes complete unavailable-byte descriptions. A sparse 1-TiB test checks bounded width work and wide Unicode labels. Navigation tests check horizontal reset and history restoration. Workspace tests and warnings-denied Clippy pass.
- Widths are conservative rather than exact glyph extents. Full multiline comments remain available in Context/the editor; listing comment previews remain bounded. Character/operand selection remains open work.

Byte inspector keyboard boundaries and paging:

- Home/End select the first/last byte in the displayed row; Ctrl+Home/End select the region boundaries. Page Up/Down move by the visible row count minus one, retaining one row of context and scrolling the viewport with the cursor. Shift extends the existing anchor for all of these actions. Input controls retain their own editing shortcuts.
- Five byte tests pass. New coverage includes unaligned region starts, partial final rows, anchor preservation, page clamping and overflow-safe movement. Build, formatting and warnings-denied workspace Clippy pass.
- `byte-boundary-copy.png` uses Ctrl+Home, Shift+End and Ctrl+C; its private clipboard contents exactly match all 16 backing bytes at 0x401000–0x40100f. `byte-region-end.png` reaches the final 0x40102c byte (before the subsequent singular-byte label polish). `byte-page-down.png` verifies a 19-row page to 0x401130 in the large fixture, with the viewport advancing to that row.
- Drag auto-scroll and listing character/operand selection remain open.

Byte inspector drag auto-scroll:

- Holding a byte selection near or beyond either vertical edge advances the viewport on a 50-ms timer, one to four rows per tick. It preserves the anchor and byte column, clamps to the mapped region, and cancels on release (including outside the grid), focus loss, or view destruction. A bounds canvas sits behind the interactive rows so it does not intercept cell input.
- Private headless captures `byte-drag-down.png` and `byte-drag-up.png` verify hex/ASCII drags beyond the initial viewport; `byte-drag-region-end.png` verifies the final partial row remains at 0x402390. The five application byte tests pass. Listing character/operand selection remains open.

Decompiler failure investigation and pane rework:

- Kuna 1.1007 returns structured warnings with kind, message, line and address. Kirin incorrectly deserialized these as strings, rejecting otherwise successful decompilations. Before the fix, 19 of the 25 largest functions in /usr/bin/ab failed parsing. All 25 pass after the fix, including its 710-line main. Diagnostics retain their locations in the displayed text. A regression test covers the actual response shape with located and unlocated warnings.
- Initial decoding of /usr/bin/ls and /usr/bin/bash also failed when the 64-KiB budget cut through an instruction. The adapter now accepts Kuna's documented partial JSON only for exit code 1 with truncated=true, stop_reason=decode_error, and a structured decode error. Instructions still undergo the existing byte/range validation; the stop is reported and remaining memory stays undecoded. Other process failures still fail. Regression tests cover preservation and rejection. The 25 largest functions in each of ls and bash now decompile through Kirin's adapter; `decompiler-bash-validation.txt` records the bash results.
- The visible pane/command name is Decompiler. Existing internal identifiers remain stable for session restoration. New panes and Reset Layout place it in the central tab area. Saved placements remain intact. The editor has no inset frame, uses line numbers and horizontal scrolling, and gets most of the pane height. A compact toolbar provides refresh, mapped instructions, Find and Copy Function.
- C, Rust and Go Tree-sitter backends are now enabled; previously the editor named a language but the build included no parser. The adapter retains Kuna's output language and selects the matching editor grammar. `decompiler-search.png` verifies C highlighting and searching apr_getopt in the large main function. `decompiler-copy.clipboard.txt` matches Kuna's full 26,804-character, 710-line output exactly.
- Warnings use a small toolbar icon and a bounded, scrollable non-modal popover. There is no permanent warning list or warning-count row. The popover closes when the function changes. `decompiler-warning-popover.png` verifies all 44 warnings are available; `decompiler-warning-dismiss.png` verifies Escape and the light theme.
- Choosing a mapped instruction asks the workspace to reveal and focus the originating Program tab. `decompiler-follow-instruction.png` and its session verify navigation from main's apr_getopt line to 0x7247 and activation of the source tab. Source binding remains explicit; no unrelated program is substituted.

Selectable listing text:

- Linear assembly/data text, inline labels, annotation previews and graph instruction text now use the toolkit SelectableText with the same syntax styles. A translucent primary-colored selection overlay remains visible on the selected instruction row. Selecting text still updates the program address and Context.
- `linear-select-operand.png` and `graph-select-operand.png` verify dragging exactly helper in each view; both private clipboard artifacts contain exactly helper. Per-row allocation remains limited to rendered rows.
- Text double-click is reserved for toolkit word selection. Address-field double-click follows the instruction target; Enter remains available. The current harness's repeated-click spacing did not trigger double-click, so dedicated word/address double-click verification remains open. Cross-virtualization selection/copy and multi-row behavior still need an audit before claiming complete rich selection support.

Listing selection audit:

- Added explicit double-click and post-drag scroll input to the private Wayland harness. `linear-double-word.png` and `graph-double-word.png` copy exactly `helper`; `linear-double-address.png` follows the call at 0x1009 to 0x1040.
- Multi-row copying exposed unstable order: independent selectable runs all used document order zero. Linear runs now use row/column order and graph instruction runs use address order. `linear-multirow-copy-fixed.png` copies mov, test, nop, je, call in listing order, verified against its clipboard artifact. Build and warnings-denied workspace Clippy pass.
- Offscreen selection is NOT complete. Selecting instructions in `/usr/bin/ab`, scrolling them out of the virtualized viewport, then copying leaves the clipboard empty (`linear-copy-offscreen.png`; the capture harness reports `Nothing is copied`). Retaining selection handles alone also fails: toolkit `stale_participants`/`endpoint_departed` deliberately clears a gesture when its rendered endpoints leave the tree. That ineffective cache was removed. A persistent document participant with stable row/text endpoints and copy projection is needed; retaining every rendered row or disabling virtualization is not an acceptable fix.

Graph references and independent split views:

- `reference-graph-split-popover.png` opens X on the graph call at 0x1009 and shows the outgoing Call to helper, with another program view active before invocation. `reference-graph-split-follow.png` confirms the reference in the originating Graph pane. Its saved session has source panel 2 at 0x1040 with exactly one history entry at 0x1009; panel 100 retains 0x1040 and an empty history.
- `reference-graph-split-dismiss.png` clicks the other program's 0x1045 instruction while that chooser is open. The popup closes, panel 100 selects 0x1045, and panel 2 remains at 0x1009. Neither history changes. Saved-session assertions and screenshots verify both behaviors. Source retention is through the captured weak panel handle, not a lookup of the currently active panel; switching panes dismisses this transient chooser.
- The early progress summary now reflects implemented visibility controls, horizontal scrolling and graph labels. Virtualized character selection remains incomplete, as does computed/indirect data-reference coverage. This audit does not mark the program-view goal complete.

Address-formation references:

- Direct x86 LEA instructions now retain an Address reference from Kuna's constant-to-register p-code COPY. Address formation is distinct from a memory read/write. The adapter requires x86 architecture and LEA semantics; ordinary MOV immediates, register-dependent LEA expressions and unknown architectures do not produce guessed pointer references.
- A regression uses the actual `/usr/bin/ab` LEA shape and checks rejection cases. The real ELF fixture now forms the greeting address before reading it; the live adapter test checks both Address and Read references to that string. All workspace tests, both opt-in engine tests, build, formatting and warnings-denied Clippy pass.
- `address-reference-popover.png` shows Address at the fixture's entry. `address-reference-follow.png` verifies Enter reaches the string at 0x400190 and its incoming count includes Address and Read. Existing cached analyses need reopening to acquire newly extracted references.
- General LOAD/STORE constant evaluation remains incomplete. Their first input is a compiler-generated address-space ID and addressable units may exceed one byte ([official p-code operation reference](https://ghidra.re/ghidra_docs/languages/html/pcodedescription.html)). The current wire payload does not provide the ID-to-space/unit mapping. Hardcoding the observed x86 ID 3 as universally RAM would be incorrect. Register-dependent addresses also require analysis beyond the instruction-local facts currently retained.

Retaining completed text selections while scrolling:

- Linear listing text now uses a desktop-owned selection adapter over toolkit text layout and window selection. It registers selected offscreen runs from a persistent listing canvas, retains their exact last painted character projection for Copy, and redraws that range when rows return. Unselected offscreen runs are discarded; analysis/annotation revisions and comment-visibility changes reset the retained document. The listing remains virtualized.
- `linear-copy-offscreen-exact.png`, `linear-copy-reverse-exact.png`, and `linear-copy-returned-exact.png` select five instructions in `/usr/bin/ab`. Each clipboard file matches `linear-copy-retained-baseline.clipboard.txt` byte-for-byte, including the partial final operand ending at `0x`. Earlier registration-only experiments incorrectly expanded that operand and are superseded by these captures.
- `linear-persistent-word.png` still copies exactly `helper`. `linear-copy-replaced.png` starts a new word selection after scrolling and copies only `MOV`, proving the old retained selection is cleared. Build, formatting and warnings-denied workspace Clippy pass.
- This closes the demonstrated loss of a completed selection when scrolling it offscreen. Extending an active selection through newly virtualized rows (including fast scrolling that skips rows), cross-pane isolation, and large-selection copy bounds still require verification before claiming complete rich selection support.

Split-pane character selection audit:

- `selection-cross-pane-hit.png` reproduces a drag from the left listing's push at 0x1000 into the right listing's ret at 0x1045. Its clipboard contains `push rbp`, `mov rbp, rsp`, `mov eax, 42`, and `ret`: independent program documents currently participate in the same window selection. This is an outstanding isolation defect, not intended cross-document selection.
- Assigning per-pane `TextSelectionScopeId` values and activating the pane scope on mouse-down breaks ordinary word selection. GPUI Component's WindowState RootPlugin::prepare unconditionally restores its dialog/sheet/default scope each frame, clearing the application scope. That ineffective change was removed; the existing exact offscreen-copy fix remains intact. Resolving document isolation requires a mechanism compatible with the root's modal scope, not repeatedly overriding it.

Split-pane selection isolation:

- Linear and Graph instruction text now share the retained selection adapter. Each program document tracks its participant identities; only a gesture anchored in that document can paint character highlights or contribute text to Copy. Copy callbacks hold weak references to their owner, avoiding a state/handle callback cycle. Toolkit window/dialog scopes remain unchanged.
- `selection-cross-pane-owned.png` repeats the failing left-to-right drag and copies only `push rbp` and `mov rbp, rsp`. `selection-cross-pane-right-owned.png` starts in the right pane and copies only its `mov eax, 42`. Clipboard assertions check exact whitespace and screenshots verify the neighboring pane has no character highlight.
- `graph-owned-word.png` still copies exactly `helper`; `linear-copy-owned-offscreen.clipboard.txt` still matches the earlier partial-operand baseline byte-for-byte. Build, formatting and warnings-denied workspace Clippy pass. Active extension through newly virtualized rows and large-selection bounds remain unaudited.

Incremental known-function decoding:

- Selecting a known function with missing instructions schedules decoding off the UI thread. Work is serialized per image, and open program panes adopt the newer snapshot while preserving their navigation. A spinner indicates progress; failures go to analysis diagnostics.
- The adapter verifies the source hash before and after decoding, validates returned bytes against the loaded image, rejects noncontiguous responses, and rebuilds only the requested function's CFG. Existing instructions outside the decoded range and other functions' CFGs are preserved. Cancellation and changed-input rejection are covered by the live test.
- The third opt-in Kuna test builds a function beyond 70,000 bytes of padding and verifies incremental decoding beyond the startup budget. `target/ui/incremental-distant.png` shows that function selected with its MOV and RET instructions, and the analysis cache contains revision 2 with both instructions and its block. Cache failures are reported rather than silently losing persistence.
- This does not yet implement arbitrary-range manual disassembly, raw import settings, function creation, undefine, or background discovery. Failed automatic attempts are suppressed for the current session; an explicit retry command remains needed.

Manual disassembly foundation:

- Kuna's adapter now exposes `decode_range`, independent of function metadata. Known-function decoding delegates to it. It validates a nonempty range within one mapped region and refuses to overwrite defined data or split existing instructions. Partial responses retain only complete instructions and cannot erase part of an existing instruction. Affected CFGs are rebuilt only when all required flow facts are available; unrelated functions retain their CFGs.
- The live test removes the distant function record and still decodes its MOV and RET. A second range contains one NOP followed by only the first byte of MOV; decoding retains the NOP and reports the boundary failure without crossing the requested end. Unit tests cover defined-data and existing-instruction conflicts before engine invocation.
- This is an engine API, not an exposed UI command. User classification still needs SQLite-backed assertions, undo/redo, and composition with the replaceable automatic analysis snapshot. Do not store manual intent only in the analysis cache. Raw import settings and function creation remain unimplemented.

Durable classification intent:

- `Knowledge::classify` stores code/undefined ranges as SQLite assertions and records each edit in the existing transaction history. Removing an override restores automatic classification. Range edits split overlapping records, merge adjacent equal classifications within one region, and leave annotation properties intact.
- Application tests cover reopen, undo/redo mixed with annotation edits, interval splitting/merging/removal, stale writes, invalid ranges, and no-op history. These records are not yet composed with the displayed analysis or exposed through commands; that integration remains required.

Classification composition:

- `ClassificationRequest` composes saved code/undefined ranges over a separate automatic snapshot on a worker. It clears overlapping objects before decoding explicit code ranges, removes functions whose entries are explicitly undefined, invalidates affected CFGs, and retains mapped bytes. It never writes the composed result into the automatic cache.
- Tests verify that undefined ranges do not invoke decoding, bytes remain readable, undo recovers the exact baseline, code overrides can replace defined data, adjacent undefined ranges stay undefined, and cancellation leaves the baseline unchanged. Old snapshots lacking independent byte backing are rejected before discarding decoded objects.
- Desktop integration remains outstanding: keep baseline and effective snapshots separate, publish revisions when classifications or undo history change, suppress automatic decoding of explicit undefined ranges, and expose Disassemble/Undefine commands. Composition tests alone do not establish a working manual-disassembly UI.

- Desktop snapshot publication now keeps the automatic baseline in the hub and composes effective views asynchronously after knowledge changes. Results are rejected if their baseline or knowledge revision has changed. Program panes preserve navigation while adopting the result, and automatic function decoding skips functions intersecting explicit classifications. This wiring compiles and the normal listing renders in headless checks, but classification-driven runtime tests and Disassemble/Undefine commands are still outstanding.

Range commands and selection:

- Disassemble (C), Undefine (U) and Restore automatic analysis act immediately on the selection, or on the instruction, data item or listing row at the cursor; there is no address dialog (2026-11-27). Only Define data → Other type… opens a dialog, and it asks for the type alone. (Earlier: dialogs accepted hexadecimal start/exclusive-end addresses.) Reopening a real fixture preserves undefined bytes; Undo restores its instruction and Redo removes it again. Companion contexts are updated with the published snapshot so Explorer follows the change.
- Linear Shift-click and Shift-Up/Down extend a contiguous row selection. Explorer function clicks select the complete function range. Right-click inside a selected range preserves it for the range commands. `function-range-selection.png`, `shift-line-selection.png`, and `function-range-dialog.png` verify highlighting and the helper function's exact 0x1040..0x1046 dialog bounds.
- A command-palette reentrant panel read was found during headless testing and fixed by passing the captured source path into the dialog. One earlier quit-after-capture attempt timed out; subsequent captures tested reopening independently. Function creation, raw import, graph range highlighting, and full classification workflow audits remain outstanding.

- Linear row ranges now update during mouse movement, including when dragging from the address gutter. `selection-held.png` and `text-selection-held.png` were captured before button release and show the live range, selection extent, and character highlights. The headless pointer supports `KIRIN_DRAG_CAPTURE` for this check. Mouse release inside or outside the program pane clears its drag state.
- Graph instruction backgrounds recognize range selection, and Graph Shift-click extends it. Context and status-bar details report the selected extent; Copy selected bytes uses the range rather than only the clicked instruction. Navigation/history/decompiler synchronization clear the Shift-selection anchor. Graph interaction and range-copy clipboard verification remain to be completed.

- `graph-function-range.png` verifies that selecting the main function highlights instructions across all its graph blocks. `range-copy-verified.clipboard.txt` is exactly `b8 2a 00 00 00 c3` after selecting helper and opening its context menu on RET, proving copying retains the full range rather than the clicked instruction.
- Linear row-range dragging now uses a 50 ms edge-scroll timer while its originating pane retains focus and the left button remains held. It extends the logical range into newly visible rows and stops on release inside or outside the pane. `range-edge-held.png` captures the selection before release; the saved session confirms the viewport advanced beyond 0x401000 and retained the extended range. Character-text copying across newly virtualized rows still needs its separate audit.

- Clicking a listing FUNCTION heading selects the complete function range, matching Explorer function clicks. The linked decompiler now resolves every mapped line intersecting the selected address range, with image/address-space checks and exclusive-end handling. `decompiler-range-linked.png` verifies a whole-function selection in `/usr/bin/ab`, including distinct mapped lines and unhighlighted unmapped lines. Domain tests cover sparse mappings, empty ranges, exclusive ends, and foreign images.
- Annotation-only project revisions reuse the classified analysis snapshot when its baseline and code/undefined ranges are unchanged. Classification edits, undo, baseline changes, pending work, and failed results still force recomposition. A focused test checks snapshot identity preservation and invalidation. Publication revisions remain monotonic across failures.

Semantic row copying:

- Ctrl+C copies the active pane's exact character selection when present; otherwise it exports its selected listing range from the model. The context menu exposes Copy selected listing rows for a range, preserving right-click-inside-selection behavior. Exports include addresses, function headings, effective symbols, instructions, data and raw hex/ASCII with unknown bytes retained as `??`.
- Export work is bounded to 4,096 rows and 1 MiB of text. Oversized keyboard copies show a notification and leave the clipboard unchanged; the context command is disabled with an explanation. Sparse spans are rejected before expanding billions of rows.
- `function-rows-copy.png` verifies a full function copied from its heading. `listing-copy-menu-result.clipboard.txt` matches that keyboard export byte-for-byte after right-clicking an interior instruction. `character-copy-shortcut.clipboard.txt` remains exactly `push` after word selection. Focused tests cover the final instruction, shared heading/entry addresses, raw selection bounds, unavailable bytes, foreign images and huge sparse ranges.
- Build and warnings-denied desktop Clippy pass. Active character-selection expansion across virtualization remains a separate outstanding audit.

Active character-selection coverage:

- A held text drag in `/usr/bin/ab` exposed truncated interior mnemonics (`USH` and `EA`) despite those lines being fully selected. The retained adapter now uses the toolkit's full-participant coverage for interior copy text and highlighting, reserving geometric projection for partial endpoints.
- `ab-text-edge-long-held.png` captures a 1.5-second held edge drag after scrolling into new rows. Its clipboard contains 47 consecutive instructions; each interior mnemonic matches the cached analysis, and both endpoints remain partial. `partial-selection-current-check.clipboard.txt` and `partial-selection-retained-check.clipboard.txt` match byte-for-byte before and after scrolling the completed selection offscreen.
- The row edge timer no longer clamps a short, strictly positioned viewport upward when dragging at its bottom. `short-list-edge-fixed.png` verifies the fixture remains at its entry. The harness accepts a bounded `KIRIN_DRAG_HOLD_MS` to exercise held edge scrolling.
- Workspace tests (`selection-coverage-tests.log`), build and warnings-denied desktop Clippy pass. Fast active scrolling that skips entire unpainted row ranges and large character-selection bounds still require verification.

- The row edge timer now extends to the first/last available row even when the viewport cannot scroll farther. It clamps bottom scrolling without reversing direction, skips repeated publications for an unchanged head, and requires actual vertical drag movement before activation. `short-list-final-row.png` and its saved session verify the entire 32-byte fixture selection, including the final RET, with the viewport unchanged at 0x401000. Build and warnings-denied desktop Clippy pass.

Copying across skipped virtualized rows:

- A wheel jump during a held drag reproduced omitted interior rows. `ListingSelection::copy_text` now reconstructs missing interior text runs from the same application-layer `linear::selection_parts` used for displayed text, retaining cached character slices only at the endpoints. Work is bounded by row count and 1 MiB of text.
- `active-skip-complete.clipboard.txt` contains all 201 consecutive instructions from main through 0x758f in `/usr/bin/ab`; every interior mnemonic matches the cached model. The endpoints remain partial (`NDBR64` and `MOV        RSI,`). The harness can inject `KIRIN_DRAG_SCROLL_DELTA` while the button is held.

Context-menu coverage:

- Explorer entries now offer Show in program view, Inspect bytes, References, Copy address/name, Rename and Edit comment. Actions capture the bound source and clicked address. Function navigation selects its full range. Region names are available to Copy name.
- Explorer section headers offer expand/collapse for that section and all sections, respecting the current filter's collapse state. Context reference rows and selection details share the captured-location menu; unavailable navigation is disabled while copying remains available.
- Hex and ASCII cells in the byte inspector offer address, hex and UTF-8 copying and Show in program view. Right-click inside the selection preserves it; outside selects the clicked byte. Byte menus use the UI font, keeping byte text monospace. Minimap actions scroll to selection and persist Hide minimap through preferences. Existing dock-tab menus are retained. Decompiler output was excluded from this change.
- `explorer-menu-copy.clipboard.txt` is exactly `0x1040` even with the program cursor still at main. `explorer-menu-navigate.png` selects helper's six-byte range. `explorer-collapse-all-menu.png` shows all four collapsed sections. `context-reference-menu-visible.png`, `bytes-context-menu.png` and `minimap-context-menu.png` verify menu locations. `menu-minimap-case/hidden.png` and its preferences file verify hiding persists.
- The async byte-copy path reported success but left the compositor clipboard empty when invoked from a dismissed context menu. Small copies now finish in the input callback; `bytes-context-copy-direct.clipboard.txt` is exactly `55 48 89 e5` after right-clicking within that four-byte selection. Context-menu copies above 64 KiB are disabled with an instruction to use the existing toolbar's background path. Large asynchronous copying after menu dismissal remains a toolkit integration issue to investigate; no success claim is made for it.
- Workspace tests (`context-menus-tests.log`), desktop build and warnings-denied Clippy pass.

### Shared program/decompiler selection

- Linked panes now share the program source's address selection. A decompiler text range selects the smallest contiguous span covering all mapped instructions, including the final instruction's bytes; sparse mappings can therefore include intervening instructions. A caret selects a mapped location. Unmapped text retains the current location without retaining an old address range.
- UI ownership identifies the pane making the selection. Incoming program gestures collapse stale decompiler text selections; incoming decompiler gestures clear program character-selection adapters. Mere dock activation does not claim ownership. Pinned, closed, foreign and stale sources cannot publish decompiler selections.
- The owning decompiler preserves exact text selection for Copy and paints no duplicate mapped highlight. An inactive editor/window retains that text highlight through a decoration, used only when the toolkit hides its native selection.
- `shared-decompiler-final.png` verifies multiline selection on `/usr/bin/ab` with a 101-byte program span and exact copied text. `shared-selection-handoff.png` verifies selecting program rows replaces that range with mapped decompiler lines. Application/domain tests (52 total), desktop build and warnings-denied Clippy pass.

### Byte context-menu copy follow-up

- Supersedes the temporary 64-KiB context-menu limit above: large selections prepare in the background while the open menu displays a spinner, then clipboard writes occur synchronously from the Copy action. The existing 16-MiB application limit remains. The menu is attached to the persistent byte grid so virtualized row recycling cannot lose the trigger.
- `bytes-large-stable-menu.clipboard.txt` matches all 70,057 source bytes exactly (210,170 hex-text characters). `bytes-large-stable-menu.png` verifies the selected extent and successful copy.

### Direct decompiler annotation editing: groundwork

- The interaction contract is recorded in `ui-specification.md`: direct typing in names/comments, protected generated code, retained failed drafts, commit/cancel behavior, separate draft/project undo, refresh protection, and mapping through changed text offsets. Types remain out of scope. The pane itself is still read-only.
- `decompile::draft::Draft` restricts proposed editor buffers to a resolved field and keeps the original document for cancellation. Invalid intermediate names remain editable; commits validate identifier shape. UTF-8 offset translation keeps subsequent statements anchored to original engine mappings. Four tests cover protected text, paste rejection, repair after invalid input, undo restoration, multiline comments and growing/shrinking offset translation.
- A real `/usr/bin/ab` probe (`decompiler-direct-edit-probe.json`) confirms Kuna applies `name s cursor` and `comment 0x7a73 Walk the input string`, returns the renamed variable inventory, and regenerates the comment and line mappings. Passing `0x7140::` as the scope was rejected; use unscoped directives with the explicitly selected single function. Assertions must be checked for acceptance before reporting a successful annotation commit.
- Remaining work: carry variable identity and assertion results through the adapter, persist function-scoped local annotations with reconciliation guards, resolve editable spans, connect editor validation/commit handling, and verify all interactions in headless Wayland. A printed local name alone is not a durable identity across reanalysis.

Adapter follow-up:

- Domain pseudocode now retains variable kind, argument index, stack offset, size, source lines and native addresses. These are evidence scoped to a result, not a promise that a generated name survives reanalysis.
- `DecompileRequest::run_with_annotations` submits typed local-rename/comment requests. The Kuna adapter requires one matching, explicitly applied assertion result per request; omitted, unrelated, rejected and fatal results fail the operation. Requests use separate process arguments, including multiline comment text.
- The live `decompiler_annotations_round_trip_and_report_rejections` test builds an assembly fixture and verifies an actual parameter rename, multiline comment, refreshed mappings and rejected unknown selector. Its parameter inventory reports `param_1` while C prints `a0`; the printed selector works. Editable-span resolution must account for this difference explicitly and cannot assume inventory names equal display tokens.
- Adapter unit tests cover missing/mismatched/rejected/fatal assertion reports and name argument boundaries. Workspace library tests are recorded in `target/ui/direct-edit-adapter-tests.log`. The editing UI and durable local-annotation storage remain pending.

Local-name persistence follow-up:

- Function-scoped local names now use the existing SQLite assertion/history store. Each record retains the original variable evidence, engine version and explicit selector separately from the user's name. Argument indices, stack offsets, widths and native uses guard reconciliation; line numbers are excluded because comments move them.
- Resolution requires exactly one matching variable in an unannotated result from the supported engine version. Missing or ambiguous matches remain in the project as unresolved records. A conflicting selector for the same variable is rejected; editing cannot silently replace a mismatched saved anchor.
- The persistence test verifies reopening, no-op edits, stale writes, function isolation, changed native uses, shifted line numbers, duplicate variables, stale analysis revisions, removal and durable undo/redo. This storage API is not yet connected to the decompiler editor; successful engine validation must precede saving a proposed name.

Saved annotations in the decompiler:

- The application worker now obtains an unannotated baseline, resolves saved local names, and sends applicable names and program comments through Kuna. The pane retains the baseline separately from display text and refreshes when project knowledge changes. Unmapped comments and unresolved local names remain durable and appear in diagnostics. An engine rejection displays unannotated output with an explicit warning; it never reports that the saved assertions were applied.
- `decompiler_annotations` is a live application test covering SQLite reopen, parameter rename, multiline comment, regenerated mappings, undo, and rejected annotations remaining durable. Workspace library tests are recorded in `target/ui/decompiler-knowledge-tests.log`; workspace all-target Clippy and desktop build pass.
- `decompiler-annotations/restored.png` verifies an isolated seeded `/usr/bin/ab` project displaying `input_cursor` and its saved comment. The pane is still read-only: this verifies restoration/rendering, not direct typing. Refreshes of the same function preserve scroll offset and reanchor the caret through native mappings.
- `decompiler-annotations/refreshed.png` verifies the explicit Refresh action stays at the scrolled statement around line 106. The initial check caught a second selection-sync step resetting the viewport; retaining the unchanged shared-selection state fixes that. A focused unit test also checks mapped comments, unmapped retained comments and exclusion of another function's comments.

Editable-name resolution:

- The application now parses C output with the same Tree-sitter/C versions already used by the workspace. It resolves local declarations and uses against variable metadata, and binds formal parameters by argument index so printed `a0` can correspond to inventory `param_1`. Field identifiers, strings, comments, unresolved globals, function-pointer prototype parameters and out-of-scope uses stay protected.
- Duplicate declaration spellings or duplicate inventory matches remain protected: the current engine inventory cannot disambiguate them safely. Syntax errors and other output languages return an explicit unsupported/unresolved reason. Supporting Rust/Go editing remains pending, as does the desktop editing hook.
- Tests cover lexical scopes, shadowing, ambiguous metadata, parameter aliases, UTF-8 surrounding text, field access, string/comment lookalikes and function-pointer declarations/uses. The live annotation test checks editable spans before and after an actual engine rename and comment insertion.

Direct local-name UI:

- The decompiler now accepts typing inside resolved C local names without F2. Only the active occurrence changes during drafting. Enter/Save runs the complete assertion set through Kuna, then commits SQLite knowledge; Escape/Cancel restores the original display. The active field is underlined, and draft/error controls sit below the editor to keep code stationary. Failed commits retain their draft.
- Drafts prevent source-menu changes, pane closure, application quit and layout reset/restore until resolved. Background refresh is held while editing. Moving the caret outside the field within the editor attempts a commit. Losing focus to another pane does not yet auto-commit; direct comments, non-C editing, hover/other-occurrence affordances and the full focus/undo/IME matrix remain pending.
- GPUI's public validator currently applies only to single-line InputState, not EditorState. The integration observes editor changes and restores protected text before display. A rejected cross-field edit currently resets native editor undo history; this is a known remaining issue, not a completed undo contract. Current draft selection synchronization is suspended while typing; further shared-selection checks remain required.
- `direct-edit/saved.png` verifies typing over a parameter use and pressing Enter updates its declaration/use and persists `annotation.local-name.a0`. `direct-edit/cancelled.png` verifies Escape restores `input_value`. `direct-edit/rejected.png` verifies a keyword rename remains as a draft with an engine explanation; the isolated project remains at revision 1 with `input_value` saved. The live application test now verifies rejected proposals do not commit a transaction. Workspace library tests (`direct-edit-tests.log`) and all-target Clippy pass.

Panel-linking simplification (explicitly delegated by the user):

- Source controls now offer only Linked and Unlinked. Linked follows the active program in the window; Unlinked retains its selection and analysis snapshot. Legacy fixed-view sessions normalize after an active source is restored, while existing pinned snapshots remain compatible internally.
- `linking-simplified/menu.png`, `unlinked.png` and `relinked.png` verify both menu choices, frozen Explorer content during program navigation, and restoration/relinking. Context/navigation tests cover the same behavior and delayed registration during restore.

Multiline comment mapping correction:

- A live probe found Kuna counting an inserted multiline comment as one line: the instruction for `if (a0)` was mapped to the comment's closing line. Existing tests only checked that reported line numbers existed, which did not establish correct semantics.
- The adapter now requests unique one-line comment placeholders, expands recognized standalone comment lines itself, and translates instruction mappings, variable line references and structured warning locations together. User comment delimiters are escaped so comment text cannot break the surrounding syntax. Missing rendered placeholders reject the result rather than leaving internal markers in the UI.
- The live application test now verifies that the function-entry instruction maps to the actual `if (input_value)` line after a multiline comment. Unit tests cover multiple expansions, both block/line placeholders, metadata translation, delimiter text and missing-marker failure. Direct comment editing is still pending; this fixes the mapping prerequisite for it.
- `multiline-mapping/selected-return.png` verifies clicking the return statement after a two-line comment selects its actual RET instruction at `0x40102f`. Live application tests, adapter tests, all-target workspace Clippy and desktop build pass.

Direct comment editing follow-up:

- Exact adapter-provided comment spans now support direct body editing. Ctrl+Enter commits, Enter inserts a newline, and Escape cancels. Typing `//` at a mapped statement end creates an address comment using the lowest native address mapped to that line. Empty saved bodies remove the comment. Existing comments whose delimiters require display escaping remain protected.
- `multiline-mapping/comment-edited.png` and `comment-created.png` were inspected: editing the multiline entry comment and creating a comment at RET `0x40102f` both update the listing and Explorer. The live application test covers comment creation, deletion and undo, as well as rejected local-name persistence and mapping correctness; it passes. Workspace library tests also pass.
- Remaining direct-edit UX work includes gutter discovery, escaped-body editing, focus transitions, protected-edit undo preservation, non-C names and the full IME/undo verification matrix. These checks do not establish completion of the intended interaction contract.

Rename draft occurrence feedback:

- Other occurrences of the resolved local now receive a subtle background and underline during a rename draft. Their text remains committed until save. Matching uses the syntax resolver's variable identity, not repeated spelling. Protected ranges translate through the draft's length change, with tests covering growing/shrinking fields and UTF-8 boundaries.
- Old program-selection decorations are suppressed during a draft because their offsets belong to the unchanged engine document. The active field underline remains visible.
- The toolkit's code editor still lacks the pre-edit validator exposed by its single-line input. Rejecting protected edits currently restores the buffer with `set_value`, which clears native undo history. This remains an unresolved integration issue; the occurrence feedback does not fix it.

Comment action discovery:

- Added a bundled comment icon to the decompiler toolbar. The action opens an existing comment at the mapped statement's lowest native address, or starts a `// ` draft at its line end. Clicking within an existing multiline body targets that comment directly. Unmapped lines and unlinked/stale sources are unavailable. It uses the same validation and save/cancel path as direct typing.
- Focus returns to the editor and its scroll offset is preserved. A resolver test covers existing multiline bodies, statement anchors, unmapped lines and invalid UTF-8 offsets. The existing-comment action was verified in headless Wayland (`comment-action/existing-saved.png`), including updates in the listing and Explorer. A clickable gutter affordance remains pending.
- `comment-action/new-saved.png` also verifies creating and saving a new comment on the fallback return, anchored to RET `0x401032`. Both captures were inspected. Five field resolver tests, the desktop build and all-target workspace Clippy pass.

Draft undo after protected edits:

- Annotation drafts now own bounded field-level undo/redo transactions independently of the toolkit buffer. Accepted consecutive typing groups within 750 ms; paste, pauses and edits at another position create separate transactions. New edits after undo discard the redo branch. History is limited to 128 transactions and 1 MiB of stored field text; cancellation retains the original separately.
- Undo/redo restore the affected field selection and preserve the viewport. Keyboard capture applies only while the draft editor has focus, leaving the search input's own history alone. Restoring protected text with `set_value` no longer destroys valid draft transactions. This supersedes the earlier protected-edit undo limitation; the full focus/IME and project-undo interaction audit remains open.
- Eight focused tests pass, covering grouping, branch invalidation, UTF-8 ranges, bounded storage and rejected generated-code edits. `direct-edit/protected-undo.png` verifies restoration of the original name after a rejected Delete against the following generated parenthesis. The original redo capture was misread: Ctrl+Shift+Z was not bound by the toolkit on Linux (its default is Ctrl+Y), so that capture did not prove redo. The follow-up below adds and verifies the missing shortcut. Desktop build and all-target workspace Clippy passed.

Undo across annotation commits:

- With the decompiler editor focused, Undo/Redo use field history during a draft and durable project history after commit. Unlinked, closed and stale sources cannot issue project history changes. Search inputs retain their own editing behavior. Ctrl+Shift+Z is now bound in the Decompiler context alongside the toolkit's Ctrl+Y; requiring both ancestor Decompiler and child Input in one context predicate did not match and was corrected.
- `decompiler-project-undo/saved.png`, `undone.png` and `redone-context.png` verify `input_value` → `argument`, saved undo back to `input_value`, and saved redo to `argument`. SQLite assertions were checked after undo and redo, independently of the images. `search-isolated.png` verifies undo clears search text while `argument` remains persisted.
- `direct-edit/protected-redo-y.png` and `protected-redo-context.png` verify both redo shortcuts restore the `argument` draft after protected Delete rejection and undo. These captures were inspected and supersede the earlier failed redo check. Desktop build and all-target workspace Clippy pass. Edit-menu routing during a draft and the broader focus/IME matrix remain unaudited.

Search and annotation draft focus:

- Enter commits an annotation only when the code editor itself has focus. Escape closes an open search before cancelling a draft. Caret movement driven by search does not automatically commit the draft while the search field is focused. This prevents search navigation from saving a name or discarding pending text.
- `direct-edit/draft-search-escape.png` was inspected after starting a rename, opening search, pressing Enter, then Escape. Search is closed, the `argument` draft and Save/Cancel controls remain, and SQLite still contains `input_value`. Build and all-target workspace Clippy pass.
- `direct-edit/draft-search-cancel.png` verifies a second Escape cancels the draft and restores `input_value`; the application then closes normally without a pending-draft guard.

Function declaration labels:

- Saved function labels now appear in resolved C pseudocode declarations and the decompiler title. A syntax-based presentation override changes only the definition's identifier and shifts exact comment spans; instruction line mappings, local-variable evidence and the immutable engine baseline remain unchanged. Labels that are not valid C identifiers, keywords, unsupported languages or unresolved declarations produce a warning and retain the original declaration.
- This deliberately does not pass labels through Kuna's function-definition option: that option can attach built-in signatures based on the supplied name, turning a label into an analysis/type change. Call sites, recursive references, global labels and direct function-name editing remain pending; this is declaration display support only.
- Two focused tests cover comments, pointer-return declarations, shrinking/growing names, unrelated occurrences and invalid/unresolved names. The live SQLite/Kuna test verifies original `helper` baseline, displayed `positive_case`, preserved comment bodies, local-field resolution and warning fallback for a non-C label. `function-labels/restored.png` was inspected in headless Wayland and shows the saved name in Explorer, listing and decompiler alongside existing multiline comments. Build and all-target workspace Clippy pass.

Direct function declaration editing:

- Typing in the resolved C definition name now creates a name draft. Enter saves the existing `annotation.name` at the function entry; Escape cancels. The worker regenerates current output, validates the declaration override and commits with the captured project revision. It never sends a function definition or prototype assertion to Kuna. The caret returns to the function name after save.
- `function-direct-edit/saved.png` verifies `helper` renamed directly to `classify_input`, reflected in the listing, Explorer and decompiler. `rejected.png` verifies a keyword remains a rejected draft; SQLite retains `classify_input`. The live annotation test covers function-name save and rejection without a project revision change. Direct call-site/global names and propagation into call expressions remain pending.
- The explicitly delegated draft-footer redesign adds a separated surface, field kind and muted status, primary Save, quieter Cancel, and a bounded warning row. Keyboard hints are in tooltips; saving disables both controls and shows a spinner. The subagent inspected name/comment/error/cancellation captures in `target/ui/draft-footer/`; root also inspected the combined function-name rejection capture. Saving's transient appearance has not been captured. Build/check and all-target Clippy passed on the integrated work.

Draft footer identity refinement:

- The requested subagent follow-up now shows `Renaming <original identifier>` for local and function name drafts, staying stable as the draft changes. Comments show `Editing comment`. Long titles ellipsize with the full text in a tooltip. The subagent inspected `draft-footer/renaming-local.png` and `renaming-function.png` and verified the original-value accessor with a focused draft test.

Resolved call-site label display:

- C call expressions now use saved function labels when the printed identifier and that line's engine mappings identify exactly one known native direct-call target. Local declarations/function pointers, ambiguous target aliases, unknown targets, missing mappings, indirect expressions and unsupported output remain unchanged. Labels that collide with a local binding or are not C identifiers are not substituted. No call target or prototype is changed.
- Replacements run from the end of the document and translate exact comment spans; line mappings stay unchanged. Existing project aliases can resolve a recursive call when replacing a previously saved name. This is display propagation, not direct editing of call expressions.
- Two resolver tests cover mapped calls, shadowing, unknown names, branch-vs-call metadata and alias ambiguity. The live project/Kuna test verifies `_start` displays `positive_case(...)` while the immutable baseline still contains `helper(...)`. Build and all-target Clippy pass. `function-direct-edit/caller-label.png` was inspected in headless Wayland after restoring a project with `classify_input` saved.

Comment entry and submission follow-up:

- Space or Enter at a mapped statement end now starts a free-text comment draft; `//` entry remains supported. Only an insertion confined to that boundary is accepted, so replacing generated code cannot create a comment accidentally. Leading entry whitespace and optional `// ` are removed when saving.
- Enter now saves comments as well as names. Shift+Enter inserts a comment newline; search-field Enter remains isolated. The footer Save tooltip documents both shortcuts. `comment-keyboard/space-newline-save.png` was inspected after Space, text, Shift+Enter, text and Enter; SQLite contains `First line\n    b`. Five field tests, build and all-target Clippy pass.
- Identifier validation was unified by the requested subagent: invalid syntax and C keywords use `Enter a valid identifier`; the explicit length limit and actual engine/storage errors remain distinct. The subagent inspected `draft-footer/invalid-spaces.png` and ran focused validation tests.
- The requested before-function and local-declaration postfix comment placements remain in progress. They need anchors independent of instruction-line mappings; generated register/storage comments are engine metadata, not existing user labels. Backspace at rendered comment delimiters also needs an explicit editing rule.

Before-function comments:

- A separate `annotation.function-comment` property now persists comments before a function, independently of its first instruction's address comment. Space/Enter or `//` at the start of the pseudocode opens that draft; the toolbar comment action is also available on the declaration line. Existing function comments use the same direct body editing and Enter/Shift+Enter rules.
- Rendered comment spans distinguish function and statement anchors. Prepending a function comment translates instruction mappings, local-variable line evidence, existing comment ranges and formatted diagnostic line references together. Generated code and the unannotated baseline remain intact. Explorer lists the new comment separately.
- `function-comments/saved.png` was inspected after entering a comment above the function through Space and Enter. SQLite contains both the function comment and the previous statement comment. The live test covers coexistence, reopen, mapping correctness, deletion and undo. Workspace library tests, desktop build and all-target Clippy pass. Local-declaration postfix placement and Backspace on comment delimiters remain outstanding.

Comment delimiter editing:

- Existing user comment drafts now include the exact rendered `/* ` and ` */` wrapper. Backspace after the closing slash and whole-comment deletion open a draft; surrounding generated code remains protected. Saving extracts the comment body and regenerates the wrapper, including after deleting a delimiter. Escaped raw/display mismatches retain their existing protection.
- Two focused tests cover delimiter deletion, multiline bodies, literal asterisks, whole-comment deletion, rejected adjacent-code edits and undo. Desktop build and all-target desktop Clippy pass. Headless Wayland captures `comment-delimiters/backspace.png` and `saved.png` were inspected: Backspace after the header delimiter opens Editing comment, and Enter saves with the original body intact. Local-declaration postfix comments remain outstanding.

Identifier context-menu drafting:

- The decompiler context menu offers `Rename <identifier>` for resolved local names and the function declaration. It uses the toolkit's actual right-click byte offset, including clicks inside an existing larger selection. Choosing it opens the same revision-guarded draft as direct typing and selects the clicked name for replacement. Generated keywords and unresolved identifiers show a disabled rename item; stale menu actions and existing drafts cannot open another draft.
- Cut, Copy, Paste and Select all remain available under the rename action. The menu replaces generic language-server actions that had no decompiler implementation.
- Build and desktop all-target Clippy pass. Headless Wayland captures in `target/ui/identifier-menu/` were inspected for the local menu, local/function draft opening, saved replacement, generated-code protection and a function name targeted inside a broader selection. No new editing/commit implementation was introduced.

Local declaration comments:

- Local comments have separate function-scoped `annotation.local-comment.<selector>` records in SQLite, with original engine/variable evidence. They survive local renames and moved display lines; ambiguous or changed evidence remains unresolved instead of attaching by spelling. Reopen, revision guards, no-op edits, deletion, undo/redo and coexistence with local names are covered by tests.
- Space/Enter or slash at a uniquely resolved local declaration's line end now opens a comment draft, including after generated register/storage notes. The comment toolbar can open these drafts too. Existing bodies and delimiters use direct editing and the same Enter-save/Shift+Enter-newline behavior. Generated storage notes stay protected. Function parameters and ambiguous multi-declarator lines do not have a postfix placement yet.
- Rendering preserves the generated note. Single-line comments append beside it; multiline comments after `//` notes move to a following block so continuation lines cannot become code. Display mappings, variable line evidence, comment spans and warning locations shift together. Saved comments follow local renames, and a missing declaration produces a warning rather than guessing a placement.
- The live `local_comments_survive_engine_renames_and_reopen` test passes with a compiled loop fixture, covering save, rename, reopen, deletion and undo. Headless Wayland captures `local-comments/saved.png` and `multiline.png` were inspected after direct Space-entry and Shift+Enter editing; both save successfully. Application tests and workspace all-target Clippy pass. Local comments currently appear in decompiler output, not the Explorer's scalar annotation list.

Draft deletion boundaries:

- Backspace and Delete stop at active draft edges. Native edit proposals now validate their resulting caret/selection as well as document prefix/suffix, preventing repeated whitespace from disguising a deletion across protected text. Rejected edits restore a UTF-8-safe caret within the active field instead of retaining an out-of-field position.
- A regression test covers repeated backward deletion, forward deletion and identical whitespace at protected boundaries. `local-comments/backspace-fixed.png` was inspected after 100 Backspaces, typing `x`, and Enter: the text is saved as the second local's comment; preceding generated code and storage notes remain intact. Workspace all-target Clippy passes.

Follow menu wording:

- The shared source menu now has one native checkable `Follow program view` item. Its check reflects FollowActive/FollowView versus pinned state, and clicking toggles the existing binding. The requested subagent verified checked/unchecked states and a click to unlink in `follow-program-menu/linked.png` and `unlinked.png`. Header icon behavior is unchanged.

Decompiler reference navigation and hover feedback:

- Ctrl+click now follows resolved calls and global data references through the originating program view's navigation/history. Local uses select and reveal their uniquely resolved declaration in the decompiler, including parameters. The gesture is consumed before ordinary editor selection changes the caller's selection. Drafts, closed sources and stale results do not navigate.
- Calls reuse the existing syntax/native-target resolver, including saved function aliases. Named globals require matching native memory references on the mapped line. Kuna's exact `dat_<hex>` and `s_<hex>` identifiers also resolve when the owning function has an independent native reference to that address, covering folded loads omitted from statement mappings. Unknown names, ambiguous or shadowed bindings, arbitrary numbers/strings, indirect calls without a known target and unmapped generated addresses are not guessed.
- Holding Ctrl over a resolvable token underlines it and shows a hand cursor. Releasing Ctrl or leaving the editor clears that feedback. Reference resolution is cached per displayed function, decompilation generation and annotation revision; pointer movement only hit-tests existing ranges. A workspace modifier redraw also updates hover when another pane retains keyboard focus.
- Two focused resolver tests cover calls, native data evidence, generated names, missing mappings, shadowed/member identifiers, ambiguity, function boundaries, local declarations and stale revisions. Desktop build and all-target desktop Clippy pass. Headless Wayland captures in `target/ui/decompiler-reference-navigation/` were inspected: `call-follow.png`, `data-follow.png`, `string-follow.png`, `local-visible.png` and `back.png`. Local navigation copied `input_value`; Back restores 0x401000 with one forward-history entry. `hover-visible-pointer.hover.png` shows underline/hand while Ctrl is held, and `.release.png` shows both cleared at the same stationary pointer. Earlier hover captures lacked a live/visible pointer and are superseded.
- The headless harness now supports Ctrl+click and Ctrl-hover captures; the latter retains the virtual pointer, disables its idle hiding, and records both held and released modifier states.

Function comments in the program view:

- Linear function headings now display their function comment; the first instruction still displays its separate address comment. Rendering and virtualized character-copy text share the same comment lookup. Width hints account for both comment kinds, and the comment-visibility preference applies to the heading too.
- Graph entry blocks display a separate function-comment row below the block header. Geometry and instruction offsets include that row; other blocks do not repeat it. Selecting and copying a whole function includes function and instruction comment previews on their respective rows.
- `Edit function comment…` is available from program context menus, Edit, and command search. It targets the containing function entry even when invoked from an interior instruction, and is unavailable outside a known function. The comment dialog uses Enter to save and Shift+Enter for a newline, matching direct drafts; Save documents those keys in its tooltip.
- The new application test covers heading/instruction anchor separation, hidden comments, width hints, semantic copy, graph offsets and absence of duplicated comments in other blocks. All 79 application tests, workspace all-target Clippy and desktop build pass. Headless Wayland captures `function-comment-listing/linear.png`, `graph.png`, `menu.png`, `editor.png`, and `command-saved.png` were inspected. Invoking the context action at 0x40102a opens the function comment at 0x401026. Command search, Shift+Enter and Enter saved `Classifies the input\nb` under `annotation.function-comment`; the statement comment remained unchanged (SQLite checked).

Decompiler search without Replace:

- The pinned toolkit already exposes `EditorState::replaceable(false)`. The decompiler sets it at initialization, removing Replace controls and preventing replacement actions while retaining ordinary editing drafts.
- A desktop build passed. Headless Wayland captures in `target/ui/decompiler-search-only/` verify Ctrl+F search with matches and no Replace affordance, Ctrl+H opening search-only instead of replacement, Escape closing search, and the header search button toggling off. No toolkit fork or custom search implementation was needed.

Local identifier editing audit:

- Reproduced the reported argument collision with a compiled two-argument fixture: Kuna accepts `name a0 a1` and prints two `a1` declarations/uses. Local renames now reject names currently used by another argument or local before engine work or project commit. Failed drafts remain editable; reserved/invalid names continue through the shared identifier validator. Names freed by another saved rename can be reused.
- Printed spelling is no longer used to translate an edited local back to the original selector. `fields::original_local` matches unique argument/storage/native-use evidence within the paired baseline/display result, ignoring changed names and display line numbers. This also handles Kuna renumbering other generated locals after a rename.
- Existing duplicate argument names can be repaired at their declaration tokens, whose argument indices remain unambiguous. Their ambiguous uses stay protected until repaired. Local-name directives are ordered so an original selector is resolved before another directive claims it as an alias; cyclic legacy directives remain on the engine diagnostic path. Shadowed/ambiguous ordinary locals are still protected.
- The desktop integration keeps the caret on the same semantic variable after declaration reordering, rather than choosing the nearest unrelated name. Related occurrence highlighting uses variable identity. Local comments also retain their evidence-based attachment when names change.
- Unit tests cover duplicate declaration repair, renumbered variables, identity ambiguity, original/saved-name collisions without revision changes, freed names and directive ordering. All 84 application library tests and workspace all-target Clippy pass. The ignored live `local_renames` integration test passes for rejection, legacy duplicate repair, reopen and undo.
- Headless Wayland captures in `local-edit-audit/` verify collision rejection, correction of the rejected draft to `left`, and repair of the second legacy duplicate to `right`. SQLite checks confirmed no write for rejection and original selectors for repairs. `reorder/renamed.png` verifies `v1` renamed to `z_last` and moved below `v2`; selecting/copying from the restored caret yields exactly `z_last`.

Direct call-site and global identifier editing:

- Resolved function calls and global data/string identifiers now enter the existing name draft through direct typing or `Rename <identifier>` in the decompiler context menu. Drafts capture the referenced native address; saving updates its project label while keeping the caller open. Other occurrences are highlighted during editing, and the caret returns to the same target after save.
- Shared symbol-field resolution uses the same native/syntax evidence as Ctrl+click. Presentation overrides now apply to global identifiers as well as calls. Strict generated `dat_`/`s_` names and their saved aliases can resolve folded accesses through native memory references within the owning function. Unknown/ambiguous references remain protected. These operations never send type/function-definition assertions to Kuna.
- Direct symbol names reject C keywords, invalid identifiers, and collisions with locals, the containing function, or another resolved reference. Local renames also reject names used by referenced globals/functions before engine work. Comment byte offsets are translated after label replacement; instruction mappings remain unchanged. Local-comment placement now uses original variable evidence too, preserving comments after engine renumbering.
- A focused test covers call/global field resolution, collisions, comment offsets and re-editing a global alias without a line mapping. The live `call_and_global_edits_keep_caller_context_and_reapply_labels` test covers caller retention, target-function naming, global/string labels, repeated edits, reopen, undo and rejection without a project write. All three live annotation tests passed; all 84 application tests and workspace all-target Clippy pass.
- Headless Wayland captures `symbol-edit/call-saved.png`, `global-saved.png`, `string-saved.png` and `global-menu.png` were inspected. Editing `helper(...)` saved `calculate_value` at the callee while retaining `_start`; `dat_402000` and `s_400190` became `output_buffer` and `input_text`. The global's context menu offers its resolved rename action.

Function declaration rename validation:

- Declaration renames now use the symbol collision validator before saving. Names already used by an argument, local, or another resolved reference in the displayed function are rejected. A declaration remains a valid rename target without a recursive call. Reapplying a saved conflicting declaration label retains the original declaration and reports a warning.
- The symbol regression test covers declaration collisions and a valid replacement; the live annotation test checks that rejection leaves the project revision unchanged. All 84 application library tests, three live annotation tests, workspace all-target Clippy, and the desktop build passed. The focused symbol test was rerun successfully during the final inspection.
- Inspected `target/ui/function-name-collision/rejected.png` from the headless Wayland compositor: renaming `helper` to its argument's saved name `input_value` retains the draft with a collision error. Both fixture databases remain at revision 1 with only the original local-name assertion; no function label was saved.
- Validation is scoped to the displayed function. A call-site edit does not inspect every other caller or the callee's local bindings.


Explicit automatic-decoding retry:

- Added `Retry function decoding` to command search, Edit, and the shared Linear/Graph context menu. It retries the incomplete containing function after a previous attempt, preserves selection/history, and uses the existing serialized background worker, status progress, cache publication and diagnostics.
- Availability is checked again when invoked. Missing sources, active analysis, complete/unknown functions and manual classification overrides prevent retry. Automatic decoding and retry share the application-level eligibility check; code and undefined overrides both block overlapping function work.
- All 85 application library tests, workspace all-target Clippy, formatting and the desktop build pass. The added test covers incomplete interiors, complete/nonfunction locations, both override kinds, overlaps and adjacent boundaries.
- Headless Wayland captures in `target/ui/retry-decoding/` were inspected: `command.png`, `retried.png`, `menu.png`, and `menu-retried.png`. The fixture has XOR/RET followed by a truncated opcode. Command-search and context-menu retries preserve the two valid instructions and leave the trailing byte unclassified, with the boundary warning available. The final context-menu run advances the cache from revision 5 to 7 (one automatic attempt on restore and one explicit retry); SQLite remains revision 0 with no assertions. Retry does not make intrinsically invalid bytes decodable.


Decompiler identifier model (supersedes C-only identifier validation as the target design):

- User priority is the decompiler. Identifier support must separate native symbol identity, stored user label, printed spelling, and editable UTF-8 range. An address or reconciled variable identity identifies the target; printed text does not. Compiler suffixes, language qualification and Unicode names must not be rejected by a shared C regex.
- Shared draft/commit/navigation code should consume resolved occurrences with identity, byte range, declaration/use role and resolution evidence. Language adapters own syntax traversal, scopes and printer spelling rules. Symbol labels and local rename directives need separate validation: presentation labels are not C declarations, while engine directives must respect their actual transport and naming constraints. Neither should silently change types.
- Resolve baseline occurrences before inserting user labels, then translate retained semantic ranges through presentation edits. Re-parsing a user label as source syntax must not be required to rename it again. Preserve ambiguity checks and scope collision checks; do not guess identity by replacing punctuation or matching substrings. Unknown output languages can retain display and comments without pretending their identifiers have been resolved. Adding a language should extend the resolver/printer adapter rather than the UI or project schema.
- Inspected Kuna 1.1007's embedded CLI documentation and actual JSON. The current response exposes function addresses/names, native line mappings and variable evidence, but no semantic identifier byte ranges. A future token-range protocol should feed the same occurrence model directly; current syntax/evidence resolvers remain adapters behind that boundary.
- Reproduction under `target/ui/identifier-languages/`: compiled a function named `read_line.part.0` and its caller, then captured actual C/Rust/Go JSON for both. C prints the literal dotted name in declaration/call; Rust prints `read_line_part_0`; Go prints `_kuna_ident_30` in the declaration and `read_line.part._kuna_ident_30` at the call. This disproves both strict C validation and assuming one printed name per native function across languages/roles.
- Implementation of the shared occurrence model and C/Rust/Go adapters remains outstanding. Merely permitting dots in the validator would leave the parser-wide failure and re-editing problems unresolved. The escaped-comment investigation is deferred behind this identifier work.


Decompiler comments from whitespace:

- Blank lines and leading indentation can start statement comment drafts using Space, Enter or slash. The anchor is the next native-mapped statement in the following block; opening block headers may be traversed, while closing braces and unrelated unmapped generated text stop resolution. Edits remain insertions at the original caret, so surrounding generated code stays protected.
- The comment toolbar uses the same resolution and reopens an existing following statement comment instead of introducing a second annotation. It can also resolve from leading indentation on an unmapped opening block header.
- Ten focused field tests and application all-target Clippy pass; the desktop build passed. New tests cover multiple blank lines, opening headers, native-address ordering, closing scopes, intervening unmapped text, protected code and existing-comment lookup.
- Inspected headless Wayland captures `target/ui/whitespace-comments/saved.png` and `reopened.png`. Typing on the blank line before `v2 = 0` saved `Initialize accumulation` at native address 0x40111e. The toolbar from the preceding blank line reopened that annotation and saved `Initialize accumulation updated` at the same address. SQLite confirmed one statement-comment assertion and unchanged existing local-comment records.


Retained identifier ranges and label drafts:

- `DecompilerOutput` now carries derived, per-snapshot declaration, local and reference ranges. The application resolves these against engine output before applying project labels. Label replacement and comment insertion translate the retained ranges, including local-reference destinations, rather than requiring the modified presentation to parse as C. Derived identifier metadata is not serialized into analysis caches.
- Function/global labels use a separate Label draft kind and project-label validation (nonempty, no outer whitespace/control characters, at most 128 Unicode characters). C keywords, compiler suffixes, qualification, internal spaces and Unicode are no longer rejected as C syntax. Engine local-name directives retain their existing validation until their language adapters are implemented. Scope/native-target collision checks remain in place and retain their original binding evidence after presentation changes.
- Tests cover repeated non-C label spellings, retained call/global identities, comment offsets after header insertion, collisions after syntax-changing labels, and Label draft undo/redo. The live annotation test now uses `read_line.part.0` for the function label and checks declaration/call propagation, local field retention, reopen and annotation behavior. All three live annotation tests pass. The combined application suite passes all 89 tests, including whitespace-comment changes and Label draft undo/redo. Workspace all-target Clippy and desktop build pass.
- Inspected headless Wayland captures `semantic-labels/saved.png`, `reedit-menu.png`, and `renamed-again-direct.png`. A direct declaration edit saves `read_line.part.0`; after reopening, the context action resolves the complete label. Editing its first word saves `pkg::読み込み.part.0`, confirmed in SQLite, while preserving the original argument name. `renamed-again.png` is an unsuccessful keyboard menu invocation and is not evidence of a saved edit.
- This is the shared presentation foundation, not completed multilingual resolution. Original engine output containing dotted C symbols and Rust/Go printer-specific names still needs language adapters. Syntax coloring still comes from the output-language highlighter, so punctuation within project labels can receive inconsistent colors; semantic label styling remains to be integrated.


Output-language resolver adapters:

- Added a shared syntax adapter using the already-pinned C, Rust and Go tree-sitter grammars. Function declaration lookup, parameter/local binding extraction and collision binding collection now use that adapter. Retained fields and local-reference navigation work for Rust/Go parameters and locals instead of failing the old C-only guard.
- Kuna's C printer emits linker symbols such as `read_line.part.0` literally. The C adapter projects known native names into temporary same-byte-length parser identifiers, leaving displayed text unchanged. Strings/comments and longer identifiers are excluded; native target checks still compare original spellings and addresses. Application worker results resolve/cache semantic ranges before project-label application, including locals in callers containing dotted callees.
- Stored actual Kuna 1.1007 C/Rust/Go responses for a dotted native function and a parameter fixture under `packages/kirin-application/tests/fixtures/identifiers/`. The dotted source is included there; the parameter responses use the existing Kuna `example.S` fixture. Tests check the real printer spellings, declaration/local ranges, parameter identity, local navigation, collision bindings and range retention after a Unicode qualified label.
- The new live `compiler_suffixes_resolve_in_original_output_and_remain_editable` test compiles the dotted-symbol fixture, resolves the original call and declaration, renames from the caller to `module::読み込み.cold`, reopens the callee, and renames a local while preserving that function label. All four live annotation tests and the live legacy-local/collision test pass. Combined checks passed: 91 application, 6 domain, 12 Kuna, 7 project and 10 desktop unit tests; workspace all-target Clippy and formatting.
- Inspected headless Wayland `identifier-languages/caller.png` and `followed.png`: the original dotted call is rendered, and Ctrl+click navigates to its native 0x401006 target. This is original engine output, not a previously applied project label.
- Still outstanding: Rust/Go external-call/global printer spellings, semantic label colors, and language-independent local label validation. Direct engine probes show Kuna accepts Unicode/dotted local-name assertions but can print different declaration/use spellings in Rust/Go (even an invalid dotted Rust declaration). Expanding the local validator alone would reintroduce uneditable output; local presentation labels need the same retained-identity treatment as address-backed labels.

Requested small UI changes:

- Removed the main Open/Find/Run-command toolbar in `main.rs`. The menubar, shortcuts and pane-specific controls remain. Inspected `target/ui/no-main-toolbar/removed.png`; panes start directly below the titlebar without a reserved toolbar gap. Build and desktop all-target Clippy passed.
- Name saves preserve the relative caret/selection and direction within the semantically resolved identifier, including UTF-8 boundaries and declaration reordering. Three focused desktop tests pass. The requested subagent verified clipboard evidence in `rename-caret/end-corrected.png` (`d` after saving `cursor_saved`), `middle.png` (`l` with the caret two characters before the end of `middle_value`), and `reorder/saved.png` (`z_last` after moving below `v2`). Its initial `end.png` used obsolete toolbar coordinates and is not validation evidence.
- The shared follow menu action, icon tooltip and accessibility label now use `Follow program view` / `Unfollow program view` consistently. Checked state and binding toggles are unchanged. Related disconnected notices use the same wording; formatting and desktop all-target Clippy passed.


Drag previews, draft errors, and block-header selection:

- Standalone panel drag previews now explicitly inherit the intended theme foreground/font/line height, center the title, bound its overflow and use a subtle shadow. Draft warning icons align to the first 16px error-text line. Inspected `panel-drag-style/after-held.png` and `draft-error-alignment/after.png` against the subagent's before captures. Changes are in `dock_skin.rs` and `decompiler_panel.rs`; docking and draft behavior remain unchanged. The toolkit's separate tabbed preview still has a fixed 96px width and can truncate long titles; its existing styling/alignment was already correct.
- Graph headers select the native basic block's full half-open range and publish it through the existing shared selection. The focused application test covers the terminal instruction bytes, neighboring exclusion, a one-byte block, invalid starts and unchanged camera/history. Ordinary instruction clicks still select one object. Inspected `graph-header-range/selected.png`: all five entry-block rows are highlighted, Context reports 0x1000..0x1009 (9 bytes), and session data preserves camera/history.
- Combined final checks: 92 application, 6 domain, 12 Kuna, 7 project and 10 desktop unit tests pass; workspace all-target Clippy and formatting pass. The earlier four live annotation tests and live local-collision test also passed during this integration.


Initial decoding redesign proposal (2026-11-26; research and plan, not implemented):

Opening a binary should start automatic background decoding of all eligible known functions. Navigation should move work to the front of that queue. Keep decompilation demand-driven. This recommendation follows the interaction model below; it does not require copying another application's complete analysis engine.

Evidence from other tools:

- IDA schedules address/range work in prioritized autoanalysis queues and processes it while idle between user actions. This is a scheduling model, not evidence that every IDA configuration uses worker threads. [IDA SDK autoanalyzer documentation](https://cpp.docs.hex-rays.com/8.5/auto_8hpp.html).
- Ghidra begins with entry points, follows control flow, creates functions at call destinations and recovers references. Its training guide recommends layered analysis and delaying expensive stack work for large inputs. The pipeline orders format/block work before disassembly, functions, references and type propagation; heuristic recovery comes after reliable flow. [Ghidra training guide](https://ghidra.re/ghidra_docs/GhidraClass/Beginner/Introduction_to_Ghidra_Student_Guide.html), [analysis priorities](https://ghidra.re/ghidra_docs/api/ghidra/app/services/AnalysisPriority.html).
- Ghidra exposes analyzer activity in a background task bar with cancellation and supports analyzing a selection. [Ghidra's own Auto Analysis help](https://github.com/NationalSecurityAgency/ghidra/blob/master/Ghidra/Features/Base/src/main/help/help/topics/AutoAnalysisPlugin/AutoAnalysis.htm).
- Binary Ninja explicitly prioritizes the location the user navigates to while other analysis proceeds. Full analysis normally decompiles all functions; its documented alternatives include lighter analysis modes, cache limits and deferring automatic function analysis until access. Kirin should adopt navigation priority without making the last option its default. [Binary Ninja migration guide](https://docs.binary.ninja/guide/migration/migrationguideida.html), [large-input guidance](https://docs.binary.ninja/guide/troubleshooting.html#working-with-large-or-complex-binaries), [analysis settings](https://docs.binary.ninja/guide/settings.html).

Current Kirin constraints:

- `kirin-analysis/src/analyze.rs::analyze` performs version checking, container inspection, whole-image function inventory, a linear raw-pcode request for the first 64 KiB of each executable region, then strings and CFG construction before returning. The byte cap is per region and every query allows 120 seconds, so it is not a total startup latency budget. An entry point beyond the prefix may initially remain undecoded. There is no measured startup baseline in this proposal.
- `kirin/src/panels/program/decode/mod.rs` schedules only the selected incomplete known function, with one decode per image and attempted-function suppression. The worker request belongs to a panel. `kirin-application/src/analysis/decode/mod.rs` returns a complete new view and rewrites the complete cache after every result. Expanding this loop to thousands of functions without changing publication/cache costs would scale poorly.
- Each incremental adapter request queries the engine version and reads/hashes the entire input before and after decoding. It invokes a fresh raw-pcode process and builds a new program snapshot. These checks protect against source changes; optimization must preserve that protection.
- The automatic target guard excludes functions overlapping explicit classifications. Manual disassembly already accepts mapped ranges without function metadata; it does not infer new function boundaries. Raw file import remains unsupported by `image::inspect`, and files above 256 MiB are rejected before analysis. Lack of DWARF is different from lack of a recognized container.
- Kuna 1.1007 local `raw-pcode --help` exposes `--follow`, which walks direct branches and fall-through and returns blocks/successors in a different JSON shape. The current adapter consumes straight-line instruction output. The help also exposes raw-image target/base options. Neither is integrated here, and the inspected command does not expose multi-function batching or a persistent analysis session. Confirm behavior with fixtures before depending on it.

Delivery order:

1. Measure and introduce an application-owned scheduler. Record elapsed time for source loading/hash, function inventory, individual engine calls, snapshot construction, cache writes and first usable listing. Move per-image decode lifetime and attempt tracking out of `ProgramPanel`. Queue every eligible incomplete known function immediately after inventory arrives, starting with entry/current function, then known direct callees and nearby visible functions, then remaining functions in stable address order. Explicit disassembly/retry and current navigation take priority; superseded navigation boosts expire. Age queued background jobs so frequent navigation does not starve the rest. Start with one analysis writer per image and a small global subprocess limit shared with decompilation. Give interactive decompilation priority over queued background work.

2. Make opening incremental. Publish mapped memory and metadata as soon as available, with an honest loading state for pending function inventory. Publish entry-point code next, without waiting for strings or all executable-region prefixes. Replace the arbitrary prefix sweep with bounded seed jobs and background work. A warm open verifies the image and compatible cache before rebuilding missing work. Keep the existing 64 KiB behavior only as a temporary implementation step while the automatic queue is introduced; the final policy should budget time, instructions/output and job size, not globally stop analysis at a prefix.

3. Add conservative discovery after known-function scheduling works. Adapt and test Kuna's flow-following response, using entry points, validated symbol/export starts and supported unwind metadata as seeds. Follow direct call targets into executable mapped memory and deduplicate jobs. Record confidence/provenance and conflicts; do not turn every unexplored executable byte into code or treat a symbol's size as proof that every byte is an instruction. Padding, embedded data, indirect branches, invalid bytes and ambiguous boundaries can leave legitimate gaps. Optional broader heuristic scanning is a separate later policy and must not silently undo user-defined data or undefined ranges. This phase needs domain/adapter support for noncontiguous function coverage before replacing the current contiguous completeness test.

4. Reduce repeated work once measurements identify the costs. Cache engine capability/version checks for the analysis session. Analyze a verified immutable input backing or content-addressed snapshot, then validate returned bytes against it, rather than repeatedly hashing the mutable path for every tiny function. Investigate engine batching/session support before inventing a protocol. Within today's CLI, bound ranges and reuse retained flow facts; never join disjoint function ranges across data solely to save launches. Publish changed ranges/affected functions and rebuild only affected indexes/CFGs. Coalesce UI updates (initial target: at most 10 per second) and checkpoint cache updates periodically, on pause and on orderly close, rather than per instruction/function. The current JSON is a replaceable cache, separate from the SQLite project; a transactional chunked SQLite cache can replace it without a project migration if profiling justifies it.

Scheduling and correctness requirements:

- Jobs carry image identity, architecture/processor configuration, analysis generation and affected ranges. A single coordinator commits results against the current baseline, reapplies current project assertions and then publishes one revision to every subscribed pane. Check manual classifications again at commit time. An override added during a worker run must win. Reject stale generations after reopening/changing sources; do not overwrite a newer full snapshot with an older completion. Serialize overlapping manual and automatic work, including cache writers. Keep selections, graph camera, scroll position, drafts and history stable.
- Cache identity includes source content, loader/raw mapping, ISA/ABI, engine and processor-package versions, analysis settings and cache schema. Cache automatic facts and completed/deferred job outcomes, not user edits as derived truth. Reconstruct pending work from coverage; interrupted jobs become pending on reopen. A corrupt/incompatible cache triggers a rebuild while SQLite user knowledge remains intact. Persist checkpoints atomically and never publish cache results ahead of the accepted analysis generation.
- Pause stops dispatch and preserves pending work. Cancel active work uses the existing subprocess-group cancellation and reaping; closing one pane must not cancel shared analysis for another pane. Closing the image cancels all its jobs. Short jobs bound the wait for newly selected functions; if a long background job blocks navigation, cancel and requeue it with a bounded restart policy. No repeated automatic retry loop for a deterministic failure. Distinguish failed, deferred by limits, excluded by user intent and cancelled outcomes. Explicit retry remains available.
- Giant functions require separate time/output budgets, resumable safe instruction/block boundaries where the engine supports them, and a deferred outcome if they cannot finish. Keep a global CPU/memory budget; more subprocesses are not a default fix. Larger-than-256-MiB inputs require paginated/mapped backing and bounded indexing before lifting the existing guard. Raw imports need explicit architecture, endianness, base/mapping and executable ranges, plus an entry seed or manual disassembly. Do not guess an architecture or sweep an entire firmware image by default.

Progress and coverage UX:

Use the dedicated statusbar activity segment for stages such as `Reading symbols`, `Decoding functions 240 / 920`, `Discovering code`, and `Paused`. Show a bar only when the current work-set denominator is meaningful; newly discovered work may increase it. Provide pause/resume and a compact details popover with deferred/failed counts and retry actions. Ordinary queued work is not a warning. Real decode errors remain amber diagnostics with affected addresses. Describe completion as `Known-function analysis complete` or `Analysis idle`; never claim that 100% of executable bytes must be code. Keep byte availability separate from classification: mapped undecoded bytes remain readable hex, while unavailable backing is a distinct state. Coverage explanations belong in details, not repeated listing banners.

Package boundaries:

- `kirin-model`: engine-independent coverage, function/flow facts, provenance and revision/delta types. No task scheduler, filesystem cache or GPUI.
- `kirin-analysis`: capability detection, bounded cancellable engine operations, wire decoding and validation against immutable input. No panel selection policy or project persistence.
- `kirin-application`: per-image coordinator, priority/fairness policy, budgets, progress aggregation, assertion-aware commits and cache orchestration. Keep these as cohesive modules first; a new crate is warranted only by an independently reusable boundary.
- `kirin-project`: durable assertions, import/analysis configuration and schema. A replaceable cache can use a separate storage module/database without mixing workspace view state into semantic data.
- `kirin`: sends navigation/visibility priority hints and user commands; subscribes to immutable snapshots and activity. No ownership of background analysis by an individual pane.

Validation and proposed acceptance gates:

Use cold/warm `/usr/bin/ls`, `/usr/bin/bash` and a larger installed ELF; record file hashes, sizes, function counts, engine version and test hardware. Include stripped and debug builds, a function beyond the initial 64 KiB, malformed/overlapping metadata, a huge function, embedded data, explicit undefined ranges, and later a configured raw fixture. Compare identical cold/warm cache conditions across at least five runs.

- Leaving the cursor stationary must eventually attempt every eligible known function. Each ends decoded, partially decoded with an explanation, deferred, failed or excluded; the queue reaches idle without retry spinning. A late function decodes automatically and appears in every linked/unlinked view of that image without navigation.
- Proposed responsiveness targets on the recorded development machine: p95 UI action/frame latency below 50 ms during analysis; queued interactive work dispatched within 250 ms when a slot is available; pause stops new dispatch immediately; cancellation reaps workers within 1 second. Measure and report failures rather than silently widening these targets. Engine completion time is measured separately from dispatch latency.
- First useful listing must not regress against the current measured baseline; target under 1 second for the small benchmark and under 2 seconds for the larger one after staged loading, subject to measured loader/engine costs. Report metadata-ready, entry-decoded and all-known-work-finished separately. Track peak RSS, process launches, bytes hashed, bytes written to cache and snapshot construction time to catch quadratic growth.
- Race tests must cover navigation during decode, a manual undefine arriving during completion, two panes sharing an image, close/reopen while a job finishes, source mutation, stale cache writes, pause/resume, interrupted cache checkpoints and retry after failure. Outcomes must preserve user assertions and view state. Use deterministic fake-worker scheduling tests plus real Kuna fixtures; GUI checks can use the required headless Wayland compositor.

The first implementation slice is the measured, cancellable automatic known-function queue with navigation priority and statusbar progress. Flow-based discovery, raw import and large-file pagination are subsequent work, not prerequisites for fixing the immediate need to click every function.

Local label presentation and language identity (2026-11-26):

Local and argument names now use retained semantic ranges, like function and global labels. Kirin keeps Kuna's original variable inventory and stores the user's name against native variable evidence in SQLite. Renaming no longer sends local-name directives to Kuna: real Rust and Go output printed dotted names differently between declarations and uses. Labels such as `input.part.0::値` now appear consistently at every resolved occurrence and remain editable after saving or reopening. Local labels permit punctuation, Unicode and language keywords, with a 128-character limit; whitespace and control characters remain invalid. Duplicate local/argument names and collisions with resolved referenced symbols are rejected.

C, Rust and Go resolvers retain declaration/use ranges before presentation edits. Changing the output language preserves an existing durable record even when its original printed selector changes. Tests cover captured Kuna output in all three languages, original inventory preservation, persistence, removal, reediting and translated reference destinations. A live Kuna fixture verifies a dotted compiler-generated function, a qualified Unicode function label and repeated qualified Unicode local renames. Workspace unit tests pass (93 application, 12 desktop, 6 domain, 12 adapter, 7 project).

Remaining language work includes Rust/Go external call and global printer spellings, semantic coloring of arbitrary labels, and broader language adapters. This change does not claim complete language-independent source parsing.

Clickable program references (2026-11-26):

Ctrl-hover underlines resolved operands and shows a hand cursor in both Linear and Graph. Ctrl-click follows the target through the originating view's navigation/history. Ordinary clicks and drags retain selection behavior. Links require native direct-target or memory-reference evidence; relative displacements and numeric constants without matching evidence remain ordinary text. A focused application test checks symbolic calls, memory operands, multi-operand branches, excluded comments and displacements. Private Wayland checks verify that linear and graph call navigation reaches 0x1040 with one history entry and preserves presentation; ordinary clicking selects 0x1009. Captures are in `target/ui/clickable-program/`. Build and warnings-denied desktop Clippy passed before the subsequent decoding implementation began.

The starter theme catalog now includes Solarized Dark/Light, Zed-based Ayu Dark/Light/Mirage, VS Code Dark and Monokai Pro. Sources and license notices are in `agents/docs/themes.md`. Catalog tests, build and Clippy passed; all seven were inspected under private headless Wayland, including context-menu interaction feedback.

Decompiler semantic identifier styling (2026-11-26):

Resolved function, local and global identifier ranges now override language-token coloring as whole names. Qualified labels no longer split into numeric/punctuation colors. Span kinds are cached when a result arrives, translated through active drafts, and styled using the current theme; selection, draft and Ctrl-hover decorations retain their own backgrounds/underlines. This uses the same retained identities as editing and navigation and does not parse displayed labels. Private Wayland capture `target/ui/semantic-identifier-style/saved.png` verifies uniform coloring of `input.part.0::値` in both declaration and use, while an actual `0x2a` constant remains numeric-colored. Build and warnings-denied desktop all-target Clippy pass.

Rust/Go reference spellings (2026-11-27):

Call and global resolution now accepts static Rust paths and Go selectors as well as C identifiers. Native call/memory evidence is still required, local receiver bindings are excluded, and multiple matching native targets remain unresolved. The Kuna adapter matches printer spellings using the pinned v1.1007 rules; Go package-relative names and encoded identifier components are distinct from native identities. Sources: [Rust printer normalization](https://github.com/Noelo-Lab/kuna/blob/v1.1007/decompiler/crates/kuna-decomp/src/p9_emit/kuna_rusttypes.rs), [Go printer](https://github.com/Noelo-Lab/kuna/blob/v1.1007/decompiler/crates/kuna-decomp/src/p9_emit/kuna_langgo.rs), and [atom emission](https://github.com/Noelo-Lab/kuna/blob/v1.1007/decompiler/crates/kuna-decomp/src/p9_emit/printc.rs). Captured real Rust/Go dotted-call output is checked into the identifier fixtures. Tests cover full qualified ranges, shadowing, ambiguous normalized names, native evidence and excluded member expressions. Unsupported/dynamic expressions remain unresolved.

Detached cold-body synchronization (2026-11-27):

Reproduced with installed `/usr/local/bin/keyd`: Kuna reports `create_virtual_keyboard` as two ranges, `0x400fd7..0x40103b` and `0x410e50..0x411000`; its line 11 maps to `0x401018`. Kirin previously discarded the returned body and recomputed the decompiler target from the program address, selecting the separate `.cold` inventory entry. Pseudocode now retains the reported ranges. Navigation within the current body preserves that decompilation, including its own selection feedback and background decode revisions. Explicit program selection of another entry still selects that entry; intervening functions are excluded. Saved comments and folded memory-reference evidence also use the full body.

A regression uses the captured keyd output and tests cold selection, explicit entry navigation, intervening code, changed analysis revisions and another image. Workspace unit tests and all five live annotation/local-rename tests pass. Private Wayland captures `target/ui/keyd-cold/selected-cold.png` and `returned-hot.png` verify navigation into the cold error path and back without replacing the parent pseudocode.

This fixes the decompiler feedback loop; global function/chunk ownership in the listing, Explorer and graph is still outstanding. IDA models entry/tail chunks and can share tails between functions ([function chunks](https://hex-rays.com/blog/igors-tip-of-the-week-86-function-chunks)). Ghidra stores discontiguous function bodies as address sets but rejects overlapping ordinary bodies ([Function API](https://ghidra.re/ghidra_docs/api/ghidra/program/model/listing/Function.html)). Kirin should retain symbols while adding evidence-backed body ownership, not merge `.cold` or `.constprop` suffixes indiscriminately. Shared selection still uses one contiguous bounding range for multiple mappings; separated selections spanning hot/cold regions need a range-set representation to avoid selecting intervening code.

Menubar typography (2026-11-27):

The menubar uses 13px labels with softened foreground and an 11px medium, muted wordmark, retaining uppercase lettering and 1px tracking. A local rem-size wrapper preserves GPUI Kit's AppMenuBar implementation and hover switching; it does not change panel typography. Root inspected dark hover-switching and light captures in `target/ui/menubar-balance/`. Desktop build and all-target warnings-denied Clippy pass.

Automatic known-function decoding implementation (2026-11-27):

Opening now verifies a compatible cache or loads the function inventory and a small entry-point seed. It no longer decodes a prefix of every executable region before showing a program. Strings are discovered by the background worker. `OpenedProgram::prepare` constructs the listing, reference index and minimap on the worker before desktop publication.

`kirin-application::decode::background` owns pending, attempted and excluded work, the latest navigation priority, fairness, pause/resume and a verified decoder session. All incomplete known functions are queued automatically. Navigation replaces the priority hint; after eight interactive boosts the queue services background work. Adjacent known functions can share a request up to 64 KiB; grouping stops at gaps, manual classifications and defined data. A partial group leaves later functions queued, so an invalid instruction does not suppress the rest of the group. Manual overrides are checked before dispatch and again before publication. Undo requeues work previously excluded by a classification. A changed baseline or classification rejects and requeues the batch. Failed attempts do not spin automatically; explicit retry remains available.

The desktop owns one coordinator per image, shared by its program panes. Closing one pane preserves another pane's work. Closing the last pane cancels workers, checkpoints accepted facts and releases the decoder's private temporary input; old-session completion cannot clear a new session's running state. Shutdown cancels outstanding processes and checkpoints accepted snapshots. Analysis activity, a determinate bar and pause/resume live in the statusbar. Initial work, strings and background decoding do not require selecting each function. Decompilation remains demand-driven.

The adapter hashes and copies the input once into a private temporary file, checks the engine version once per session, and validates decoded bytes against the loaded image. Each batch checks the original source's metadata identity; analysis always reads the verified copy. Subprocesses have a shared limit of two, with at most one background request and foreground waiters taking priority. Automatic disassembly requests have a two-second subprocess timeout; string discovery has a ten-second timeout. Snapshot/index construction and cache writes run off the UI thread. Cache checkpoints are coalesced at ten-second intervals, pause, completion and close; older in-process revisions cannot replace newer writes. The cache remains replaceable JSON, now compact and without a second serialized copy of mapped memory. Restore verifies and reloads byte backing from the source; SQLite user assertions are unchanged.

Additional scaling fixes remove the function-by-instruction scan when building listing headers, restrict CFG extraction to the relevant sorted instruction slice, and avoid looking up each Explorer object's already-known native name through another full scan. Unclassified snapshots reuse the worker-built view rather than reconstructing it in the UI. Mapped byte buffers are shared across immutable snapshots.

Measurements on an Intel Core Ultra 7 258V, 32 GiB RAM, Linux 7.2.15, Kuna 1.1007, unoptimized development build:

| Binary | Bytes | Known functions | Previous initial adapter median | New cold-cache open median | Warm initial-cache open median |
| --- | ---: | ---: | ---: | ---: | ---: |
| `/usr/bin/ls` | 153,448 | 302 | 0.942 s | 0.360 s | 0.018 s |
| `/usr/bin/bash` | 1,543,096 | 2,762 | 0.997 s | 0.341 s | 0.070 s |
| `/usr/bin/gh` | 40,882,848 | 42,378 | 18.449 s | 2.599 s | 1.409 s |

Startup medians use five runs each. Cold/warm refers to the application analysis cache, not the operating system's file cache. The old measurement calls the adapter directly; the new measurement includes initial cache persistence, but defers string discovery and most decoding. Warm timings above restore an initial cache, not a fully decoded multi-million-instruction image. Source SHA-256 values and all samples are retained in `target/benchmarks/decoding/before.json` and `after-startup.json`.

The real background worker, including full view/index construction, completed all pending `ls` functions in 1.92 s (23,036 instructions) and all pending `bash` functions in 14.47 s (253,452 instructions), with no failed functions. A 90.85 s `gh` sample attempted 8,479 functions and produced 842,695 instructions; one function encountered a real unsupported instruction and retained partial output. Peak RSS reported by `/usr/bin/time -v` was approximately 138 MiB, 290 MiB and 830 MiB respectively. The large sample was not a full completion benchmark. A separate loaded-machine sample measured individual snapshot/index rebuilds at 48–335 ms, entirely on a worker. No p95 input-to-frame or decompiler-priority latency claim is made from these measurements.

Large-image limits remain explicit. The current full-snapshot representation is memory-heavy; automatic analysis pauses when Kirin's memory reaches its allowance (Preferences → Analysis → Analysis memory; automatically 60% of the machine, keeping a tenth free). The statusbar says `Analysis paused (memory)`; resuming goes on a step further, which increases the memory allowance rather than introducing pagination. Individual functions larger than the 64 KiB automatic request budget are deferred/failed with a diagnostic and can be disassembled manually in smaller ranges; resumable giant-function analysis is not implemented. Inputs above 256 MiB, raw imports, flow-following discovery of unknown functions, incrementally updated indexes/cache storage, and metadata publication before inventory are still follow-up work. The proposed two-second large-file opening target is not met by the measured `gh` cold open. Workspace restoration of an already-large saved layout also needs separate latency profiling.

Validation includes queue fairness/pause/retry tests, rejected-completion requeue behavior, stale cache-write rejection, process cancellation, and a live Kuna regression that reaches idle without navigation, preserves an explicit undefined function, requeues it after undo, and rejects source mutation. Workspace unit/lib/bin tests and Clippy passed during integration. Private headless Wayland captures verify complete stationary analysis for `ls`, populated `gh` Explorer groups during analysis, stable entry selection as new rows arrive, and statusbar pause/resume (`target/ui/background-decoding/ls.png`, `target/ui/background-decoding-gh/inventory.png`, `paused-fixed.png`). An earlier capture revealed quadratic Explorer rebuilds; it is not used as evidence of the corrected behavior.

### Exact shared selection ranges (2026-11-27)

Decompiler multi-line selections now collect the complete mapped instructions and
merge only overlapping or adjacent ranges. They no longer fill the gap between
hot and cold chunks, or between sparsely mapped instructions. Instruction lookup
uses binary search rather than scanning the whole program on each drag update.
Linear/graph highlighting, Context details, status byte counts, listing copy,
byte copy, and classification actions consume the same selection ranges.

The classification dialog shows the exact ranges and total selected bytes.
Disassemble/Undefine validates every range before committing one undoable project
transaction; an invalid later range cannot leave earlier ranges applied. Ordinary
single-range editing retains its editable start/end fields.

Validation: application/domain tests cover canonicalization, gaps, overflow,
selection session roundtrip, mapped-instruction coverage, copy excluding gaps,
and atomic classification failure/undo. Build and warnings-denied desktop Clippy
passed. Private headless Wayland captures `target/ui/keyd-cold/multi-range.png`
and `multi-range-dialog.png` show selecting lines 11–14 of
`create_virtual_keyboard`: three ranges totaling 17 bytes, with intervening
instructions unselected and the parent decompilation retained. Global function
chunk ownership in Explorer/graph remains separate work.

The isolated Wayland apply check (`multi-range-applied.png`) also exercised the
Undefine button. Reading the isolated SQLite project afterwards confirmed only
`0x401018..0x40101d`, `0x401022..0x401027` and `0x410e98..0x410e9f` received
undefined assertions. The listing retained the intervening MOV/CALL instructions.

Welcome lifecycle captures were reviewed: `target/ui/welcome-lifecycle/closed.png`
returns to a full-width welcome with the opened binary in Recent files;
`target/ui/welcome-narrow/fresh.png` stacks introductory content in a 520px window.
The subtask's recent-file, source-check and close/reopen validation is recorded
above; this review closes the pending visual review, not multiwindow support.
