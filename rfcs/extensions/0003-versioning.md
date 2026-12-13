# 0003: Versioning and compatibility

**Status:** Draft. The scheme exists on the `extensions` branch with one unreleased version, `0.1.0`.

## Summary

The API has a version that is part of the WIT package name, as in `kirin:extension@0.1.0`. Each released version is a frozen copy of the WIT in its own directory. The host has one adapter module per version that converts it to the protocol, which always follows the newest version. Kirin itself therefore handles only the newest version, and an extension built years ago keeps working. This follows the approach of Zed's extension API.

## Versions

API versions use semantic versioning with the usual meaning before 1.0:

- **Patch** (`0.1.0` → `0.1.1`): documentation and behavior fixes that do not change the WIT.
- **Minor before 1.0, major after** (`0.1` → `0.2`): any change to the WIT, including additions. WIT has no optional imports, so an extension built against a newer version with a new function cannot run on a Kirin that lacks it. A new section or function is therefore a new version.

`kirin-extension-api` carries the same version as the WIT it generates bindings from, so an extension's `Cargo.toml` states which API version it targets.

## Layout

```
packages/kirin-extension-api/wit/
    since_v0.1.0/     frozen once 0.1.0 is released
    since_v0.2.0/     the next version, editable until released
packages/kirin-extension-host/src/
    since_v0_1_0/     bindings of 0.1.0 and conversions to the protocol
    since_v0_2_0/
```

A directory is named for the version that introduced it. A released directory is never edited, not even to fix a comment, because extension authors copy it into their own builds.

## How the host picks a version

The host reads the version from the name of the component's `extension` export, such as `kirin:extension/extension@0.1.0`, and dispatches to that version's module. A component that exports no `extension` interface, or one of a version that the host does not know, fails to load with a message that names the version it found.

Because the version is in the export name, every toolchain records it without any work from the extension author. A version marker in a custom section, as Zed uses, would need each language's bindings to emit that section.

## Adapters

Each version module:

1. generates Wasmtime bindings from its own WIT directory,
2. implements the import functions of its version by building protocol calls, and
3. converts protocol answers back into its version's types.

When a newer version changes a type, the protocol follows the newer version, and the older adapters convert. For example, if `0.2.0` adds a field to `function`, the protocol gains the field, and the `0.1.0` adapter drops it when answering. If `0.2.0` removes a function, the `0.1.0` adapter keeps implementing it on top of what remains, or returns `error.invalid` if that is impossible.

Kirin's services never see a version. A behavior that only an old version needs lives in that version's adapter.

## Protocol version

The protocol between Kirin and the host is not the API. It changes whenever the newest API changes, and it is versioned separately by the hand-written `PROTOCOL` number. The host writes a `Hello` with that number before anything else, and Kirin refuses a host built from other definitions. Kirin and the host are always shipped together, so this check only catches development mistakes, such as a stale host binary.

## Dropping a version

Kirin may stop running an API version, but only in a Kirin release whose notes say so, and never within a year of the version being superseded. Dropping a version deletes its WIT directory and its adapter module. The host then refuses those extensions with a message that names the oldest version it runs.

## Release rules

- A version is released when a Kirin release first ships it. Until then its directory can change freely.
- Every released version has an extension in the test suite built against it, so that a conversion mistake in an old adapter fails a test.
- The Rust bindings crate is published once per version, from the commit that releases it.

## Open questions

1. Should `kirin-extension-api` be published to crates.io, or should extension authors depend on it by Git tag?
2. A minor version per added function makes versions frequent. An alternative is to batch additions into a version per Kirin release. That seems right, and should be the rule if nobody objects.
