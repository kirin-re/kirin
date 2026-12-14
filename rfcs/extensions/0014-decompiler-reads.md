# 0014: Decompiler reads and annotations

**Status:** Accepted

**Depends on:** 0001, 0004, 0005, 0007, 0013

## Summary

Adds a `decompiler` API interface so extensions can:

- **Read** decompiled output on demand: printed C/Rust/Go source, line-to-address mappings, variables (with stable baseline selectors), optional semantic tokens, call sites, constants, and engine-recovered `struct_N` types.
- **Annotate** function-local decompiler state: rename locals, retype locals, comment local declarations, override indirect/variadic call-site prototypes, and choose a function's output language.

Reads require no permission, share the run's cancellation token, and cache results within a run. Writes stage into the run's `Batch` under `permission.edit-project` and commit as part of the run's single undo step (0007).

## Motivation

Many high-value reverse-engineering extensions — especially LLM assistants, auto-labelers, bug scanners, and struct-recovery tools — need both decompiled pseudocode and the ability to write back function-local knowledge:

- **LLM / AI assistants and auto-labelers** read decompiled code, variable lists, and call sites, then rename functions (`annotations`), set prototypes (`functions`), define structs (`types`), and rename/retype/comment local variables (`decompiler`) in one atomic, undoable run.
- **Taint, crypto, and bug-pattern scanners** inspect semantic tokens (constants, field accesses, call sites, globals) mapped back to instruction addresses so findings jump directly to the listing or decompiler.
- **Struct-recovery and type-propagation helpers** inspect engine-recovered `struct_N` types (`recovered-type`), promote or refine them via `types::define-types` (0013), and immediately apply the new type to a local variable via `decompiler::set-local-type`.

All of these already exist in `kirin_app::decompile` and `kirin_app::knowledge` (`locals`, `local_comments`, `signatures`, `call_signatures`, `language`). Exposing them through one domain-scoped `decompiler` interface (0004) keeps the producer (`decompile`, which yields variable selectors) co-located with its consumers (`rename-local`, `set-local-type`, `set-local-comment`), while sharing the single unified `Knowledge` + `Batch` transaction layer underneath.

## Design

### Execution model

1. **On-demand via resident engine:** `Session` receives an optional `source: Option<&Path>` (the binary file path, already available in the desktop's `ProgramContext` via `panels::program::source`) and shares the run's `Cancellation` handle. When an extension calls `decompiler::decompile`, `Session` runs `DecompileRequest::run_with_knowledge` on the calling worker thread, reusing Kirin's resident decompile server.
2. **Per-run caching (`Decompilation`):** `Session` caches `Decompilation { baseline, display }` keyed by `(entry, language)` for the lifetime of the run, so repeated reads and subsequent `rename-local` / `set-local-type` / `set-local-comment` calls reuse the exact `baseline` without re-invoking the engine.
3. **Snapshot reads, staged writes:** `decompile` reads the run's `Program` and `Knowledge` snapshots (applying all previously committed user knowledge). Staged `Batch` edits from the current run are **not** re-decompiled mid-run, avoiding repeated engine reloads; however, `set-local-type` and `set-call-signature` resolve type names against `types_with_batch` so types defined earlier in the same run (via `types::define-types`) can be applied immediately, and `language(entry)` overlays any staged `set-language` edit.
4. **Two-step knowledge staging:** Following 0007 and 0013, `knowledge::locals`, `knowledge::local_comments`, `knowledge::signatures` (local types), `knowledge::call_signatures`, and `knowledge::language` gain `batch_*` staging methods that validate against the snapshot + `&mut Batch` and emit `Change` records into `Batch`. When `set-local-type` or `set-call-signature` references a user type, it records that `TypeId` in `Batch::record_referenced_type` so `commit_batch_merging` rejects the commit if the type was concurrently deleted.
5. **Cancellation & headless fallback:** `DecompileRequest` shares the run's `Cancellation` token so stopping a command or closing a panel cancels any in-flight decompilation immediately. If `source` is absent (e.g., an in-memory fixture or missing binary), `decompile` returns `err(unavailable(...))` rather than trapping.

### WIT interface (`decompiler.wit`)

```wit
package kirin:extension@0.1.0;

/// On-demand decompilation reads and function-local decompiler annotations.
interface decompiler {
    use common.{address, address-range, error};

    /// Language the decompiler prints a function in.
    enum output-language {
        c,
        rust,
        go,
    }

    /// Options controlling a `decompile` call.
    record decompile-options {
        /// Output language override. `none` uses the function's saved language
        /// preference or the engine's automatic choice.
        language: option<output-language>,
        /// When `true`, populates `decompilation.tokens`. Set to `false` when only
        /// source text, variables, or line mappings are needed to skip token IPC.
        include-tokens: bool,
    }

    /// Semantic category of a decompiler token.
    enum token-kind {
        syntax,
        variable,
        op,
        function,
        type-name,
        field,
        comment,
        label,
        value,
    }

    /// Kind of declaration a token belongs to.
    enum declaration-kind {
        local,
        param,
        return-value,
        function,
    }

    /// Integer constant printed as a token.
    record constant-value {
        address: address,
        value: u64,
        size: u32,
    }

    /// Call expression a token is part of.
    record call-site {
        /// Address of the call instruction.
        address: address,
        /// C prototype applied to the call.
        prototype: string,
    }

    /// One semantic token in `decompilation.code`.
    record token {
        /// Byte offset of the token start in `code`.
        start: u32,
        /// Byte offset of the token end in `code` (exclusive).
        end: u32,
        kind: token-kind,
        /// Instruction address the token stands for, if known.
        address: option<address>,
        /// Entry address of the called function (set on callee name tokens).
        callee: option<address>,
        /// Index into `decompilation.variables`, if this token refers to a variable.
        variable: option<u32>,
        /// Declaration kind if this token is part of a declaration.
        declaration: option<declaration-kind>,
        /// Type name for a type token, or owning type name for a field token.
        type-name: option<string>,
        /// Byte offset for a struct field or member index for a union field.
        field: option<s64>,
        /// Address of the global data object represented by this token.
        global: option<address>,
        /// Integer constant printed by this token.
        constant: option<constant-value>,
        /// Call site this token belongs to.
        call: option<call-site>,
    }

    /// Instruction addresses contributing to one 1-based line of `code`.
    record line-mapping {
        /// 1-based line number in `code`.
        line: u32,
        addresses: list<address>,
    }

    /// Local variable or parameter reported by the decompiler.
    record variable {
        /// Stable baseline engine selector for this variable. Pass this value to
        /// `rename-local`, `set-local-type`, and `set-local-comment`.
        selector: string,
        /// Printed name of the variable (including any saved user rename).
        name: string,
        /// Engine kind of the variable (e.g. stack, register, param).
        kind: string,
        /// 0-based parameter index, or `none` for locals.
        arg-index: option<u64>,
        /// Stack offset in bytes, or `none` if not on the stack.
        stack-offset: option<s64>,
        /// Size in bytes.
        size: u64,
        /// 1-based line numbers in `code` where this variable appears.
        line-numbers: list<u32>,
        /// Instruction addresses that use this variable.
        addresses: list<address>,
        /// C type of the variable, if known.
        type-name: option<string>,
    }

    /// Type recovered or used by the engine for this function (e.g. `struct_1`).
    record recovered-type {
        name: string,
        definition: string,
        size: u64,
    }

    /// Complete decompilation output of one function.
    record decompilation {
        /// Entry address of the decompiled function.
        entry: address,
        /// Printed name of the function.
        name: string,
        /// Output language used.
        language: output-language,
        /// Decompiled source text. Token byte offsets index into this UTF-8 string.
        code: string,
        /// Function body address ranges reported by the engine.
        body: list<address-range>,
        /// Per-line instruction address mappings.
        line-mappings: list<line-mapping>,
        /// Locals and parameters.
        variables: list<variable>,
        /// Semantic tokens in text order (empty when `include-tokens` is `false`
        /// or when the engine produced no token map).
        tokens: list<token>,
        /// Types recovered or used by the engine.
        recovered-types: list<recovered-type>,
        /// Non-fatal warnings reported while decompiling.
        warnings: list<string>,
    }

    /// Reason a `decompile` call failed.
    variant decompile-error {
        /// No function starts at the requested address.
        not-a-function,
        /// Decompilation is unavailable (e.g. missing binary source or engine).
        unavailable(string),
        /// The decompiler engine failed or was cancelled.
        failed(string),
    }

    // --- Reads (no permission required) ---

    /// Decompiles the function starting at `entry`.
    decompile: func(entry: address, options: decompile-options) -> result<decompilation, decompile-error>;

    /// Returns the saved output language override for the function at `entry`,
    /// or `none` if the engine chooses automatically. Reflects edits staged in this run.
    language: func(entry: address) -> option<output-language>;

    // --- Function-local annotations (require `permission.edit-project`) ---

    /// Renames a local variable or parameter identified by `selector` (from `variable.selector`).
    /// Pass an empty string to clear the user rename.
    ///
    /// Uses the cached baseline decompilation of `entry` (decompiling on demand if needed).
    /// Needs `permission.edit-project`.
    rename-local: func(entry: address, selector: string, name: string) -> result<_, error>;

    /// Sets or clears (`none`) the C type of the local variable identified by `selector`.
    /// Types defined earlier in the same run via `types::define-types` are visible here.
    ///
    /// Needs `permission.edit-project`.
    set-local-type: func(entry: address, selector: string, c-type: option<string>) -> result<_, error>;

    /// Sets or clears (empty string) the declaration comment on the local variable
    /// identified by `selector`.
    ///
    /// Needs `permission.edit-project`.
    set-local-comment: func(entry: address, selector: string, comment: string) -> result<_, error>;

    /// Overrides or clears (`none`) the C prototype applied at a specific call instruction
    /// (`call-address`) inside `entry`. Useful for indirect or variadic calls.
    ///
    /// Needs `permission.edit-project`.
    set-call-signature: func(entry: address, call-address: address, prototype: option<string>) -> result<_, error>;

    /// Sets or clears (`none` for automatic) the decompiler output language for `entry`.
    ///
    /// Needs `permission.edit-project`.
    set-language: func(entry: address, language: option<output-language>) -> result<_, error>;
}
```

### Permissions, Limits, and Safety

- **Reads need no permission:** `decompile` and `language` do not mutate the project.
- **Writes use `permission.edit-project`:** `rename-local`, `set-local-type`, `set-local-comment`, `set-call-signature`, and `set-language` all require `permission.edit-project` and share the run's `MAX_BATCH_CHANGES` (50,000) assertion cap and atomic single-undo commit.
- **Per-run decompile budget:** Distinct uncached `decompile` calls are capped at `MAX_DECOMPILES_PER_RUN = 128` per run (returning `err(failed(...))` if exceeded); cached hits do not count toward the cap.
- **Protocol version:** Adding `decompiler` bumps `kirin_extension_protocol::PROTOCOL` to `8` and adds a `decompiler` module across all four layers (`wit`, `kirin-extension-protocol`, `kirin-extension-host`, `kirin-app`), plus wiring `source: Option<&Path>` into `Run` and `PanelContext` in `kirin`.

## Rollout Plan

1. **Knowledge batch staging (`kirin-app/src/knowledge/`):** Add `batch_local_name`, `batch_local_type`, `batch_local_comment`, `batch_call_signature`, `batch_decompiler_language`, and `decompiler_language_with_batch`.
2. **WIT & protocol (`kirin-extension-api`, `kirin-extension-protocol`):** Add `decompiler.wit`, import it in `world kirin`, bump `PROTOCOL` to `8`, and add `decompiler::{Call, Return, ...}` protocol types.
3. **Host (`kirin-extension-host`):** Add `interfaces/decompiler_v0_1_0.rs` and wire it into `worlds/v0_1_0.rs`.
4. **Service & desktop wiring (`kirin-app`, `kirin`):**
   - Add `source: Option<&'a Path>` and per-run decompilation cache + cap to `Session`, `Run`, and `PanelContext`.
   - Implement `Session::answer_decompiler` backed by `DecompileRequest::run_with_knowledge` (plus a test hook for headless unit tests without `kirin-engine`).
   - Pass `crate::panels::program::source(context.source)` from `packages/kirin/src/extensions.rs` and `packages/kirin/src/panels/extension_panel.rs`.
5. **Tests:** Unit tests in `kirin-app` covering full `DecompilerOutput` -> protocol conversion, `include_tokens: false`, per-run caching, `not-a-function`, `unavailable`, the 128-call cap, all five write operations (including retyping a local with a struct defined earlier in the same run), permission denial, atomic single-undo commit, and dangling-type conflict rejection.
