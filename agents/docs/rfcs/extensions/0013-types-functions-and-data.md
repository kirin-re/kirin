# 0013: Types, function edits, and data classification

**Status:** Accepted.

## Summary

This part adds two new API interfaces (`types` and `data`) and extends the existing `functions` interface so extensions can inspect and define user types, create or edit functions and their C signatures, and classify byte ranges as code, undefined, or typed data.

Every write uses the existing `edit-project` permission (0005) and stages assertions into the run's `knowledge::Batch` (0007), so an extension can define a struct, apply it to a table in memory, create functions, and set their prototypes in one atomic, single-undo transaction. Kirin's own forms and extensions share the exact same staging and validation implementation.

## Motivation

Today an extension can only write names and comments (`annotations::set-annotation`). That allows scanners, xref explorers, and symbol importers, but leaves a large class of reverse-engineering workflows half-finished:

- **Runtime & metadata recoverers** (Go `.gopclntab`, Rust/C++ RTTI, vtables, ObjC/Swift metadata) can parse structures from `program::read-bytes`, but cannot create the recovered structs, type the tables, or create missing functions.
- **Signature & header importers** (FLIRT/Function-ID matchers, C header / SDK / PDB / DWARF importers) can rename matched functions, but cannot define types or apply parameter/return prototypes.
- **Data-layout helpers** (string tables, jump tables, struct overlays) cannot classify byte ranges as typed data, arrays, or code.

All of these already exist inside `kirin_app::knowledge` (`edit_types`, `edit_function`, `edit_declaration`, `classify`, `classify_ranges`) and `kirin_app::types::c` (`parse`, `parse_type`, `parse_prototype`). Exposing them through staged `Batch` operations unlocks these workflows without inventing a parallel data model.

## Design

### Two-step staging in `kirin_app::knowledge`

Following 0007, each existing one-step knowledge edit is split into a staging method on `Knowledge` (which validates against the snapshot **plus** any earlier changes in `&mut Batch`) and the shared `commit_batch` transaction:

| Area | Existing one-step method | New staging method |
| --- | --- | --- |
| User types | `edit_types` | `batch_types(&self, program, batch, edits)` |
| Functions | `edit_function` | `batch_function(&self, program, batch, entry, edit, prototype)` |
| Signatures | `edit_declaration` | `batch_declaration(&self, program, batch, entry, prototype)` |
| Classification | `classify`, `classify_ranges` | `batch_classify(&self, program, batch, ranges, kind)` |

Kirin's own desktop forms continue calling the one-step methods, which become thin wrappers that create a `Batch`, call the staging method, and commit.

### Staging-only edits and post-commit decoding

`functions::create-function` and `data::classify(..., code)` stage assertions only; they do **not** run synchronous `reachable_code` disassembly during the extension run. Once the run commits its `Batch` to `Knowledge`, Kirin's reactive analysis layer (`analysis::decode::inputs` reading `created_functions`, and `analysis::classification` recomposing `Classification::Code` ranges) picks up the new revision and decodes in the background automatically.

This keeps bulk function creation (e.g., GoReSym or FLIRT matchers creating thousands of functions in one run) fast and non-blocking. Because decoding runs asynchronously after commit, calling `instructions::function-instructions(entry)` within the *same* run on a newly created function in previously undecoded bytes will not see decoded instructions yet.

### Read-your-own-writes inside a run

Extensions routinely compose edits within a single command:

1. `types::define-types("struct vtable { void *dtor; void *run; };")`
2. `data::define-data(0x405000, typed({ type-name: "vtable", count: 1 }))`
3. `functions::create-function(0x401200, none, some("Foo::run"))`
4. `functions::set-signature(0x401200, "void Foo_run(struct Foo *this)")`

To make step 2 and step 4 see the type from step 1 and the function from step 3, `Session` overlays its staged `Batch` on top of the run's `Knowledge` snapshot for:

- `types::types`, `types::get-type`, and type-name resolution inside `types::define-types`, `data::classify`, `data::define-data`, and `functions::set-signature`;
- `functions::functions`, `functions::function-at`, `functions::signature`, and `functions::is-noreturn`;
- `data::classifications` and `data::classification-at`.

For a function newly created in the current run (before analysis has decoded its body), `functions::function-blocks(entry)` returns the explicit `[entry, end)` range if `end` was supplied, or an empty list until the edit commits and background decoding runs.

### Structural conflict checking at commit time

When `commit_batch` applies a run's staged changes onto the latest `Knowledge`, it enforces both checks from 0007:

1. **Assertion conflicts:** Every staged assertion's *before* value must still match the current knowledge.
2. **Structural conflicts:**
   - Any staged classification range must not overlap a range whose classification changed concurrently since the snapshot revision.
   - Any staged function edit must not collide with a function created, resized, or deleted concurrently at an overlapping range.
   - Any staged `data::typed` or `functions::set-signature` referencing a user type by name must still find that type present after applying the batch's own type edits (preventing dangling references if the user deleted the type while the extension ran).

If any check fails, nothing is committed and the run fails with a conflict error.

### WIT Interfaces

#### 1. `types` (new interface: `types.wit`)

User types are defined using Kirin's own C type syntax (`kirin_app::types::c::parse`) and inspected through structured records mirroring `kirin_core::types::TypeKind` alongside canonical C text, so extensions inspecting structs, unions, or enums never need to parse C.

```wit
package kirin:extension@0.1.0;

/// Reading, defining, and removing user types.
interface types {
    use common.{error};

    /// High-level category of a user type.
    enum type-kind {
        struct-type,
        union-type,
        enum-type,
        typedef-type,
        function-type,
    }

    /// One field of a struct or union.
    record struct-field {
        name: string,
        /// Byte offset from the start of the record (always 0 for unions).
        offset: u64,
        /// Byte size of the field under the program's data layout, if known.
        size: option<u64>,
        /// Formatted C type expression of the field (e.g. `"uint32_t"`, `"const char *"`).
        type-name: string,
        comment: string,
    }

    /// Body of a struct or union type.
    record record-body {
        size: u64,
        fields: list<struct-field>,
    }

    /// One named value of an enum.
    record enum-member {
        name: string,
        value: s64,
        comment: string,
    }

    /// Body of an enum type.
    record enum-body {
        /// Size of the underlying integer in bytes.
        size: u8,
        signed: bool,
        /// If true, values may combine members with bitwise OR.
        is-flags: bool,
        members: list<enum-member>,
    }

    /// Structured definition body mirroring `kirin_core::types::TypeKind`.
    variant type-body {
        struct-type(record-body),
        union-type(record-body),
        enum-type(enum-body),
        /// Formatted target C type expression.
        typedef-type(string),
        /// Formatted C function signature.
        function-type(string),
    }

    /// Summary returned when paging through the type table.
    record type-summary {
        name: string,
        kind: type-kind,
        /// Byte size under the program's data layout, if complete.
        size: option<u64>,
        /// Byte alignment under the program's data layout, if complete.
        align: option<u64>,
    }

    /// Full definition of one user type.
    record type-definition {
        name: string,
        size: option<u64>,
        align: option<u64>,
        comment: string,
        body: type-body,
        /// Canonical C definition formatted by Kirin.
        c-source: string,
    }

    /// Lists user and debug types in ascending name order, strictly after `after`.
    /// Pass `""` for the first page. Capped at 4096 items per call.
    types: func(after: string, limit: u32) -> list<type-summary>;

    /// Returns the full definition of `name`, if it exists in the type table.
    get-type: func(name: string) -> option<type-definition>;

    /// Parses one or more C type declarations (`struct`, `union`, `enum`, `typedef`)
    /// and stages them in the project, replacing existing user types of the same name.
    ///
    /// Needs `permission.edit-project`. Returns the names of the defined types in order.
    /// Fails with `invalid` if `c-source` exceeds 256 KiB, has syntax errors, contains
    /// cyclic by-value definitions, or resizes a type in a way that invalidates existing uses.
    define-types: func(c-source: string) -> result<list<string>, error>;

    /// Removes the user type `name`.
    ///
    /// Needs `permission.edit-project`. Fails with `invalid` if `name` does not exist
    /// as a user type or is still referenced by another type, data item, or signature.
    remove-type: func(name: string) -> result<_, error>;
}
```

#### 2. `functions` (additions to `functions.wit`)

```wit
    /// Returns the function's C prototype if a signature is known, or `none`.
    signature: func(entry: address) -> option<string>;

    /// Returns whether the function at `entry` is marked noreturn, or `none` if no function
    /// starts at `entry`.
    is-noreturn: func(entry: address) -> option<bool>;

    /// Creates a function starting at `entry` with an optional exclusive `end` address and
    /// optional `name`. Stages the `FunctionEdit` assertion; background decoding runs after
    /// commit.
    ///
    /// Needs `permission.edit-project`. Fails with `invalid` if `entry` is unmapped,
    /// `end` is present and `<= entry`, or `name` is invalid.
    create-function: func(
        entry: address,
        end: option<address>,
        name: option<string>,
    ) -> result<_, error>;

    /// Marks `entry` as not starting a function (the decoded instructions are kept).
    ///
    /// Needs `permission.edit-project`.
    delete-function: func(entry: address) -> result<_, error>;

    /// Sets the C prototype of the function at `entry` (for example,
    /// `"int parse(const char *buf, size_t len)"`), or clears the saved signature if
    /// `prototype` is empty.
    ///
    /// Needs `permission.edit-project`. Parses against the snapshot plus any types staged
    /// earlier in the same run.
    set-signature: func(entry: address, prototype: string) -> result<_, error>;

    /// Sets whether the function at `entry` never returns to its caller.
    ///
    /// Needs `permission.edit-project`.
    set-noreturn: func(entry: address, noreturn: bool) -> result<_, error>;
```

#### 3. `data` (new interface: `data.wit`)

Mirrors `kirin_core::data::{Scalar, Encoding, DataType}` and `kirin_app::knowledge::classification::Classification`, referencing user types by name rather than internal `TypeId`.

```wit
package kirin:extension@0.1.0;

/// Reading and changing how mapped byte ranges are classified (code, undefined, or data).
interface data {
    use common.{address, address-range, error};

    /// Fixed-size scalar value type.
    enum scalar {
        uint8,
        uint16,
        uint32,
        uint64,
        int8,
        int16,
        int32,
        int64,
        float32,
        float64,
        pointer,
    }

    /// Character encoding of a string item.
    enum string-encoding {
        ascii,
        utf8,
        utf16,
        utf32,
    }

    /// Consecutive elements of a scalar type.
    record array-type {
        element: scalar,
        count: u32,
    }

    /// One or more consecutive values of a named user type.
    record typed-data {
        type-name: string,
        count: u32,
    }

    /// Type of a classified data item.
    variant data-type {
        scalar(scalar),
        array(array-type),
        string-data(string-encoding),
        typed(typed-data),
    }

    /// Classification of a mapped byte range.
    variant classification {
        code,
        undefined,
        data(data-type),
    }

    /// One classified byte range in the program.
    record classified-range {
        range: address-range,
        kind: classification,
    }

    /// Lists user-classified ranges starting at or after `start`, in ascending address order.
    /// Capped at 4096 items per call.
    classifications: func(start: address, limit: u32) -> list<classified-range>;

    /// Returns the classified range covering `address`, if any.
    classification-at: func(address: address) -> option<classified-range>;

    /// Classifies `range` as code, undefined, or data of `kind`.
    ///
    /// Needs `permission.edit-project`. Fails with `invalid` if `range` is empty or unmapped,
    /// if a referenced `type-name` does not exist or has zero/unknown size, or if the range
    /// would create more than 65,536 individual items (use `array` or `typed` with `count`).
    classify: func(range: address-range, kind: classification) -> result<_, error>;

    /// Convenience helper that classifies `[address, address + size)` for a single scalar,
    /// array, or named user type whose byte length is determined by `kind` and the program's
    /// data layout. Returns the resulting classified range.
    ///
    /// Needs `permission.edit-project`. Fails with `invalid` for `string-data` (whose length
    /// is determined by the caller's range; use `classify` instead).
    define-data: func(address: address, kind: data-type) -> result<address-range, error>;
}
```

### Limits and Safety

- **Single permission:** All write calls require `permission.edit-project` (updating the desktop prompt description to cover names, comments, types, functions, and data).
- **Bounded inputs & batches:**
  - `types::define-types` caps `c-source` at 256 KiB per call.
  - `data::classify` preserves Kirin's `MAX_ITEMS_PER_RANGE` (65,536 items per range).
  - A single run caps total staged assertions in `Batch` at 50,000 so a runaway extension cannot exhaust host memory before commit.
- **Protocol version:** Adding `types`, `data`, and the new `functions` methods bumps `kirin_extension_protocol::PROTOCOL` and adds `types` and `data` modules across the four layers specified in 0004 (`wit`, `kirin-extension-protocol`, `kirin-extension-host`, `kirin-app`).

## Rollout Plan

1. **Knowledge two-step refactor (`kirin-app`):** Extract `batch_types`, `batch_function`, `batch_declaration`, and `batch_classify` in `kirin-app/src/knowledge/`, plus structural conflict validation in `commit_batch`. Verify all existing `kirin-app` knowledge and classification tests pass unchanged.
2. **WIT & protocol (`kirin-extension-api`, `kirin-extension-protocol`):** Add `types.wit`, `data.wit`, and the new `functions.wit` methods; bump `PROTOCOL`; add protocol `Call`/`Return` enums and types.
3. **Host & service (`kirin-extension-host`, `kirin-app`):** Add `interfaces/types_v0_1_0.rs`, `interfaces/data_v0_1_0.rs`, extend `interfaces/functions_v0_1_0.rs`, and implement `Session` handlers with batch-over-snapshot reads.
4. **End-to-end tests:** Extend the test Wasm extension to define a struct, inspect its structured `type-body`, classify a table with `data::define-data`, create a function, apply a C prototype referencing the new struct, read all of them back within the same run, commit in one undo step, and verify conflict rejection when the underlying range or type changes concurrently.
