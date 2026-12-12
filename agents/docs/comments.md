# Comment Examples

These examples show the documentation style that `AGENTS.md` describes. Imitate their structure, such as where the summary line ends, what gets its own sentence, and when a list replaces a paragraph. Do not reuse their wording.

Examples from other crates are adapted to Kirin's conventions: `///` summaries open with a third-person verb, comments do not say "we" or "I", and code examples are left out. The source of each example is given so the original can be read in full.

## Method Contracts

The summary line says what the call does. The rest of the doc covers the edge cases and the promises a caller could get wrong, one sentence each.

From `Vec::truncate` in std:

```rust
/// Shortens the vector, keeping the first `len` elements and dropping the rest.
///
/// If `len` is greater than or equal to the current length of the vector, this has no effect.
///
/// The [`drain`] method can emulate `truncate`, but returns the excess elements instead of
/// dropping them.
///
/// This method has no effect on the allocated capacity of the vector.
pub fn truncate(&mut self, len: usize)
```

From `Vec::split_off` in std. Ranges are stated as ranges, and a short list points to the methods to use instead:

```rust
/// Splits the collection into two at the given index.
///
/// Returns a newly allocated vector containing the elements in the range `[at, len)`. After
/// the call, the original vector contains the elements `[0, at)` with its previous capacity
/// unchanged.
///
/// - To take ownership of the entire contents and capacity, use [`mem::take`] or
///   [`mem::replace`].
/// - If the returned vector is not needed at all, use [`Vec::truncate`].
///
/// # Panics
///
/// Panics if `at > len`.
pub fn split_off(&mut self, at: usize) -> Self
```

From `mpsc::Sender::send` in tokio. It says exactly what each result does and does not promise, and adds a section heading that callers need:

```rust
/// Sends a value, waiting until there is capacity.
///
/// A send fails only if the receiver has already been closed. A return value of `Err` means
/// that the data will never be received, but a return value of `Ok` does not mean that it
/// will be. The receiver can close immediately after this function returns `Ok`.
///
/// # Cancel safety
///
/// If `send` is a branch in `tokio::select!` and another branch completes first, the message
/// was not sent. It is dropped and lost.
pub async fn send(&self, value: T) -> Result<(), SendError<T>>
```

From `mpsc::Receiver::recv` in tokio. Each outcome gets its own sentence:

```rust
/// Receives the next value for this receiver.
///
/// Returns `None` if the channel has been closed and its buffer is empty. No further values
/// can then be received. The channel is closed when all senders have been dropped, or when
/// [`close`] is called.
///
/// If the buffer is empty but the channel is still open, this method waits until a message
/// is sent or the channel is closed.
pub async fn recv(&mut self) -> Option<T>
```

From `OpenOptions::create_new` in std. A short paragraph explains why the option exists:

```rust
/// Sets the option to create a new file, failing if it already exists.
///
/// No file or symlink, even a dangling one, may exist at the target location, so a file
/// returned by a successful call is guaranteed to be new.
///
/// This option is useful because it is atomic. Checking whether a file exists before
/// creating it leaves a window in which another process can create the file.
///
/// If `create_new(true)` is set, [`create`] and [`truncate`] are ignored.
pub fn create_new(&mut self, create_new: bool) -> &mut Self
```

From `hybrid::dfa::DFA::reset_cache` in regex-automata. It says what the call is for, then which values it invalidates:

```rust
/// Resets `cache` so that it can be used for searches with this lazy DFA only.
///
/// Resetting reuses the memory already allocated in the cache for a different lazy DFA.
///
/// Any lazy state ID that the cache generated before the reset is invalid afterwards.
pub fn reset_cache(&self, cache: &mut Cache)
```

From `debug_info::separate::locate_in` in Kirin. Each outcome is listed with its full condition, from the side of the function:

```rust
/// Finds the separate debug file for `object` in `roots` and near `source`.
///
/// # Returns
///
/// - `None` if `object` is not an ELF file, already has DWARF, or has neither a build ID
///   nor a debug link.
/// - `None` if `object` has only a build ID and no file matches it.
/// - [`Located::Missing`] if `object` has a debug link and no file matches it.
pub fn locate_in(object: &[u8], source: &Path, roots: &[PathBuf]) -> Option<Located>
```

From `WalkedCode::add` in Kirin. A return value with several cases becomes a list:

```rust
/// Merges `walked` and returns the addresses where the code changed.
///
/// Takes the entries, instructions, and jump tables out of `walked` and leaves its references
/// for the caller. The returned addresses are:
///
/// - Instructions decoded for the first time.
/// - Jump tables that are new or read with other cases.
/// - For a complete answer, instructions whose references differ from the provisional ones.
pub fn add(&mut self, walked: &mut Walked) -> Vec<u64>
```

From `filler::fills` in Kirin. A classification rule is a list, with real instructions as examples and the borderline cases called out:

```rust
/// Returns `true` if the p-code of `instruction` shows that it only fills space.
///
/// An instruction that writes decoding context is never filler, even with no p-code, such
/// as a Thumb `it`. Otherwise two kinds of instruction count:
///
/// - One that changes no register, flag, or memory: `nop`, RISC-V `c.nop`, a register
///   moved to itself (`mov r0,r0`), or a register combined with an identity constant
///   (PowerPC `ori r0,r0,0`).
/// - A trap that does not continue: x86 `int3` and `ud2`, ARM `udf`, AArch64 `brk`.
///
/// Hints such as `yield` or a prefetch go through a user-defined operation and are not
/// filler. A system call is not filler either, because execution continues after it.
pub(super) fn fills(instruction: &Instruction) -> bool
```

## Why an Item Exists

When an item exists because a simpler alternative would fail or cost too much, the doc says so. That sentence is often the one a maintainer needs most, because it explains what would break if the item were replaced.

From `DecodeSession` in Kirin. The second paragraph states the alternative and why it was not good enough:

```rust
/// Engine session over a verified source file, used by bounded background jobs.
///
/// Hashing happens once per session instead of once per function. Each query then
/// re-checks the file stamp, so results for changed bytes are never published.
pub struct DecodeSession
```

From `references::Index` in Kirin. The last paragraph explains a data structure choice with the numbers behind it:

```rust
/// Index of every reference in a program, searchable by source and by target.
///
/// The two directions come from different analyses:
///
/// - Outgoing references are those that decoding found in each instruction, which the
///   listing shows and navigation follows. They are sorted by source, keeping references
///   from one source in the order they were found.
/// - Incoming references are those that the reference walk found in the whole program
///   (`Program::references`). They are sorted by target, then by source.
///
/// The lists are sorted vectors instead of maps because a large program has about a
/// million references and each program snapshot rebuilds the index.
pub struct Index
```

## Types and Fields

The doc states what the type represents, where it is used, and why it exists next to a similar type.

From `Span` in regex-automata:

```rust
/// Span of bytes reported by a regex engine.
///
/// A span is the start and end _byte offsets_ of a contiguous region. The start is inclusive
/// and the end is exclusive, so a span is a half-open interval.
///
/// Spans report the offsets of a match, and also select the region of a haystack to search,
/// as in [`Input::span`].
///
/// A span is equivalent to `std::ops::Range<usize>`, except that it implements `Copy`, which
/// makes it easier to pass around in this crate.
pub struct Span
```

From `Object::section_by_name` in object. Binary-format behavior is described with the real terms of each format and concrete section names:

```rust
/// Returns the section named `section_name`, if it exists.
///
/// A `section_name` that starts with `.` is a system section name and is compared using the
/// conventions of the object file format. For example:
///
/// - For `.debug_str_offsets` in a Mach-O file, the section searched for is
///   `__debug_str_offs`.
/// - For `.debug_info` in an ELF file, `.zdebug_info` may be returned, and similarly for the
///   other debug sections.
///
/// In some object files, several segments contain sections with the same name. The first
/// matching section is returned.
fn section_by_name(&self, section_name: &str) -> Option<Self::Section<'_>>
```

## Module Docs

A module doc opens with a short title line that says what the module is about, such as `//! Keyboard shortcuts of commands.` Do not open with a sentence whose subject is Kirin or the module, such as "Kirin manages the keyboard shortcuts of commands." A one- or two-word label such as `//! Startup.` is too vague. Write `//! Command-line parsing, session restore, and the first main windows at startup.` instead. After a blank `//!` line, the body says what the module owns and how its parts relate. An architectural module can describe the problems it solves before its strategy.

From `machinst/buffer.rs` in cranelift-codegen. Only the opening is shown, because the original continues for a hundred lines:

```rust
//! In-memory representation of compiled machine code, with labels and fixups that refer to
//! those labels. It also inserts constant-pool islands and veneers for out-of-range jumps.
//!
//! This code solves three problems:
//!
//! - The targets of forward branches are not known until later, because code is emitted in a
//!   single pass over the instructions.
//! - On many architectures, address references and offsets have a limited range. For example,
//!   AArch64 conditional branches can only target code within 1 MiB of the branch.
```

From `project/working.rs` in Kirin:

```rust
//! Working copies of open projects.
//!
//! Each working copy is a `.kirin` database in the working folder with sidecar files beside
//! it. The process that uses a copy holds a file lock on its `.lock` sidecar, and the `.json`
//! sidecar records which project file it belongs to. A copy that no running Kirin holds and
//! that has changes since its last save is an orphan, which the user can recover or discard.
```

## Inline Comments

A `//` comment sits beside the step it explains and says why, in a sentence or two.

From `Pool::get_slow` in regex-automata. The comment raises the obvious objection and answers it:

```rust
// This point is reached only if the stack of this thread was unavailable, so a new value is
// created. That can look wasteful, but waiting for exclusive access to a stack under high
// contention is much slower.
self.guard_stack_transient(Box::new((self.create)()))
```

From `Pool::put_value` in regex-automata. The comment says that a number came from measurement, and admits what is not understood instead of guessing:

```rust
// As with popping, pushing the value back only tries to get access to the stack. Under too
// much contention, the value is thrown away.
//
// In benchmarks, trying to push more than once helps, unlike popping. The reason is not
// known.
for _ in 0..10 {
```

From `Selection::byte_ranges` in Kirin. The comment says which callers depend on the check:

```rust
// A deserialized or hand-built selection may not be canonical, and callers that copy or
// highlight bytes rely on sorted, disjoint ranges.
Self::Ranges { start, ranges }
    if !ranges.is_empty()
        && ranges[0].start == start.virtual_address
```

From `claim` in Kirin. The comment states the consequence of a fallback without inventing a reason for it:

```rust
let Ok(lock) = std::fs::OpenOptions::new()
    .create(true)
    .truncate(false)
    .write(true)
    .open(sidecar(working, "lock"))
else {
    // A lock file that cannot be created does not block the copy, which is then used
    // without the protection of a lock.
    return true;
};
```

From `PressTrigger` in Kirin. A dependency quirk is explained in two sentences, in the imperative mood that reads naturally in a `//` comment:

```rust
// Cancel the built-in click toggle of `MenubarTrigger` for pointer clicks, since `press`
// already toggled the menu on pointer-down. zgui reports keyboard activation as a click
// with no button set, so those clicks pass through untouched.
let undo_click = move |ev: &mut EventCx<'_, events::Click>| {
```
