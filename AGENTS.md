# Working on Kirin

## Workspace Overview

Kirin is a Rust workspace of five core crates, the engine, three extension crates, and a desktop frontend built on [zgui](https://github.com/zortax/zgui):

- `packages/kirin-core`: Pure domain types and immutable snapshots (`Program`, `Location`, `Selection`, `TypeTable`, `DecompilerOutput`).
- `packages/kirin-project`: SQLite-backed project storage (`Store`, `Project`, `Assertion`, undo/redo transactions).
- `packages/kirin-analysis`: Loader integration, flow decoding, data inference, debug-info readers, raw-import guesses, and out-of-process engine orchestration.
- `packages/kirin-engine-protocol`: The postcard messages between Kirin and the engine.
- `packages/kirin-app`: Headless application state (navigation, listing/graph view models, knowledge layering, decompile coordination).
- `packages/kirin-engine`: The analysis engine, which builds the `kirin-engine` executable on the Kuna crates of `kirin-re/kuna`. Read `agents/docs/engine.md` before changing it, the protocol, or the pinned Kuna tag.
- `packages/kirin-extension-api`, `packages/kirin-extension-protocol`, and `packages/kirin-extension-host`: The WebAssembly extension API (WIT and Rust bindings), the messages to the extension host, and the `kirin-extension-host` executable that runs extensions in Wasmtime. Read `agents/docs/extensions.md` before changing them.

The desktop is `packages/kirin`, which docks its panels with [zdock](https://github.com/kirin-re/zdock):

- `packages/kirin`: The application. Its modules under `src/`:
  - `state`: Shared reactive state: `App` (every shared handle), `Hub` (signals that windows and panels share), commands, keymap, preferences, panel models, and background tasks.
  - `project` and `analysis`: Services that tie the core crates to that state: open projects and their knowledge edits, analysis runs, background decoding, and classification.
  - `workspace`: Main and detached windows: chrome, menus, the dock host, session, palette, welcome screen, and project flows.
  - `panels`: Dock panels, one module per kind: the program view (linear listing, graph, minimap), the decompiler, and the bound panels (Inventory, Context, References, Strings, Follow target, Memory regions, and Types). `panels/bound` holds what the bound panels share.
  - `windows`: Windows of their own: Preferences (with the keyboard shortcut editor) and About.
  - `forms`: Edit forms and the import flows (raw import wizard, archive picker, Analysis options, recovery, signature export).
  - `extensions`: Extension commands, their permission prompt, and their runs.
  - `widgets` and `theme`: Reusable components that hold no application state, and the CSS themes, fonts, and icons.

## Code Guidelines

Write code for the engineer who has to change it next. The compiler and the tests accept code that is duplicated, oversized, and over-guarded, so passing checks is the minimum and not the goal.

### 1. Read Before Writing

- **Search for existing code first:** Before adding a helper, type, or constant, search the workspace for one that already does the job. Extend or reuse it. If two existing functions nearly match, merge them instead of adding a third.
- **Read the whole module you are changing:** Read its `//!` docs, its public items, and its callers. A change should match the naming, error handling, and layering already used there.
- **Respect the crate layers:** Dependencies point one way: `kirin-core` ← `kirin-engine-protocol` ← `kirin-analysis`, and `kirin-core` ← `kirin-project` and `kirin-analysis` ← `kirin-app` ← `kirin`. `kirin-core` ← `kirin-engine-protocol` ← `kirin-engine`, and only `kirin-engine` depends on Kuna. `kirin-core` ← `kirin-extension-protocol` ← `kirin-analysis` and `kirin-extension-host`, and only `kirin-extension-host` depends on Wasmtime. Put code in the lowest crate that can own it: anything that does not need zgui belongs in the core crates, usually `kirin-app`. Inside `kirin`, modules call each other directly; do not add seams or single-implementation traits between them. Never move UI concerns into `kirin-app`, or I/O into `kirin-core`.

### 2. Change the Design Instead of Patching Around It

- **Finish with less code where possible:** When a change makes old code redundant, delete the old code in the same change. Do not leave the previous path beside the new one.
- **Do not add a flag to bend a function:** If a function needs a new `bool` or `Option` parameter to serve one caller, split it or restructure it. Treat `#[allow(clippy::too_many_arguments)]` as a sign that the arguments belong in a struct.
- **Do not widen visibility to make code compile:** Needing `pub(crate)` or `pub(super)` on an internal helper usually means the code is in the wrong module. Move it. Widen visibility only when the item is a deliberate part of the module interface.
- **Do not write compatibility code:** Kirin is prerelease. Change persisted formats, identifiers, and APIs directly, and update every caller. Do not add shims, aliases, re-exports for old paths, or migration branches unless explicitly asked at this time.
- **Build only what the task needs:** Do not add a trait with a single implementation, a configuration option that nothing sets, or a parameter for a future case.
- **Do not add pass-through functions:** A function must earn its name with logic, a reused idea, or a crate boundary it carries a call across. Do not wrap a method or another function only to rename it, shorten a path, or give it a home in another module. Call the real function directly. If the same lookup is written out in several places, add it once as a method on the type that owns the data, such as `Hub`. A function that only supplies a default argument for a fuller form is fine when callers use it as an entry point.

### 3. Handle Only States That Can Occur

- **Find out instead of guarding:** If you are unsure whether a value can be missing or a branch can run, read the callers until you know. Then either handle the case properly or make it unrepresentable in the types.
- **Do not hide failures behind defaults:** Avoid `unwrap_or_default()`, empty fallbacks, and ignored `Result` values on anything that should always succeed. Return the error, or use `expect` with a message that states the invariant.
- **Keep fallbacks visible:** When a fallback is real behavior, such as running a one-off engine process when the server is down, name it in the code and say why it exists in a `//` comment.

### 4. Keep Files and Functions Readable

- **Split by responsibility, not by size rule:** When a file grows past roughly 800 lines or a function past roughly 80, look for a part with its own purpose and move that part out. Do not split mechanically into `part1`/`part2` or `helpers`.
- **Module layout:** A module with children is `name/mod.rs`, never `name.rs` beside a `name/` folder.
- **Tests stay inline:** Keep unit tests in a `#[cfg(test)] mod tests` block in the file they test. Do not move them to a separate `tests.rs`.
- **Name things for what they are:** Do not use names that describe the change or the implementation step, such as `new_`, `_v2`, `_inner`, `_impl`, `helper`, or `util`. If a function wraps another, name both for what they do.
- **Test behavior, not structure:** A test should fail when the user-visible behavior breaks, and keep passing when the code is reorganized. Test on real binaries. Do not add tests that only restate the implementation.

### 5. Keep the Session Out of the Repository

- **No history or session reasoning in code:** Comments, names, and docs describe the code as it is for a future maintainer, not as a reply to the current prompt. Do not mention what the code used to do, what was tried, or the task that produced it—that belongs in the commit message. Never leave conversational markers (`// Wait:`, `// Actually:`, `// Just in case`, `// As requested`, `// For now`), step-by-step outline narration (`// 1. ...`, `// Now ...`), or rejected alternatives (`// Instead of ...`) unless a non-obvious trade-off needs justification.
- **No stray files:** Do not add planning notes, status reports, scratch scripts, or one-off benchmarks to the repository. Use `target/` or a temporary directory.
- **Stay inside the task:** Do not reformat, rename, or reorganize code that the task does not touch. If you find a problem outside the task, report it instead of fixing it silently.

### 6. Review Your Own Diff Before Finishing

Read the complete diff as a reviewer who has not seen the conversation, and fix what that reviewer would reject:

- A new function that duplicates an existing function.
- Old code left beside its replacement.
- A parameter, branch, or type that nothing uses.
- A comment that restates the code or describes the change.
- A file or function that the change pushed past a readable size.

In the final report, state what you deleted or simplified, what you left awkward and why, and anything you could not verify. An honest list of rough edges is more useful than a report that everything is done.

## Documentation & Comment Guidelines

Write documentation for a human Rust engineer reading the code for the first time. Avoid dense, clipped, or formulaic phrasing.

`agents/docs/comments.md` collects examples of this style, from Kirin and from other crates. Read it before writing or rewriting a substantial amount of documentation. Many existing comments in Kirin predate these guidelines, so match the examples, not the surrounding code.

### 1. Start `///` Doc Comments Directly

- **Functions and methods:** Open the first line with a third-person present-tense verb (`Returns`, `Computes`, `Creates`, `Parses`, `Resolves`, `Applies`, `Updates`). Never open with `"The ..."`, `"Whether ..."`, `"What ..."`, or `"How ..."`.
- **Structs, enums, and fields:** State directly what the item represents. For booleans, use `"If true, ..."` or `"Controls whether ..."`.
- **Keep the summary line short** (under ~100 characters) so `cargo doc` index pages stay scannable. Put details in a second paragraph after a blank `///` line.

Bad:
```rust
/// The mode to decode `address` in: its function's, else the image's.
pub fn at(program: &Program, address: u64) -> Option<String>

/// What a server's loaded program depends on.
struct Key { ... }
```

Good:
```rust
/// Returns the ISA mode used to decode `address`.
///
/// Uses the enclosing function's mode if known, or falls back to the image default.
pub fn at(program: &Program, address: u64) -> Option<String>

/// Cache key identifying a loaded program configuration on a decode server.
struct Key { ... }
```

### 2. Break Up Dense Paragraphs With Markdown

Do not chain three or more clauses together using colons, semicolons, em-dashes, and parentheticals in a single wall of text. A short parenthetical in the middle of a sentence is fine, and often clearer than commas, because the closing parenthesis shows where the aside ends.

- Use one sentence per idea.
- Use bullet lists when listing multiple conditions, variants, or stop criteria.
- Use standard Rustdoc Markdown headings when applicable:
  - `# Errors` for `Result` error conditions
  - `# Panics` if the function can panic
  - `# Safety` for `unsafe` preconditions
  - `# Examples` for non-trivial public types or functions
  - `# Returns` only when `Option::None` or special return values need explanation

Bad:
```rust
/// A `raw-pcode` or `disassemble` run (`args`, the command first) through the
/// decode server of `executable`, which keeps the program loaded between runs:
/// the output a separate run gives, without its process start and load. `None`
/// when the server could not answer for a reason of its own (it did not start,
/// stopped, or ran out of memory), so the caller runs the command separately;

/// time, cancellation and the output limit are reported as a separate run
/// reports them.
```

Good:
```rust
/// Runs a `raw-pcode` or `disassemble` command (`args`) on a resident decode server.
///
/// Reuses an already-loaded program instance to avoid per-invocation startup and
/// load overhead.
///
/// # Returns
///
/// Returns `Ok(None)` if the server itself failed to start, crashed, or hit its
/// memory cap, allowing the caller to fall back to a one-off process.
///
/// # Errors
///
/// Returns timeouts, cancellations, and output-limit errors directly rather than
/// falling back.
```

### 3. Write the Way You Would Explain It Out Loud

Read each comment back and ask whether an engineer explaining the code to a colleague would say it that way. Two opposite failures are common. One personifies the code and over-explains it. The other compresses it into a list of nouns. Aim between them: plain, complete sentences with literal verbs, as short as the point allows.

The habits below usually fail that test, but they are patterns, not banned constructions. Any of them can be the clearest wording for a particular sentence. The problem is reaching for the same one again and again, which is hard to see one sentence at a time and obvious when the comments are read together.

After writing or rewriting the docs of a file, read its comments in a row with `agents/tools/comments show <file>`. If a construction keeps coming back where it does not fit, rewrite those uses. Repetition is fine when the things described are parallel, such as sibling fields or variants, and those should read alike. Use one word for one concept rather than varying synonyms.

- **Only running code and people act:** A process, a pass, a thread, or the user can do things: the merge pass joins values, and a forked child writes a frame. Data and concepts cannot. A facet, a split, a hash, a request, a record, or a file does not identify, record, refer to, give, survive, or explain anything. Describe data by what it is or contains, make the code that uses it the subject, or use the passive. This is the most common habit in Kirin's comments, so check every sentence whose subject is a piece of data.
  - Pronouns hide the same habit. After a sentence introduces a concept, a next sentence that opens with *"It …"* or *"They …"* usually gives that concept a verb of its own.
  - Components do not "know", "ask", "answer", "say", "want", or "decide" anything either. Literal behavior is fine: Kirin does reject an engine of another protocol, because the check returns an error.
  - Avoid: *"A facet records which field to read at one edge. It refers to the edge by the hash of its op."*
  - Avoid: *"The engine reads no PDB, so it holds no PDB records."*
  - Prefer: *"Kuna does not parse PDB files, so its type table never contains PDB records."*
- **Use verbs literally:** Words like *holds*, *keeps*, *stays*, *takes*, and *grows* often stand in for a more precise term. Use *names* only for giving something a name, as when the user names a function. When data points at something, say what it contains or what it is keyed by, or make the program or the person the subject.
  - Avoid: describing a click event without a button as a click that "names" no button.
  - Prefer: *"zgui reports keyboard activation as a click with no button set."*
- **Use Kirin's own terms:** Call a thing what the code and `agents/docs` call it. Do not coin a synonym, such as *"batch"* for an answer of the reference walk or *"annotations"* for local records. Do not replace a standard technical term with a homemade one, such as *"the stack home of a parameter"* for a stack slot.
- **Write sentences, not fragments or noun stacks:** A colon joining two fragments is usually a note to yourself, and a string of hyphenated nouns is a heading, not an explanation. Give each its subject and verb.
  - Avoid: *"Closed since: gone from the arrangement."*
  - Avoid: *"Working-copy locks, owner metadata, and crash recovery for open projects."*
  - Prefer: *"Manages the working copies that open projects edit and recovers copies left behind by a crash."*
  - Field docs too: *"The request running, cancelled when the target changes"* reads better as *"Request in progress. It is cancelled when the target changes."*
- **Finish the sentence where it ends:** Do not tack a short qualifier, such as an order, a sort key, or a condition, onto a complete sentence after a comma. Attach the qualifier where it belongs, or give it its own sentence that says what it means. A trailing clause with its own verb is fine, and so is the end of a list.
  - Avoid: ending a summary with a detached *", in order."* or *", newest first."*
  - Prefer: *"Returns the folders to search for separate debug files. Earlier folders are searched first."*
  - Put a comma before *and* when it joins two full clauses, each with its own subject and verb, or ends a list of three or more items (the Oxford comma). Two verbs that share a subject take no comma, and neither do two noun phrases: *"Opens the paths and reports what failed"*, *"the start and end of the range"*. Keep a comma only when the first half ends in a clause that would otherwise run into the second.
- **Do not grow a sentence with commas:** A sentence that keeps adding clauses after commas (*", and …"*, *", so …"*, *", which …"*, *", as X does"*) makes the reader hold every clause until the end. Once a sentence has two clauses, end it and start another. Explanations also tend to fall into one shape, *"X, so Y"*, which is fine now and then but tiring as the shape of every comment. The consequence can come first, or the reason can be its own sentence. For a purpose, write *"so that"* without a comma: *"applied while the program loads so that debug info can adopt the types"*.
- **Describe results from the function's side:** A function returns a value; its inputs do not "get" or "receive" one. When the result depends on several conditions, list them under `# Returns` or `# Errors`, each with its full condition.
- **Compare only to things the reader knows:** *"Lays out fields as C does"* is fine. *"As a restored analysis does"* sends the reader looking for the other code, so state the behavior directly.
- **Keep possessives, `of` chains, and pronouns light:** Stacked possessives such as *"the kit's and the panels' own keys"* are hard to read, but so are the clauses that replace them. *"The address of the instruction of the split value"* is harder to read than one apostrophe, and *"the caller's expected revision"* is shorter than *"the revision the caller expects"*. Also avoid clipped *", else"* and bare pronouns like *"finds none"*, and check that each *it* or *they* can refer to only one noun. Do not rewrite a clear sentence only to remove an apostrophe or a pronoun.

### 4. Separate `//!`, `///`, and `//` by Purpose

- **`//!` (module docs):** Open with a short title line that says what the module is about (e.g. `//! Keyboard shortcuts of commands.`), not a sentence such as "Kirin manages …" and not a one- or two-word label such as "Startup.". After a blank `//!` line, state what the module owns and how its main parts relate, in a few plain sentences. Do not open the body by restating the title as a sentence. A list of the nouns it contains is not a summary. For pipeline or architectural modules, summarize the flow or list submodules cleanly rather than cramming everything into nested parentheticals.
- **Type and field docs say what the item is for:** Do not describe a struct, constant, or field by listing its parts, as in *"X, and its Y"* or *"State of X: whether A, and B"*. The field docs already list the parts, and the listing needs back-references such as *its* and *that* to hold together. Say what the whole represents or why it exists, in words that fit that item. A tuple field, which has no field names of its own, can name its elements.
- **`///` (API docs):** Required on `pub` items in library crates (`kirin-core`, `kirin-project`, `kirin-analysis`, `kirin-app`). Describe the caller-facing contract, invariants, and edge cases. If the item exists because a simpler alternative would fail, such as a session that hashes its file once where a per-call hash would be too slow, say so. That is often the most important sentence in the doc. Do not put `///` on routine private helpers unless a structured doc comment genuinely helps maintainers; prefer normal `//` comments internally.
- **`//` (inline comments):** Explain *why*, not *what*. Document non-obvious invariants, allocator/performance constraints, platform differences, zgui layout and focus quirks, or Kuna engine behavior. Put a short comment beside the step it explains, rather than a long block above a function that walks through its algorithm.
- **Section markers (`// MARK:`):** Divide a file of more than roughly 600 lines into sections with the three-line header below. Editors show these headers in their outlines and minimaps, which is how a reader finds their way around a long file:
  ```rust
  //
  // MARK: <section_name>
  //
  ```
  - Keep `<section_name>` short (a few words at most) because editors allocate limited width to section labels. Use Kirin's terms, as in `Type table` or `Raw imports`.
  - Mark every major part of the file, starting with the first one after the imports, so that the outline covers the whole file. A single marker in a long file does not help navigation.
  - A section is a run of related items, usually a hundred lines or more. Never mark individual functions, and do not mark the `#[cfg(test)] mod tests` block.
  - Markers may go inside a large `impl` block, indented with it.
  - When you add code to a marked file, put it in the section where it belongs. If a file has no natural sections, it probably holds several responsibilities, and splitting it is the better fix.

### 5. Avoid Guesses, Tautologies, Stale History, and Misattached Docs

- **State only what you have checked:** A reason, or a fact about a platform or dependency, belongs in a comment only if you confirmed it in the code, the docs, or the dependency source. A plausible guess written as fact misleads the next reader more than a missing comment. Check it, or leave it out.
- **Never restate the identifier or type:** Delete comments like `/// The region's edited text.` on `pub text: &'a str` or `// Without a name, the number stays.`.
- **Keep prompt and test-plan artifacts out of code:** Do not put `T3 acceptance`, `T5 acceptance`, one-off benchmark logs, or prompt-specific examples anywhere in `///` docs, `//` comments, or test names. Name tests after the behavior or invariant they assert, not `fix_...` or `regression_...`. If a performance constraint matters long-term, state the constraint concisely in a `//` comment.
- **Describe current behavior, not past versions:** Do not write `"Older Kirin..."` or `"Legacy..."` excuses.
- **One doc comment per item:**
  - Never stack two `///` summaries above one item when refactoring—delete or move the stale one.
  - Never write a single `///` block above a pair of `const`, `static`, or `type` declarations; document each item individually.
  - Never attach `///` doc comments to `impl` blocks when you mean to document a nearby type or alias.


## Guidelines for Using Git

1. Do not push to remote or create commits without explicit user approval.
2. Do not, under ANY circumstances open a Pull Request on the user's behalf, or write a PR description yourself. These are the responsibility of the user. All PR descriptions should be human-written (this is a policy of the project).
3. Do not ever attach yourself as a co-author to commits.
4. If the user has asked you to make commits, do not automatically write commit descriptions unless the name of the commit isn't already self-documenting or obvious (unless the user explicitly asks). Commit descriptions are intended for large changes that actually need a description. When writing them, follow the same sentiment as the "Documentation & Comment Guidelines".

## Available Tools

`agents/README.md` documents the scripts in `agents/tools`.

## Architecture Documentation

`agents/docs` contains documentation for various topics related to kirin's internal structure. Start with `agents/docs/architecture.md`, which gives an overview of the whole system and its terms. If you want to add to it, be conservative and make sure that the feature you're working on is actually worthy of documenting for future agents. If you are working on a UI feature, review `agents/docs/ui.md` first for an overview of how Kirin's UI works and is intended to be used.
