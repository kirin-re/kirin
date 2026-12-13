# 0001: Foundation

**Status:** Draft. The process model and the transport described here exist on the `extensions` branch. The service layer does not exist as a separate layer yet.

## Summary

Extensions are WebAssembly components that run in a separate host process and reach Kirin only through a versioned interface. Inside Kirin, every area that extensions can reach is served by a *service*: a module of `kirin-app` that answers requests about one area against Kirin's state. WebAssembly is one front end of those services. Tests, a scripting console, or an MCP server can be others.

## Goals

1. **Safe by default.** An extension cannot read files, open connections, or see the environment. A crash, a runaway loop, or a memory leak in an extension ends only its own run. Anything that changes the project needs a permission that the user granted.
2. **Language agnostic.** The API is defined in WIT, the interface language of the WebAssembly component model. Any toolchain that produces a component can target it. Kirin provides Rust bindings, and other languages generate theirs from the same WIT.
3. **Stable.** An extension keeps working when Kirin is updated. A released API version never changes, and Kirin keeps running extensions built against older versions (0003).
4. **Versatile.** The API should be broad enough that niche features which would otherwise grow Kirin's code base, such as a format-specific annotator or a custom report, can be written as extensions.
5. **Built into Kirin, not bolted on.** Every area that extensions touch is reached through a narrow, documented service. Kirin's own features use the same services where that is natural, so that the extension surface is tested by Kirin itself.
6. **Undoable.** Everything an extension changes in a project is one step that the user can undo (0007).

## Non-goals

- **Native plugins.** Kirin does not load shared libraries. They could not be sandboxed, and their ABI would tie extensions to one build of Kirin.
- **Arbitrary UI.** Extensions do not get access to Kirin's widget tree. They contribute to defined places, such as menus, dialogs, and panels, with content that Kirin renders in its own style (0008, 0009, 0011).
- **Hot paths.** Extensions do not run inside per-instruction or per-frame loops. Calls cross a process boundary, so the API favors few calls that each return a lot of data.
- **Shared state between extensions.** Each extension sees Kirin and its own storage, never another extension.

## Layers

```mermaid
flowchart TB
    ext["Extension (wasm component)"]
    wit["WIT sections<br/><i>kirin-extension-api/wit/since_vX</i>"]
    host["kirin-extension-host<br/><i>Wasmtime, one module per API version</i>"]
    protocol["kirin-extension-protocol<br/><i>one module per section, newest API</i>"]
    transport["kirin_analysis::extension<br/><i>starts the host, frames, limits</i>"]
    services["kirin_app::extensions services<br/><i>one module per section</i>"]
    ui["kirin::extensions<br/><i>contributions: commands, menus, dialogs</i>"]
    state["Kirin state<br/><i>Program, Knowledge, references, …</i>"]
    other["Other front ends<br/><i>tests, console, MCP</i>"]

    ext --> wit --> host --> protocol --> transport --> services --> state
    ui --> services
    other --> services
```

| Layer | Crate | Owns |
| --- | --- | --- |
| WIT | `kirin-extension-api` | The API as extension authors see it. One frozen directory per released version. |
| Host | `kirin-extension-host` | Running components in Wasmtime, and converting each API version to the protocol. The only crate that depends on Wasmtime. |
| Protocol | `kirin-extension-protocol` | The messages between Kirin and the host, in the form of the newest API version. |
| Transport | `kirin-analysis` (`extension`) | Starting the host, framing, memory caps, cancellation. |
| Services | `kirin-app` (`extensions`) | Answering requests against Kirin's state, staging edits, and enforcing permissions. No UI. |
| Contributions | `kirin` (`extensions`) | Registering what manifests contribute, and anything that needs the UI thread, such as dialogs. |

The services are the center of the design. A service takes plain request types and returns plain answer types. It does not know whether the request came from a component, a test, or a future MCP server. This is what lets extensions avoid technical debt: a feature built on the services does not depend on how it is reached.

## Process model

Kirin starts one `kirin-extension-host` process for each request, and the process exits when the request is done. The process starts the same way as a one-off engine query, so it has its own process group, a memory cap, and no core file.

```mermaid
sequenceDiagram
    participant UI as Kirin UI thread
    participant W as Kirin worker
    participant H as kirin-extension-host
    UI->>W: run command (snapshot of program and knowledge)
    W->>H: Request::Run
    H->>W: Hello
    loop while the extension runs
        H->>W: Call (one section request)
        W->>H: Return
    end
    H->>W: Done
    W->>UI: commit the staged edits as one undo step
```

- **Requests.** There are two today: `Manifest`, which loads the component and returns its manifest, and `Run`, which runs one command.
- **Calls.** Every import call of the extension becomes one `Call` message, and Kirin answers with one `Return`. Calls are synchronous for the extension. Log lines and progress are one-way messages.
- **Snapshots.** A run reads the program and the project knowledge as they were when it started, plus its own staged edits. Calls are answered on the worker thread from those snapshots, so they never wait for the UI thread. Calls that need the user, such as dialogs, are the exception (0009).
- **Cancellation.** Kirin kills the host process. Nothing the run staged is committed.

### Why one process per request

A process per request keeps every run independent. A run that leaks memory or corrupts its own state cannot affect the next one, and there is no lifetime to manage. The cost is startup: Wasmtime compiles a component the first time it is loaded, which takes from a fraction of a second to several seconds, so the host keeps compiled code in Kirin's cache folder and later requests load it in milliseconds.

Panels (0011) and the later events part need code that answers many small requests quickly and keeps state between them. They will add a resident mode, in which one host process keeps one instance and answers requests tagged with IDs, as the engine servers do. The protocol keeps `Request` separate from the framing so that a resident mode can wrap it in an envelope without changing the sections.

## Sandbox and limits

| Resource | Limit |
| --- | --- |
| Files | None. WASI 0.2 is linked so that components from ordinary toolchains instantiate, but no folder is preopened. |
| Network | None. Sockets and name lookup are disabled. |
| Environment | Empty. |
| Standard output and error | Copied into Kirin's log under the extension's ID. |
| Linear memory | 1 GiB per instance. |
| Host process memory | Linear memory plus 512 MiB for the compiler and copied values. |
| Time | No limit on a run. The user cancels it. Reading a manifest is limited to 60 seconds. |
| Program data per call | Pages of at most 4096 items and reads of at most 16 MiB. |

Access beyond this sandbox, such as reading a file the user chooses, is granted per call through a section that asks the user (0009), never as a standing capability.

## Failures

| Failure | What the user sees | Project |
| --- | --- | --- |
| The host executable is missing | The extension is listed as not loaded, with the reason. | Unchanged. |
| The component cannot be compiled or instantiated | The extension is listed as not loaded. | Unchanged. |
| The manifest breaks a rule | The extension is listed as not loaded. | Unchanged. |
| The command returns an error | An error toast with the extension's message. | Unchanged. |
| The extension traps or runs out of memory | An error toast naming the trap. | Unchanged. |
| The host crashes or sends malformed frames | An error toast with the host's last diagnostic line. | Unchanged. |
| The user cancels | Nothing. | Unchanged. |
| The command returns successfully | Its message, or "finished". | The staged edits, as one undo step. |

## Open questions

1. Should a project be able to require extensions, so that opening it offers to install them? This needs content-addressed extension IDs and is left to 0010.
2. Should the resident mode replace the one-shot mode entirely once it exists, or should commands keep the isolation of one process per run?
3. The host executable is found through `KIRIN_EXTENSION_HOST`, next to Kirin, or on `PATH`. Release packages do not include it yet (0010).
