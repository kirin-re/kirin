# Program view roadmap: annotation workflow

Status: phases 1–5 and the phase 6 key are implemented (2026-11-27); see
[Status](#status) at the end for what landed, what was deferred and the phase 6
design. The findings below describe the view before this work. Goal: make the program view
a comfortable place to classify bytes, define functions, name and comment things, and
read the result, for people arriving from IDA, Binary Ninja or Ghidra and for
beginners. It precedes custom types (structs, enums, unions, arrays), and phase 6
lists what that work needs from the listing.

[program-view-plan.md](program-view-plan.md) remains the history of what was built;
this document is the forward plan.

## Where the view stands

Reading is in good shape: virtualized linear listing and graph, syntax colors,
symbolic operands, Ctrl-click and Enter to follow, Back/Forward, Go To (G), references
(X), inline xref counts, shared selection with the decompiler, user names and comments,
typed data with a Define data submenu, Disassemble (C) and Undefine (U) with undo.

Annotating is where it falls short. Findings from the code, with locations:

1. **The row is the smallest selectable unit.** A click or drag selects a row's start
   address and its whole row (`program_panel.rs`, row `on_mouse_down`). An
   unclassified row holds 16 bytes, so a byte inside it cannot be the cursor, the
   start of a selection, or the target of Define data or Disassemble. Only the byte
   inspector (Ctrl+H) addresses single bytes, and it is a separate window.
2. **Unclassified rows are not aligned.** They are cut every 16 bytes from wherever
   the gap starts (`Span::row` in `kirin-model/src/program.rs`). After a 3-byte item
   the rows run 0x1003, 0x1013 and so on, so columns never line up with addresses.
   Because of item 1, data at a 16-byte boundary inside such a gap is unreachable.
3. **Disassemble is linear and bounded by the selection.** C on one row decodes those
   16 bytes and stops (`decode_range_mut(.., follow_flow: false)`). In all three tools
   C on one address follows control flow from it.
4. **Functions cannot be edited.** There is no create, delete, resize or "does not
   return" command. Classification can only remove a function start
   (`classification.rs::compose`). Raw images make this acute: analysis guesses
   functions, and a wrong guess cannot be corrected.
5. **The common annotation actions have no keys.** Rename, comment, define data, create
   function and array have menu entries but no shortcuts, unlike C/U/G/X/Enter.
6. **Keyboard movement is incomplete.** Only Up/Down (plus Shift) move the cursor.
   There is no Left/Right, Home/End, PageUp/PageDown, or move-by-byte in raw rows.
7. **Unclassified runs are noisy and flat.** Every row repeats "unclassified", and a
   long run of padding takes as many rows as real data.
8. **No branch arrows, no auto-labels at branch targets, no same-token highlight.**
   The linear view gives no visual sign of where a jump goes; the gutter arrows of
   Ghidra and Binja (and IDA) and these labels do most of the work of making
   disassembly readable in the other tools.
9. **Bookmarks exist in project storage** (`Property::Bookmark`) but have no UI.

## Principles

- **The cursor is an address, not a row.** Every command acts on the selection, or
  else on the item or byte under the cursor. The context menu already follows this
  rule for classification; extend it to everything.
- **One key, one action, the same everywhere.** Linear, Graph and the decompiler share
  bindings where the action makes sense. The menus, palette and tooltips show the key.
- **Familiar defaults over a configurable maze.** Choose keys that most of IDA, Binary
  Ninja and Ghidra agree on. Keymap presets can come later (see Decisions).
- **Beginners see the action, experts use the key.** Every keyboard action is also in
  the context menu and the palette, with an explanation when it is disabled.
- **User edits are assertions.** New edit kinds (function bounds, bookmarks) follow the
  existing rules: SQLite, revision checks, undo/redo, survive reanalysis.

## Phase 1: byte-addressable cursor and selection (the blocker)

Fixes findings 1, 2 and 6. Every later phase builds on this.

- **Aligned unclassified rows.** A gap's first row runs to the next 16-byte boundary,
  then full aligned rows follow, then a short last row. Byte columns then sit at fixed
  offsets (column = address mod 16), as in a hex editor. A partial row pads the
  missing columns. This is a change to `Span::rows` and `Span::row` in the domain, with
  listing-index tests for row lookup, row count and address-to-row mapping.
- **A byte cursor in raw rows.** Each hex byte and ASCII character is a hit target.
  A click sets the cursor to that byte; Shift+click and drag extend at byte
  granularity, also across rows and into or out of items. A selection that partly
  covers an instruction or data item snaps outward to the whole item, as row
  selection does now. Show the cursor byte with a distinct outline, and mirror the
  hex/ASCII pair as the byte inspector does.
- **Keyboard movement.** Left/Right move by byte in raw rows and by item elsewhere.
  Up/Down move by row and keep the column in raw rows. Home/End go to the start or
  end of the row, Ctrl+Home/End to the start or end of the region, and
  PageUp/PageDown by a viewport. Shift extends with each of these.
- **Commands act on the cursor byte.** With no selection, Define data, Disassemble,
  Undefine, Rename and Comment use the address under the cursor, not the start of
  its row. Default lengths come from the type (u32 is 4 bytes), not from the row.
- **Status bar**: show the cursor address and, for a selection, its start, end and
  length (partly there now).

Acceptance: in a gap that starts at 0x1003, select 0x1010..0x1014 with the mouse and
with the keyboard, press D for a dword, and get a u32 at 0x1010 with the rows on both
sides still aligned. Test narrow windows, both themes, Graph-mode fallbacks, and huge
gaps (virtualization must still hold).

## Phase 2: annotation keys and smarter commands

Fixes findings 3 and 5. The proposed keys are where the three tools agree, or where
two of them do and the third has no conflict:

| Action | Key | IDA | Binja | Ghidra | Notes |
| --- | --- | --- | --- | --- | --- |
| Rename | N | N | N | L | Works on functions, data, labels and locals in the decompiler. |
| Comment | ; | ; / : | ; | ; | Same editor as now. |
| Define data / cycle size | D | D | D | B/T | Repeated D cycles u8 → u16 → u32 → u64 at the same address; Shift+D goes back. |
| String | A | A | A | ' | ASCII, terminated at NUL or the selection end. |
| Array | * | * | (menu) | [ | Opens a form: element type from the item under the cursor, count suggested from the selection or the next item. |
| Create function | P | P | P | F | See phase 3. |
| Disassemble | C | C | C | D | Existing key; behaviour changes below. |
| Undefine | U | U | U | C | Existing key. |
| Go to / references / follow | G, X, Enter | G, X, Enter | G, X, Enter | G, Ctrl+Shift+F | Existing. |

- **Disassemble follows flow from one address.** C with no range selection starts
  recursive descent at the cursor, using the decoder's existing
  `follow_flow`. It is bounded by known items and functions and by the existing job
  budget, and stays one undo step. C with a range selection keeps today's
  exact linear decode, which is how all three tools treat an explicit selection.
- **Define data on code asks first.** Today, defining over instructions silently
  replaces them. Ask for confirmation when the range covers code, as IDA does.
- **Show keys everywhere.** Context menu items, palette entries and button tooltips
  show the binding. Add a Help → Keyboard shortcuts sheet, generated from the command
  registry so it cannot drift.

## Phase 3: functions as editable objects

Fixes finding 4.

- **Create function (P)** at the cursor. Analysis decodes from there with flow and
  sizes the extent; on ARM raw images it takes the mode from the cursor's
  instruction or asks. **Delete function** removes the function but keeps its code.
  Both are assertions that survive reanalysis, like classifications.
- **Edit function…** form: name, start and end (with an "end at last reachable
  instruction" helper), does not return, and ARM/Thumb mode on raw ARM images. The
  form replaces the current gap: there is no way to correct `noreturn`, which
  changes flow everywhere the function is called.
- **Function heading row**: show the decompiler's signature when available, the
  function comment, xref count and size, and make the row a target for all
  function commands.
- **Model change**: a `kirin.function` assertion kind (start, optional end,
  noreturn, isa). Background decoding treats asserted starts as seeds and asserted
  ends as bounds, and never deletes an asserted function. Undo/redo covers the edit.

## Phase 4: a more readable listing

Fixes findings 7 and 8. Each part stands alone.

- **Branch arrows in a gutter** left of the address column, as in Ghidra, Binary Ninja
  and IDA. Each jump within the function draws an arrow from the branch to its
  target. Arrows nest in lanes so they don't cross needlessly, backward jumps
  (loops) are visually distinct, and conditional vs unconditional jumps differ the
  same way the graph's edges do. Arrows whose other end is off screen run to the
  gutter edge with a marker, so they still say "jumps far down". The arrow for the
  instruction under the cursor, and those landing on it, are highlighted. Clicking an
  arrow follows it. Data comes from the existing reference index (branch kinds) and
  is computed per visible window, never per render over the whole function, so huge
  functions stay virtualized. Calls get no arrows (they leave the function).
  The gutter hides in narrow views and can be turned off in Preferences, like
  the byte column.
- **Auto-labels at branch targets** inside functions (`loc_1234`, muted, renameable
  with N). Operands already prefer names, so jumps start reading as `b loc_1234`.
- **Same-token highlight**: clicking a register, name or constant highlights its other
  occurrences in view, in Linear, Graph and (for names) the decompiler.
- **Quieter unclassified runs**: one header row per run ("Unclassified,
  0x1003–0x2000, 3.1 KiB") with no per-row label. Runs of padding (zeros, 0xff,
  nop/int3/udf) collapse to a single "padding × N" row that expands on click or Right.
  This was already listed as "padding expansion" in the implementation status.
- **Sticky function heading** while scrolling inside a function (implementation-status
  remaining work).
- **Hover previews** of a target's first lines or data value after a short delay,
  for operands and xref counts.

## Phase 5: navigation aids

- **Bookmarks** (Ctrl+D, matching Ghidra): toggle at the cursor, with an optional
  note, shown in a gutter mark and an Explorer group. Uses the existing
  `Property::Bookmark`.
- **Jump list**: "Next unclassified" and "Next data/code" (IDA's Ctrl+U/Ctrl+D style
  navigation, under Navigate) for working through a raw image.
- **Escape**: clear the selection first. Whether a second Escape goes back is a decision
  below.

## Phase 6: groundwork for custom types

The types project needs these from the listing. Design them now, build them with types:

- **Composite items**: a data item that lists as several rows (struct fields, union
  members, nested arrays) and can be expanded and collapsed. Arrays already list as
  one object over many rows (`Span::Array`); generalize that with per-item expansion
  state kept in view state, not project knowledge.
- **Field addresses**: the byte cursor from phase 1 lets a field be the cursor
  target, so Rename and Comment can act on a field and xrefs can point into one.
- **A type key**: Y ("set type", as in IDA and Binja) opens a type picker at the
  cursor. Until types exist it offers the built-in scalars, strings and arrays.
- **Operand-to-field display**: `[r0, #8]` shows `.field_name` once a pointer type is
  known. This depends on types and on decompiler information, so it is listed here
  but scheduled with types.

## Order and size

1. Phase 1 first. It is the blocker the user reported, and phases 2, 3 and 6 assume
   an address cursor. Mostly domain listing indexing plus program-panel input; moderate.
2. Phase 2 next. Small per key, with one engine-facing change (flow-following C).
3. Phase 3. Needs a new assertion kind and changes to background decoding; the
   largest step before types.
4. Phases 4 and 5 can interleave with phase 3 or follow it. Branch arrows,
   auto-labels and same-token highlight give the most for their size, and arrows
   need only the existing reference index, so they can start in parallel with
   phase 1.
5. Phase 6 lands with the types project.

Each phase ends with fakeland checks (`agents/tools/fakeland_session.sh`) of the mouse and
keyboard paths, both themes and a narrow window, and an entry in
`agents/docs/polish-audit.md`.

## Decisions to make

1. **Keymap.** Recommended: one default set as above (IDA/Binja-aligned, since Ghidra's
   keys disagree with both), with selectable presets later only if asked for.
2. **Escape.** Recommended: Escape clears the selection, and Escape with nothing
   selected goes back (IDA and Binja). The alternative is Escape never navigating.
3. **D on existing data.** Recommended: cycle the size in place, as IDA and Binja do,
   rather than always opening the type menu.
4. **Row width.** Recommended: keep 16 bytes for unclassified rows and make it a
   preference only if asked for.

The four decisions above were accepted as recommended.

## Status

Implemented 2026-11-27. Checked in fakeland against `target/debug/kirin` (with
`CARGO_TARGET_DIR` unset) on `/usr/bin/true`.

**Phase 1.** Unclassified rows are aligned to 16 bytes (`Span::row`). Each byte cell
is a hit target, with a byte cursor and byte-granular Shift/drag selection that snaps
outward over items. Left/Right, Home/End, Ctrl+Home/End, PageUp/PageDown and Shift
variants come from `kirin_application::program_view::cursor`. Commands act on the cursor byte.
Holding a drag at the listing's top or bottom edge auto-scrolls: within 24 px of an
edge, byte cells stop extending under the pointer and the scroll tick extends instead.

**Phase 2.** Bindings: N, ;, D (cycles u8→u64 in place) and Shift+D (backwards), A,
\*, Y, P, Alt+P and C/U. With no range selected, C follows flow from the cursor
(`Kuna::reachable_code`); with a range, it decodes linearly as before. Define data
over code asks for confirmation. Menus, the palette and tooltips show keys, and
Help → Keyboard shortcuts is generated from the command registry plus
`commands::listing_keys`.

**Phase 3.** Create function (P), Edit function… (Alt+P: start, end with a
"fit to reachable code" helper, does not return, ARM/Thumb on raw ARM) and Delete
function. Each is a `FunctionEdit` assertion stored under the `analysis.function`
property, applied in `compose` before saved code is decoded, so it survives
reanalysis. Each edit is one undo step. `Program::function_at` returns the innermost
function.

**Phase 4.**
- **Branch arrows.** Drawn in a gutter (`branch_arrows.rs`; drawing in
  `program_panel/arrows.rs`), cached per image and revision and laid out per visible
  window. Lanes put the shortest branch innermost. Conditional branches are dashed,
  loops use the info colour, and the active arrow is solid. Only the active arrow
  colours its endpoint rows' gutter border. Lines are pixel-snapped quads, so they
  stay crisp at any zoom. Clicking an arrow follows it. Arrows hide below
  `MIN_LISTING_WIDTH` and can be turned off in Preferences.
- **Auto-labels and highlight.** Unnamed branch targets read `loc_…` in operands and
  carry a muted label after the row. Clicking a token highlights the same token in
  view.
- **Sticky heading.** The function heading is drawn by the list itself
  (`kirin_application::program_view::sticky`), so it pins like CSS `position: sticky` and the next
  heading pushes it out. Navigation and keyboard movement keep their target below it
  (`reveal_top`).
- **Region headings.** Each memory region starts with a heading row: name,
  permissions, range and size (`Row::Region`). It uses a muted band and a heavier
  border than function headings. `row_for_address` steps over it, and a region
  whose start falls inside an item gets no heading.
- **Section borders.** A run's heading pins like a function's
  (`sticky::section`). The last row of a function or headed run draws a closing
  border, unless the next row is a heading.
- **Quieter unclassified runs.** A run of 32 bytes or more gets one heading row
  (`Row::Gap`). Four or more whole lines of 00, ff or cc collapse to one
  `Row::Padding` row. It expands on double-click, Right or the context menu, and
  collapses from the context menu. Expansion is view state (`ProgramView::
  expanded_padding`); it is kept across reanalysis but never stored in the project.
  Toggling shifts only later spans' row offsets, and zero-fill tails are never read,
  so terabyte BSS collapses instantly.
- **Decoded filler.** Two or more nop/int3/udf instructions outside every function
  collapse to "Padding: int3/nop × 3 · 5 bytes". Expanded, they show their real
  instruction rows (`Fill::Code`). Filler inside a function extent stays visible.
  Kuna's ELF extents usually absorb alignment filler, so this mostly shows on raw
  images, where functions end at their last reachable instruction.
- **Function heading signature.** Once a function has been decompiled this
  session, its heading shows the prototype (`decompile::signature`, without
  comments or `__attribute__` groups). Prototypes are kept in the panel hub by
  image and start; they are not persisted.
- **Hover previews.** Resting on an operand link (450 ms), in Linear or Graph,
  shows the target's first lines within its function or data item. Resting on an Xrefs count lists the first
  eight sources as `function+offset · kind`. The text comes from
  `kirin_application::program_view::preview`, and `program_panel/hover.rs` draws the card.
- **Zoom.** Ctrl+0 resets to 100%, in Linear and Graph.
- **Key repeat.** Pressing Shift while an arrow key repeats starts extending the
  selection, and releasing it stops. A held key repeats its original keystroke,
  so extension reads the live Shift state, in the listing and the byte inspector.

**Phase 5.** Ctrl+U goes to the next unclassified byte, Ctrl+Alt+D to the next data
and Ctrl+Alt+C to the next code. Escape clears the selection, and with nothing
selected goes back.

**Deferred or changed:**
- **Bookmarks.** Built, then removed at the user's request ("those will come
  later"). `Property::Bookmark` storage is unchanged.
- **Composite items.** The first step of the design below is built: arrays
  collapse to one row (`u8[48] {…}`) and expand again from the context menu or
  with Right. Which arrays are collapsed is view state
  (`ProgramView::collapsed_arrays`) and survives reanalysis. Struct and union
  fields wait for types.

### Phase 6 design: composite items

The listing already has the pieces. `Span::Array` lists one item over many rows.
`Span::Padding` is a span with an `expanded` flag whose row count depends on that
flag. `Listing::set_padding_expanded` changes only the row offsets of later spans.
`ProgramView::expanded_padding` keeps expansion in view state and reapplies it after
reanalysis (`keep_padding`). `Listing::reshape` already toggles both padding and
arrays (`Span::Array::collapsed`). Composite items generalize these:

- **Span.** `Span::Composite { address, type_id, layout: Arc<TypeLayout>, expanded:
  Arc<BTreeSet<FieldPath>> }`. Collapsed, it is one row (`name: Type {…}`). Expanded,
  it is one row per visible field, recursively; nested arrays reuse `Span::Array`'s
  per-row element arithmetic. `rows()` is computed from the layout and the expanded
  set, with a prefix-sum table per composite so `row(offset)` stays O(log fields).
- **Rows.** `Row::Field { address, length, path, label, display }`, where `path`
  is a field path such as `hdr.entries[3].flags`. `byte_len` makes the byte cursor and
  selection snapping work unchanged. `row_for_address` maps an interior address to
  its innermost visible field, or to the composite's row when collapsed, as
  `Span::Padding` does now.
- **Expansion state.** A view-state map from item address to expanded paths, a
  generalization of `expanded_padding`, toggled with Right/Left, double-click or the
  context menu. Generalize `set_padding_expanded` into `set_expanded(address, path,
  bool)`. It is never project knowledge.
- **Field addresses.** Rename and Comment on a field row store their assertion at
  `(item address, field path)` rather than at a raw address, so they move with the
  type. Xrefs into the item's interior are already gathered by
  `references::Index::incoming_item`, and can be bucketed by field.
- **Type key.** Y already opens the type form at the cursor with the built-in
  scalars, strings and arrays (`classification_form::open_type`); user types join that
  list.
- **Operand-to-field display.** `[r0, #8]` shows `.field` once a register's pointer
  type is known. This needs decompiler type propagation and is scheduled with types.

