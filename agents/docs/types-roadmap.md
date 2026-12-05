# Types roadmap: composite and user-defined types

Status: in progress since 2026-11-27 (see Progress at the end). Goal: let people define,
apply and refine structs, unions, enums, typedefs and function signatures, with a
visual editor as good as Ghidra's structure editor, a C editor as a second view of
the same type (as in IDA's Local Types and Binary Ninja's type editor), and automatic
structure recovery like Ghidra's Auto Create / Auto Fill Structure. Types are listed
and managed in an Explorer category, as memory regions are.

This builds on [program-view-roadmap.md](program-view-roadmap.md). Its phase 6
designed composite listing items and built their first step: collapsible arrays.

## Where things stand

From the code and the pinned engine (Kuna 1.1007), with locations:

1. **Only built-in types exist.** `kirin_model::data::DataType` is a `Copy` enum:
   scalars (`u8`–`u64`, `i8`–`i64`, `f32`/`f64`, pointer), ASCII/UTF-16 strings, and
   arrays of one scalar (`data.rs`). There are no named types, pointers to a type,
   nested arrays or records.
2. **Kuna already accepts types.** Every decompile can take `--assert` directives,
   and Kirin already passes names and comments this way
   (`kirin-analysis/src/decompiler.rs`, `check_assertions`). The engine also accepts:
   - `typedef struct|union|enum …`, including forward declarations,
     self-reference and function-pointer fields;
   - `prototype FUNC decl` for functions, `callproto ADDR decl` for one call,
     `param F::i STORAGE decl`;
   - `type vN T` for a local, `data ADDR decl` for a global;
   - `--types FILE.h|DIR` for headers, with `--types-cpp CC` for a preprocessor.

   A declaration the engine cannot apply is reported per assertion, not silently
   dropped.
3. **Kuna reports the types it used.** With `--option structdefs on`, each function in
   the JSON carries `types: [{name, definition, size}]`: the composites, enums and
   typedefs its C names, in definition-before-use order. `structsynth` synthesizes
   `struct_N` records from field accesses, and opaque library shells such as `FILE`
   appear as `typedef struct FILE FILE; /* opaque */` (seen on `/usr/bin/true`).
   This is the raw material for automatic structures.
4. **The listing is ready for composites.** `Listing::reshape` changes one span's row
   count without rebuilding, and collapse state lives in view state
   (`ProgramView::collapsed_arrays`, `expanded_padding`). The design for struct rows,
   field paths and field addresses is in the program-view roadmap's phase 6 section.
5. **Explorer and editors have patterns to follow.** Explorer groups are independently
   expandable, with sticky headers. Memory regions has an **Edit** button that opens a
   per-program editor over project edits (`memory_ui.rs`, `region_editor.rs`). The
   Decompiler panel already hosts a code editor with C highlighting. The UI
   specification lists a dockable **Types** panel among the working views, and
   requires that inferred, imported and user-authored information stay
   distinguishable.
6. **Function signatures have no home.** The listing heading shows a prototype only
   after the function has been decompiled in this session (`PanelHub::signatures`).
   Nothing stores a user-stated signature.

## Principles

- **One type model, many views.** A type is a structured object in `kirin-model`.
  The table editor, the C text, the listing, the decompiler directives and the
  Explorer are all views of it. C is an interchange format, not the storage.
- **Types are knowledge, not analysis.** User-defined and adopted types live in the
  project database with revisions and undo, and survive reanalysis and cache loss.
  Engine-recovered types (`struct_N`, DWARF, opaque shells) are derived suggestions.
  They are shown as such and become knowledge only when the user adopts them.
- **Same bytes, same meaning everywhere.** Applying a type to an address changes the
  listing, the decompiler's view of that global, xrefs into its fields and the hover
  preview together. Never show a layout in one place that the engine was not told
  about.
- **Explicit layout first.** Reverse engineering usually knows offsets before it knows
  the full type. A field's offset is primary. C packing and alignment are a mode, not
  the only way to place fields (Ghidra's unpacked versus packed structures).
- **Nothing silent.** Deleting or resizing a type that is in use shows where it is
  used and what will change. A directive Kuna rejects is surfaced on the type, with
  the reason.

## Type model (domain)

- **Identity.** `TypeId(u64)`, stable across renames and assigned by the project.
  `TypeRef` is `Copy`, so `DataType` stays `Copy` with one new variant,
  `DataType::Typed(TypeRef)`. Derived types (pointer to X, array of X, const X) are
  interned entries in the project's type table, so `struct Node *` is one id.
- **Kinds.** `Struct`, `Union`, `Enum { size, signed, members }`,
  `Typedef { target }`, `Pointer { target, size? }`, `Array { element, count }`,
  `Function { return, parameters, variadic, convention }`, and opaque
  (`Declared { size? }`: a name with no body yet, like `FILE`). Built-in scalars and
  strings become types with reserved ids, so every place a type is chosen offers one
  list.
- **Fields.** `Field { offset, name, type, comment, bit: Option<(start, width)> }`.
  Unfilled bytes are "undefined" gaps, not padding fields. A struct also has `size`,
  a layout mode (`Explicit`, or `Packed { pack: Option<u32> }` with C alignment from
  `DataLayout` and the compiler ABI) and `alignment`. A flexible last array is
  allowed.
- **Validation.** `TypeTable::layout(id)` computes sizes and alignment and rejects
  cycles by value, overlapping fields outside unions, fields past the size in
  explicit mode, and bitfields wider than their storage. It is pure, tested domain
  code with no GUI or engine.
- **C printer.** `TypeTable::to_c(ids)` prints the forward declarations, then the
  bodies, in dependency order. Explicit-layout gaps print as
  `undefined1 _gap_0x8[4]` with offset comments. The same text feeds the code
  editor and the decompiler directives.

## Storage and history (project and application)

- Types are assertions in SQLite under a `type.<id>` key with a JSON body, so they use
  the existing `Transaction`, revision checks, undo/redo and labels ("Create struct
  Node", "Rename field next", "Delete enum Color").
- Applying a type to data is the existing classification assertion with
  `DataType::Typed`. Typing a local or a function signature is a decompiler
  annotation keyed like local renames today (function plus variable identity).
- **Provenance** on each type: `user`, `adopted` (from an engine suggestion, keeping
  its origin name), `imported` (header file name and line). Explorer and the editor
  show it.
- **Deleting or shrinking a type in use** lists its uses (data items, fields of other
  types, signatures, locals). The user chooses "convert uses to undefined bytes" or
  cancels. This is one transaction.
- The decompile cache key includes the type table's revision, so an edit
  re-decompiles affected functions. The first version re-decompiles all of them; a
  type-to-function dependency index can come later.

## User interface

### Explorer: Types category

- A **Types** group, like Memory regions. Entries are grouped by kind (Structures,
  Unions, Enums, Typedefs, Function signatures), with user categories as folders
  later. Each entry shows its name, size and a muted provenance badge. Filtering,
  virtualization and sticky headers work as in the other groups.
- A **Suggested** subgroup lists engine-recovered types that are not adopted yet
  (`struct_N`, DWARF records, opaque shells). They show in italics with an
  **Adopt** action.
- Header buttons: **New** (struct, union, enum, typedef, signature), **Import
  header…**, and **Edit** to open the editor on the selection.
- Context menu: Edit, Rename (N), Duplicate, Find uses (opens the references table
  over type uses), Copy as C, Delete.
- Double-click or Enter opens the type editor. Selecting a type highlights its
  applied data in the listing, as region selection does.

### Type editor panel

A dockable panel (the spec's Types panel), one tab per open type, bound to its
program. It has two views of one draft: **Layout** (the default) and **C**.

**Layout view (Ghidra-style).**
- A field table with these columns: offset, size, type (with completion over every
  type), name, comment. Bitfields show `bit 3:2`.
  - Inline editing everywhere; Enter commits a cell, Tab moves to the next.
  - Typing a type that does not exist offers "Create struct X" in place.
- A **layout bar** above the table: the struct's bytes as a strip, with fields in
  their type's colour, undefined gaps hatched and the selected field outlined. It
  works like the memory overview, which already handles precise spans and hit
  testing.
  - Dragging a field's edge resizes it; dragging across a gap creates a field there.
- **Toolbar.**
  - Add field at the selection or the first gap; Insert undefined bytes;
    Delete; Move up and down.
  - Split or merge undefined; Fill gap with `uN` for the best width.
  - Duplicate field ×N, which makes an array.
  - Layout mode (Explicit or Packed with pack value), size and alignment.
- **Live preview against memory.** With "Preview at 0x…" (defaulting to the
  listing cursor), the table shows each field's value from the bytes there, and the
  listing shows the composite as it would apply, without committing.
- Validation is inline, per field (overlap, past the end, cycle). Apply is disabled
  until it passes. Revert discards the draft. While focused, the editor has local
  undo; Apply commits one project transaction.
- Enums have their own layout: a member table (name, value, comment), size,
  signedness and a "flags" toggle that prints values as OR-ed members.

**C view (IDA/Binja-style).**
- The same draft as a C declaration in the code editor (the Decompiler's C
  highlighter), with offsets as comments.
- Editing the text re-parses on a short pause. Errors appear inline with line and
  column; the Layout view updates when parsing succeeds. Switching views never loses
  edits.
- Explicit-layout gaps round-trip through `undefined1 _gap_…` members and
  `/* 0x10 */` offset comments.

**Header import.** A sheet that pastes or opens a `.h` file.
- It previews the types the header would create, flags conflicts with existing
  names (keep, replace, rename) and imports in one transaction.
- `#include` and macros need a preprocessor. When a system `cc` or `cpp` is found
  it is offered, as Kuna's `--types-cpp` does. Otherwise directives are rejected
  with a clear message. Nothing requires one.

### Applying types

- **Y (Set type…)** gains every user type, with fuzzy search, kinds and sizes in the
  picker, and a size check against the selection or the next item. Typing a new name
  offers "Create struct of N bytes here", which opens the editor with an explicit
  struct of the selection's size.
- **Composite rows in the listing**, from the program-view phase 6 design:
  - `Span::Composite` lists one row per field, recursively, collapsible per path.
  - `Row::Field` rows carry the field path (`hdr.entries[3].flags`).
  - The byte cursor, selection snapping, Rename (N) and Comment (;) work on fields.
    Field names and comments edit the type; Rename on a field asks "this field in
    every Node, or a label at this address?".
- **Xrefs into fields**: references into a typed item's interior are grouped by
  field in the references table and in hover previews.
- **Decompiler**:
  - Right-clicking a variable offers **Retype…**, which sends a `type` directive.
  - Right-clicking the function name offers **Edit signature…**, which stores a
    prototype and sends a `prototype` directive. This also gives the listing
    heading a persistent signature.
  - A global used through a known type gets a `data` directive.

### Automatic structures

Three levels, from cheapest to richest:

1. **Adopt engine structures.** Decompiling with `structsynth` (on by default) and
   `structdefs` on returns `struct_N` definitions per function. Kirin parses them
   into the model as Suggested types, deduplicated by layout. **Adopt** makes one a
   user type: it can be renamed, and the decompiler's later output uses the adopted
   name, because Kirin then asserts it.
2. **Auto create structure** (Ghidra), from a decompiler variable.
   - Right-clicking a pointer variable offers *Create structure from uses*. Kirin
     asks the engine for the variable's recovered pointee layout and opens it in the
     editor as a draft. Accepting it retypes the variable as a pointer to it.
   - Open question for the probe below: whether Kuna can report one variable's
     pointee layout directly. Otherwise Kirin re-decompiles with `type vN void *`
     and reads `structsynth`'s record for that variable, or infers the layout from
     the instructions' memory references (base and displacement, width).
3. **Auto fill structure** (Ghidra).
   - From any function that uses a pointer to an existing struct, merge the field
     accesses it shows into that struct. New fields go into undefined gaps; conflicts
     are listed, not forced.
   - Run over several functions, this grows a type the way people do by hand.

## Phases

Each phase ends with unit tests and fakeland checks of the mouse and keyboard paths,
both themes, a narrow window and a polish-audit entry.

**T1. Model, storage and C printer.**
- `kirin-model::types`: ids, kinds, layout and validation, the C printer, and
  `DataType::Typed`.
- `kirin-project` and `kirin-application`: assertions, undo, provenance and a use
  index.
- No UI. Acceptance: a struct with a nested array, a pointer to itself and a
  bitfield round-trips through storage. It prints C that Kuna accepts as a
  `typedef` directive (live test).

**T2. Explorer Types category and the Layout editor.**
- Create, rename, duplicate and delete with uses shown.
- The field table, layout bar, toolbar and validation, plus the enum editor.
- Acceptance: build a 0x40-byte header struct entirely by keyboard, then by mouse on
  the layout bar.

**T3. Applying types to data.**
- Y picker with user types, "create struct here", composite listing rows and
  collapse, field cursor, field rename and comment, field xrefs, and live preview.
- Acceptance: on a raw image, type a table of 12 `struct Entry` and read each field
  in the listing. The rows stay virtualized for a 100k-element array.

**T4. Decompiler integration.**
- Directives for referenced types (transitive closure, forward declarations
  first), typed globals, retyped locals and signatures.
- Edit signature and Retype commands, and the persistent heading signature.
  Per-type rejection messages come from `assertions`.
- Acceptance: after defining `struct Node` and retyping a parameter, the decompiler
  shows `n->next->val`, and Undo restores `*(long *)(a0 + 8)`.

**T5. C view and header import.**
- A Rust C declaration parser in `kirin-application::types::c` covering:
  - structs, unions and enums; typedefs; pointers, arrays and function pointers;
  - bitfields, `__attribute__((packed, aligned))` and `#pragma pack`.
- Two-way sync with the Layout view, and the header import sheet with conflicts.
- Acceptance: paste a 30-type header (with forward declarations and function
  pointers), import it, edit one type in C, and see the table update.

**T6. Automatic structures.**
- Suggested types from `structsynth`; Adopt.
- Create from variable uses; Auto fill from more functions.
- Acceptance: on an installed binary, adopt a synthesized struct, rename two fields,
  and see the names in every function that uses it.

**Later.**
- Type libraries: bundled libc/POSIX/WinAPI declarations, and export as a header.
- Importing DWARF and PDB types when the loader exposes them.
- Category folders and drag-and-drop onto the listing.
- Operand-to-field display in the disassembly (`[rdi+0x8]` reads `.next`).

## Engine probe (done 2026-11-27)

Kuna 1.1007 on `/usr/bin/ls` (153 KB), under a 6 GB address-space cap:

- `decompile-all --option structdefs on` took 9 s. Its 302 functions named 41 types:
  synthesized records such as `struct_26` (176 bytes: `char *field_0x0`,
  `long field_0x70`, …) and opaque shells (`FILE`, `tm`, `DIR`, `sigset_t`).
  Each function's `variables[]` reports `type` (`struct_26 *` for both parameters
  of `sub_dc70`).
- `struct_N` numbers depend on decompile order, and a single-function decompile
  recovers only the fields that function touches (`struct_0`, 128 bytes, for the
  same record). **Suggestions are matched by layout, never by name.**
- A user `typedef struct fileinfo {…};` plus `prototype 0xdc70 int f(struct
  fileinfo *a, …)` replaces the synthesized type completely
  (`b->mtime < a->mtime`, `a->name`). `type a0 struct fileinfo *` retypes one
  variable by its printed name. A declared struct with the same layout is **not**
  reused automatically, so Adopt retypes the variables that used the suggestion.
- Accepted: bitfields, unions, enums with an underlying type
  (`enum E : unsigned char`), self-reference, function-pointer fields, nested
  arrays, arrays of records. **Rejected:** a plain alias
  (`typedef unsigned long size_tt;`), redefining a record already declared in the
  same run, and any packing attribute.
- Kuna lays records out with natural C alignment and adds `_pad` members itself.
  Kirin therefore sends: aliases expanded to their target, explicit gaps as
  `unsigned char _gap_0x…[n]`, and a field that natural alignment cannot place
  (or whose alignment exceeds the record's size) as an `unsigned char` array of
  its size. The type is marked as approximated for the decompiler.

## Decisions to make

1. **Storage.** Recommended: types as project assertions (`type.<id>`) in the
   existing SQLite store, with the same history as everything else. The alternative
   is a separate types table outside the assertion history.
2. **Editor placement.** Recommended: a dockable Type editor panel (one tab per
   type), as the UI specification's Types panel. The alternative is a per-program
   window like Memory regions. A panel can still be moved to its own window.
3. **Default layout mode.** Recommended: explicit offsets (Ghidra's unpacked
   structures) for new structs, with Packed as a toggle. C imports default to
   Packed with the target ABI.
4. **C parser.** Recommended: Kirin's own declaration parser, so the editor validates
   while typing and works without the engine; Kuna stays the final judge on
   decompile. The alternative is round-tripping every edit through Kuna's
   `--types`.
5. **Engine suggestions.** Recommended: list `struct_N` suggestions automatically
   under Suggested, but never apply or rename anything without Adopt.

Decisions taken (2026-11-27): 1, 3, 4 and 5 as recommended. Decision 2 went the
other way: the editor is a per-program **Types window** (like Memory regions),
opened from Explorer's Types group, the Y form, the decompiler and Adopt. It
keeps one window per image and avoids a second editing surface competing with
the dock. Suggestions are not an Explorer subgroup: the decompiler toolbar shows
them for the function on screen (below).

## Progress

Done, with unit tests, live tests (`tests/user_types.rs`, ignored by default)
and fakeland checks under `target/ui/types-window/`, `types-decompile/` and
`types-adopt/` (all `target/debug/kirin`):

- **T1.** Domain model, assertions in the `kirin.types` space with undo, the C
  printer, `DataType::Typed`.
- **T2.** Explorer Types group (`keyword · size`, context menu Edit / Copy as C /
  Delete, an Edit button). The Types window: New (structure, union, enum,
  typedef), Duplicate, Delete, header (name, size, comment), field table with
  gaps (a click prefills the offset), layout bar, Pack and reorder, enum Flags,
  and a keyboard-first field form (Enter adds, focus returns to Type).
- **T3 (part).** The Y form accepts user types (`Node`, `struct Node[4]`) and
  offers "New structure of N bytes" over a selection. Typed data lists as a
  composite heading with indented field rows that collapse; the item takes the
  symbol's name.
- **T4.** `decompile::type_annotations` sends `typedef` declarations for every
  referenced type, `data` for typed globals the body touches, `type` for retyped
  locals and `prototype` for saved signatures. Directives use the project's type
  table, so an edit in the Types window reaches the next decompile before the
  program is recomposed. Engine rejections become decompiler warnings.
  Decompiler context menu: **Retype {local}…** and **Edit signature…**
  (`signature_ui.rs`); both offer "Use the decompiler's …" to clear. Local types
  bind to the variable's evidence, like local names.
- **T5.** `kirin-application::types::c` parses structs, unions, enums,
  typedefs, pointers, arrays, function pointers, numeric `#define`,
  `#pragma pack`, `__attribute__((packed))`, and Kirin's own printed offsets
  and gaps. The Types window's **C** tab round-trips a type; **Import C…** takes
  pasted C or **Open header…**, previews what it defines and replaces, and
  imports as one undoable step. It is not a preprocessor.
- **T6 (part).** `types::suggest` turns the engine's `struct_N` records into
  proposed types (`{function}_rec{N}`, engine filler bytes left undefined, a
  self pointer pointing at the new type, other records as `void *` or bytes) and
  hides any whose layout a project type already has. The decompiler toolbar's
  `{} N` menu lists them with the locals that use them; **Adopt** creates the
  type and retypes those locals in one step, then opens the Types window.

Engine notes found on the way:

- The `data` directive takes no trailing semicolon (`data 0x402000 struct
  Config config`); with one, Kuna rejects it as a syntax error.
- `type` needs the selector the code prints (`a0`), not the inventory name
  (`param_1`).
- `structsynth` (default `locals`) declines a base that reaches a phi, so loop
  walkers such as `while (n) n = n->next` get no record; straight-line readers
  do. `kuna decompile` numbers records per process, so suggestions match by
  layout only.

Since then (all checked in fakeland with `target/debug/kirin`, under
`target/ui/types-fields/`, `types-adopt/` and `arrows-region/`):

- **T3.** N and ; on a field row (past the item's start) rename or comment the
  field in its type; right-clicking any field row offers Rename field, Field
  comment and Edit type, which covers a first field at offset 0. Field comments
  show in the listing's comment column. Field rows already carry Xrefs counts
  through ordinary address references. The Y form previews what it will define
  as you type (`struct Config[2]: 0x30 bytes, 0x402000–0x402030 · 4 fields`).
  Unit test: 12 `struct Entry` read field by field, and a 100k-element table
  lists in about 40 ms in a debug build because rows are computed on demand.
- **T4.** Saved signatures show on function headings across restarts; a
  decompiled prototype from this session takes precedence, so headings use the
  decompiler's spelling. A signature covers its parameters, so a saved retype
  of a covered parameter is not sent beside it (it failed once the prototype
  renamed `a0`).
- **T5.** Unit test: a 30-type header (forward declarations, function-pointer
  typedefs and fields, packing, anonymous typedefs) parses without warnings,
  every type is valid, Kirin's C reads back identically, and editing one type
  in C changes only that type. Records laid out by C rules now follow a member
  that changes size (`TypeTable::reflow`); hand-placed layouts are kept.
- **T6.** A suggestion that a project type already contains (every field at
  the same offset and size) offers **Use {type}** for that function's locals,
  so functions that read different parts of one record share it. Live test on
  `/usr/bin/ls`: one record adopted in `0xda10` and used in `0xda70` and
  `0x10bb0`; two renamed fields appear in all three.
- The Types window has a **View → Types…** command, a sidebar that narrows with
  the window, scaled table columns and a wrapping field form. It was checked at
  560×480 in Default Dark. Explorer rows use the same row layout
  (`sidebar_row.rs`).

- T6 levels 2 and 3 (`kirin-application/src/types/uses.rs`,
  `decompiler_panel/structure_from_uses.rs`): right-clicking a decompiler local
  offers *Create structure from vN's uses*; a local already pointing at a user
  structure offers *Auto fill S from vN's uses* instead. Both decompile the
  function once more with the local typed `void *`, which makes every access a
  cast at a constant offset (`((int *)a0)[4]`, `*(short *)&v1[5]`,
  `*(int *)((long)a0 + 1)`), and read those spellings. Copies of the pointer
  count as the same base, variable indexes are arrays rather than fields, and a
  pointer loaded back into the base becomes a self-link (`struct S *`). This
  works for loop walkers where structsynth declines (phi bases). Create adopts
  the structure (`{function}_{selector}`) and retypes the local in one undoable
  step, then opens it in the Types window. Auto fill adds fields only in
  undefined bytes, grows the structure for accesses past its end, and lists
  disagreeing accesses in a warning toast without changing them. Live test:
  `structures_from_uses_and_auto_fill`.

- Second design pass: the layout table is edited in place like a spreadsheet,
  with a blank row for new fields and members (Ghidra's model), the bar is
  painted like the memory map, the header is one row with a Layout/C tab bar,
  and C comments above a type round-trip as its description. See the
  2026-11-27 polish-audit entry.

Not done yet:

- Headings fall back to Kirin's C spelling (`long long`, `struct X *`) for a
  saved signature until the function is decompiled in the session.
