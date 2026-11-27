# Working on Kirin

## Start here

Kirin is a native Rust binary-analysis application using GPUI Kit and Kuna. Read
`docs/ui-specification.md`, `docs/implementation-status.md`, `docs/polish-audit.md`,
and the relevant parts of `docs/program-view-plan.md` before substantial changes.
`docs/graph-design-review.md`, `docs/ui-review.md`, and `docs/themes.md` provide
additional context. Older planning sections describe historical gaps; compare them
with current code and recent audit entries before treating them as outstanding.
Read applicable instructions in `skills/`; `skills/SKILL.md` contains prose guidance.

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
  user to **400 × 320**, and Explorer's memory-management button to **Edit**.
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
KIRIN_KUNA="$PWD/runtime/kuna/kuna" cargo test -p kirin-kuna --test live -- --ignored
KIRIN_KUNA="$PWD/runtime/kuna/kuna" cargo test -p kirin-application --test raw_import -- --ignored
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

- **kirin-domain**: semantic locations, selections, immutable program snapshots,
  backing bytes, functions, references, pseudocode metadata, loader interpretation.
  Keep it independent of GUI, filesystem, process, and runtime APIs.
- **kirin-kuna**: the pinned engine protocol, process cancellation/budgets, loader
  metadata, validation, instruction conversion, decoding and decompilation. Do not
  make desktop widgets construct engine command lines.
- **kirin-project**: SQLite persistence, assertions, revisions, undo/redo, durable
  extension data. Keep user knowledge separate from replaceable derived analysis.
- **kirin-application**: headless workflows, commands, knowledge composition,
  selection/navigation behavior, caching, background scheduling, projections.
- **kirin-desktop**: GPUI entities, windows, focus, rendering and interaction.
  Prefer small feature modules over growing `main.rs` or panel implementations.

Kuna is the sole analysis backend. Ghidra is a comparison/reference implementation,
not a second backend or a project-format compatibility target. Do not build a
speculative multi-backend abstraction.

## Storage, identity and history

Projects are SQLite `.kirin` files. The user explicitly rejected a JSON project
format and did not request migration from the discarded format. Separate cache,
workspace-layout, preferences and recent-file JSON are not the project database.
Structured extension payloads can live inside SQLite.

Preserve these distinctions:

- Immutable source bytes and their content hash.
- Loader interpretation: architecture, ISA mode, base, entry and initial mapping.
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

Avoid serializing full mapped byte buffers into the analysis cache. Cache writes
must not allow an older snapshot to overwrite a newer published revision.

## Analysis and performance

Kuna is pinned to **1.1007**, bundled at `runtime/kuna/kuna`. Verify compatibility
rather than silently accepting a different executable. `KIRIN_KUNA` selects an
explicit engine for tests. The bundled binary embeds processor specifications;
`kuna specs` is not a language catalog.

- Keep expensive IO, hashing, analysis and indexing off the GUI thread.
- Preserve cancellation and generation guards. Never publish results for an old
  open request, closed source view, or different image.
- Retain original byte backing independently of decoded instructions. Undecoded
  bytes are available bytes with no instruction/data classification, not holes.
- Keep listing rendering virtualized. Avoid scanning full inventories or cloning
  instruction strings on every row/render. Shared `Arc` backing and indexed range
  lookups are deliberate existing optimizations.
- Background known-function decoding is bounded, cancellable, fair and supports
  pause/resume. Large functions may be deferred; do not remove budgets to make a
  fixture appear complete.
- Inputs above 256 MiB still require paginated/bounded backing work. Do not lift
  the guard without measuring memory and indexing costs.
- Distinguish loader facts, user overrides and analysis exclusions. Remapping bytes
  must not leave stale instructions or decompile against a different native map.
- Benchmark representative installed binaries, not only the tiny sample. Record
  file size/hash, engine version, cold/warm state and what the timing includes.

## Memory blocks

ELF sections and segments describe overlapping bytes. The resolver produces
nonoverlapping primary blocks: section names take precedence for equivalent
file-to-memory mappings, while containing load-segment permissions usually win.
Segment remainders are legitimate mapped gaps, not duplicate copies. Conflicting
or alternative mappings are preserved in separate overlay address spaces.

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

## Raw import: implemented at this handoff

Entry points: File → Import raw binary, welcome-screen action, or
`kirin --import-raw PATH` to open the form. The form supplies architecture/endianness,
ARM/Thumb mode, hexadecimal base and entry, initial block name and writability.
Blank entry uses the base. The whole file initially maps at file offset zero as
readable/executable memory; use the existing memory manager to split/name blocks
and adjust permissions afterward.

Presets cover x86-32/64, AArch64, ARM/Thumb, MIPS32 LE/BE, PowerPC32 BE and RV64GC.
Only known byte-addressed presets are exposed. Word-addressed targets and x86
real-mode segment setup require additional modeling, not merely another dropdown
entry. Persist stable target/ISA identifiers, not presentation labels.

Kuna raw flags must accompany discovery, incremental/background decode and
decompile. `--entry` is accepted by `functions`, but **not** `raw-pcode`; decompile
uses its positional address. Kuna's CLI raw loader maps one contiguous executable
range and performs native direct-call discovery. XML `binaryimage` support found
in lower-level source was not usable through the tested CLI object-loading path.
Do not claim arbitrary user maps are reflected in the engine.

Raw provenance is persisted in SQLite extension `kirin.raw-import`, including the
source path and settings. Recent raw entries reopen that project and display the
source name. Cache-free reopening rebuilds from SQLite. Failed function discovery
can leave the raw bytes mapped for inspection. Automatic raw string inventory is
not implemented because Kuna's strings command requires object metadata.

Relevant files: `kirin-domain/src/raw_image.rs`, `kirin-kuna/src/raw_image.rs`,
`kirin-application/src/open.rs`, `knowledge.rs`, `recent.rs`, and
`kirin-desktop/src/raw_import_ui.rs` (all under `crates/`). Tests cover nine processor
presets, rebasing identity isolation, source changes, background decoding,
undecodable input, SQLite cache-loss recovery, and preserved memory edits.

A small remaining polish opportunity: raw recent-entry subtitles currently put
source path before architecture/base, so long paths can truncate the useful
interpretation details. Prefer architecture/ISA and base first; ARM and Thumb
should remain visibly distinguishable. This observation was not implemented
before the user's stop request.

## UI behavior to preserve

- Use GPUI Kit components for tabs, toolbars, menus and standard controls where
  their behavior fits. Do not recreate a menubar as independent click-only buttons.
- Keep status activity slots stable. The rightmost idle spinner slot now shows a
  muted information icon, not a success checkmark that could mislabel an error.
- Program toolbar controls use a fixed nonshrinking, centered row in Linear and
  Graph modes. Avoid arbitrary icon offsets without measuring control line boxes.
- Explorer groups are independently expandable with sticky headers. Selection can
  highlight both the containing function and region. Use consistent, compact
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
- Direct identifier/comment editing is intentional. Preserve cursor position when
  saving drafts. Enter submits; Shift+Enter inserts comment newlines. Keep errors
  actionable and avoid strict C-identifier assumptions for compiler-generated names.
- Decompiler warnings belong in a discreet warning affordance. Warning icons use
  warning colors. Do not reintroduce large disruptive banners/modals casually.
- References use a persistent nonmodal table window, preserving selected reference
  identity through sorting. Numeric addresses sort numerically. Following selection
  is optional; table selection must not cause navigation feedback loops.
- The minimap overlays the program view, acts as a scrollbar, uses subtle content
  colors, leaves unavailable memory blank and provides region labels.
- Preferences have one close affordance and Escape closes them. Test focus and
  window lifecycle, not just rendered styling.

## Visual verification

Use a private **dummy headless Wayland compositor**, never the user's desktop.
The repository harness is `tools/headless_ui.py`; unpacked Sway tools are available
under `/dev/shm/kirin-wayland/root/usr/bin` in this environment:

```sh
PATH=/dev/shm/kirin-wayland/root/usr/bin:$PATH python3 tools/headless_ui.py \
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
