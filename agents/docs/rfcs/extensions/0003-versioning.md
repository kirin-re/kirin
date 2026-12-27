# 0003: Versioning and compatibility

**Status:** Draft. The `extensions` branch has one unreleased version, `0.1.0`. Per-interface composition is not built yet.

## Summary

The API uses semantic versioning in its WIT package names, such as `kirin:extension@0.1.0`. Released WIT files are frozen and never edited. To avoid duplicating thousands of lines of adapter code across every release, **additions are batched into one API version per Kirin release**, and **unchanged interface interfaces are composed across versions** so they share a single host adapter implementation. The protocol between Kirin and the host always follows the newest API version, so Kirin itself never branches on API versions.

## Versions

API versions use semantic versioning with the usual meaning before 1.0:

- **Patch** (`0.1.0` → `0.1.1`): documentation and behavior fixes that do not change the WIT.
- **Minor before 1.0, major after** (`0.1` → `0.2`): any change to the WIT, including additions. WIT has no optional imports, so an extension built against a newer version with a new function cannot run on a Kirin that lacks it.

Additions are **batched into at most one API version per Kirin release** rather than bumping on every added function. `kirin-extension-api` carries the same version as the WIT world it generates bindings from, so an extension's `Cargo.toml` states which API version it targets.

## Per-interface composition

Copying the entire WIT directory and a full adapter module for every release scales poorly once the API has a dozen or more interfaces. Instead, each Kirin API release defines a `world kirin` that imports each interface at the **last version where that interface changed**:

```
packages/kirin-extension-api/wit/
    since_v0.1.0/     frozen once 0.1.0 is released (world kirin@0.1.0 + v0.1.0 interfaces)
    since_v0.2.0/     world kirin@0.2.0: imports unchanged v0.1.0 interfaces + new/changed v0.2.0 interfaces
packages/kirin-extension-host/src/
    interfaces/         one adapter per (section, interface version), shared across worlds
    worlds/
        v0_1_0.rs     binds world kirin@0.1.0 and wires its interface adapters
        v0_2_0.rs     binds world kirin@0.2.0 and reuses unchanged interface adapters
```

When `0.2.0` adds a `dialogs` interface without changing `functions` or `references`, `world kirin@0.2.0` still imports `functions@0.1.0` and `references@0.1.0`, and `worlds/v0_2_0.rs` links the existing `interfaces/functions_v0_1_0.rs` adapter directly. Only interfaces whose WIT actually changed get a new interface version and adapter.

A released WIT directory is never edited, not even to fix a comment, because extension authors copy it into their own builds.

## How the host picks a version

The host reads the version from the name of the component's `extension` export, such as `kirin:extension/extension@0.1.0`, and dispatches to that version's world module. A component that exports no `extension` interface, or one of a version that the host does not know, fails to load with a message that names the version it found.

Because the version is in the export name, every toolchain records it without any work from the extension author. A version marker in a custom interface, as Zed uses, would need each language's bindings to emit that interface.

## Adapters

Each world module:

1. generates Wasmtime bindings for its frozen world,
2. wires the shared interface adapters for every interface version that the world imports, and
3. converts exported calls and results between that world's version and the protocol.

When a newer version changes a type, the protocol follows the newer version, and older interface adapters convert. For example, if `0.2.0` adds a field to `function`, the protocol gains the field, and the `functions@0.1.0` adapter drops it when answering. If `0.2.0` removes a function, the `0.1.0` adapter keeps implementing it on top of what remains, or returns `error.invalid` if that is impossible.

Kirin's services never see a version. Any compatibility behavior that only an old version needs lives in that version's interface adapter.

## Protocol version

The protocol between Kirin and the host is not the API. It changes whenever the newest API changes, and it is versioned separately by the hand-written `PROTOCOL` number. The host writes a `Hello` with that number immediately on startup, before reading `Request`, and Kirin refuses a host built from other definitions. Kirin and the host are always shipped together, so this check only catches development mistakes, such as a stale host binary.

## Dropping a version

Kirin may stop running an API version, but only in a Kirin release whose notes say so, and never within a year of the version being superseded. Dropping a version deletes its world module and any interface adapters that no remaining world imports. The host then refuses those extensions with a message that names the oldest version it runs.

## Release rules

- A version is released when a Kirin release first ships it. Until then its directory can change freely.
- Every released version has an extension in the test suite built against it so that a conversion mistake in an old adapter fails a test.
- The Rust bindings crate is published once per version, from the commit that releases it.

## Open questions

1. Should `kirin-extension-api` be published to crates.io, or should extension authors depend on it by Git tag?
