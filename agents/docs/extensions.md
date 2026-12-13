# Extensions

An extension is a WebAssembly component that adds commands to Kirin. The user runs a command from the command palette. The command reads the program through the extension API and can change the project, such as by renaming addresses or adding comments. All changes of one run form a single step that the user can undo.

The API is defined in [WIT](https://component-model.bytecodealliance.org/design/wit.html), the interface language of the WebAssembly component model. Any language with a toolchain that produces a component can target it. Rust is the one Kirin provides bindings for, in `kirin-extension-api`.

## Layout

| Path | Role |
| --- | --- |
| `packages/kirin-extension-api` | The WIT of every API version and the Rust bindings. `examples/callers.rs` is a complete extension. |
| `packages/kirin-extension-protocol` | The messages between Kirin and the extension host. |
| `packages/kirin-extension-host` | The `kirin-extension-host` executable, which runs extensions in Wasmtime. It is the only crate that depends on Wasmtime. |
| `packages/kirin-analysis/src/extension.rs` | Finding, starting and talking to the host: `Host`. |
| `packages/kirin-app/src/extensions` | Discovering installed extensions, answering their calls, and committing their changes. |
| `packages/kirin/src/extensions.rs` | Registering extension commands, asking for permissions, and showing runs in the status bar. |

## Processes

Extensions never run inside Kirin. Each request starts a new `kirin-extension-host` process, which loads one component, runs one function of it, and exits. The process starts the same way as a one-off engine query (`engine_command`), so it gets its own process group and a memory cap, and a crash ends only that request. Cancelling a run kills the process, so cancellation works even for an extension that is stuck in a loop and makes no host calls.

```mermaid
sequenceDiagram
    participant K as Kirin (worker thread)
    participant H as kirin-extension-host
    participant E as extension (wasm)
    K->>H: Request::Run { load, command, invocation }
    H->>K: Hello
    H->>E: extension.run(command, invocation)
    E->>H: program.function-at(0x401160)
    H->>K: Message::Call(FunctionAt)
    K->>H: Return::Function(Some(…))
    H->>E: function
    E->>H: project.set-annotation(…)
    H->>K: Message::Call(SetAnnotation)
    K->>H: Return::Edited(Ok)
    E->>H: ok("compute: Called from main.")
    H->>K: Message::Done(Ok(Outcome::Ran(…)))
```

The program, its references and the project knowledge stay in Kirin. The host forwards every import call as a `Message::Call` and waits for the single `Return` that answers it. Log lines and progress go to Kirin as `Message::Log` and `Message::Progress` and need no answer. The extension's own stdout and stderr go to the host's stderr, which Kirin copies into its log.

There are two requests:

- **`Manifest`** calls the `manifest` export and returns the manifest. Kirin runs it for every `*.wasm` file in the extension folder at startup, with a 60-second limit. No program is open at that point. The host traps on any call into `program` or `project`, and the load of that extension fails.
- **`Run`** calls the `run` export with a command ID and an `Invocation`. A run has no time limit. It ends when the extension returns, when it traps, or when the user cancels it with Analysis → Cancel extension command.

### The host

`packages/kirin-extension-host` instantiates the component with these limits:

- WASI 0.2 is linked so that components built by ordinary toolchains instantiate, but nothing is granted: no preopened folders, no environment variables, no network, and no name lookup.
- Linear memory is capped at 1 GiB (`MEMORY` in `kirin-analysis`). The host process is capped at that plus 512 MiB for the compiler and the values that pass through it.
- Compiled code is kept in the cache folder as `extensions/<sha256 of the component>.cwasm`. Compiling takes from a fraction of a second for a small Rust component to several seconds for one that embeds a language runtime. Wasmtime refuses cached code from another Wasmtime version or configuration, and the host then compiles again. Precompiled code shipped with an extension is never loaded, because the host cannot verify it.

### The messages

`kirin-extension-protocol` defines the messages. They are postcard frames with the same framing as the engine messages (`kirin_engine_protocol::frame`). The host writes a `Hello` with the protocol number first, and Kirin refuses a host built from other definitions. `PROTOCOL` is a number written by hand: raise it in any change that alters the encoded form of a message.

`Call` has one variant for each import function of the newest API, and `Return` has one variant for each shape of answer. A failed call returns `CallError::Denied` or `CallError::Invalid`, which become the WIT `error` variant inside the extension.

## The API

The WIT package is `kirin:extension`, and an extension targets the world `kirin`:

| Interface | Direction | Contents |
| --- | --- | --- |
| `types` | shared | `address`, `address-range`, `permission`, and `error`. |
| `host` | import | `log` and `progress`. |
| `program` | import | Reading the program: `info`, `regions`, `functions`, `function-at`, `instructions`, `read-bytes`, `name`, `annotation`, `references-to`, and `references-from`. |
| `project` | import | Changing the project: `set-annotation`. |
| `extension` | export | `manifest`, which returns the manifest, and `run`, which runs one command. |

The doc comments in the WIT file are the reference for each function. A few rules apply across the API:

- **The program is a snapshot.** A run sees the program and knowledge as they were when it started, plus its own staged changes. `name` and `annotation` reflect a `set-annotation` call immediately.
- **Lists are paged.** `functions`, `instructions` and `references-to` take a `limit`, and Kirin returns at most 4096 items per call whatever the limit (`PAGE` in `kirin-app/src/extensions/session.rs`). An extension continues from the last item until a page comes back empty.
- **References may be incomplete.** `references-to` answers from the reference index of background analysis, which is complete only once the reference walk has finished.
- **Changes are staged.** `set-annotation` adds a change to a `knowledge::Batch`. When `run` returns `ok`, Kirin commits the batch as one undo step, `Action::RunExtension`, with each assertion's origin set to `Origin::Extension(id)`. When `run` returns `err`, traps or is cancelled, the batch is discarded.

### Permissions

Reading the program needs no permission. Changing the project needs `edit-project`.

An extension lists the permissions it may use in its manifest. Before the first run of a command whose extension lists a permission the user has not granted, Kirin asks the user. The user can allow it, which Kirin saves in `extension_grants` of the preferences, keyed by the extension ID. The user can also run the command without the permission, in which case every call that needs it fails with `error.denied`. A call that needs a permission missing from the manifest is denied even if the user granted it.

### Manifest rules

The host checks the manifest that `manifest` returns and fails the load if it breaks a rule:

- The extension ID has 1 to 64 characters of lowercase letters, digits, `-` and `.`. It must stay the same across versions of the extension, because grants are keyed by it.
- Command IDs have 1 to 64 characters of lowercase letters, digits and `-`, and are unique within the extension.
- When two installed files have the same extension ID, Kirin loads the first in order of file name and refuses the other.

Each command is registered as the Kirin command `extension.<extension id>.<command id>` and shown in the palette as "Name: Label".

## Versions

The API follows the approach of Zed's extension API. Each released version has a frozen directory of WIT, `wit/since_v<version>`, and the version is part of the package name, as in `kirin:extension@0.1.0`. A released directory is never edited.

The host has one module for each version, such as `since_v0_1_0.rs`. Each module generates its bindings from its own WIT directory and converts between them and the protocol types. The protocol types always follow the newest version, so Kirin itself handles only one version. The host reads the version from the name of the component's `extension` export (`component::api_version`) and dispatches on it in `main.rs`.

To add a version:

1. Copy the newest WIT directory to `since_v<new version>` and change the copy.
2. Change the protocol types to match the new version, and raise `PROTOCOL`.
3. Add a host module for the new version, and change the older modules so that they convert their types into the new protocol types.
4. Add the version to the dispatch in `main.rs`.
5. Point the `generate!` call of `kirin-extension-api` at the new directory and raise the crate's version.

Until a version is released, its directory can still change. `0.1.0` is unreleased.

## Building an extension

In Rust, an extension is a `cdylib` crate that depends on `kirin-extension-api`, implements `Extension`, and calls `export!`. Build it for the `wasm32-wasip2` target, which produces a component directly:

```sh
rustup target add wasm32-wasip2
cargo build -p kirin-extension-api --example callers --target wasm32-wasip2 --release
cp target/wasm32-wasip2/release/examples/callers.wasm ~/.local/share/kirin/extensions/
```

Kirin reads the extension folder (`kirin_analysis::extension::folder`, `extensions` in the data folder) once at startup. A file that fails to load is logged and skipped, and so is a folder that cannot be read.

Other languages need a component toolchain and the WIT directory, such as `wit-bindgen` for C, `componentize-py` for Python, or `jco` for JavaScript. Only Rust has been tried.

## Tests

`packages/kirin-app/tests/extensions.rs` builds the example extension, runs it on a small C program, and checks discovery, the manifest, permissions, the comment it writes, and undo. It is ignored by default because it needs the engine, the host, the `wasm32-wasip2` target and a C compiler:

```sh
cargo build -p kirin-extension-host
KIRIN_ENGINE=$PWD/target/debug/kirin-engine KIRIN_EXTENSION_HOST=$PWD/target/debug/kirin-extension-host \
    cargo test -p kirin-app --test extensions -- --ignored
```

`Host::discover` looks for the host executable in this order:

1. The `KIRIN_EXTENSION_HOST` environment variable.
2. Beside the Kirin executable.
3. On `PATH`.
