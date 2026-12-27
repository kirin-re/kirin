# 0001: Foundation

**Status:** Draft. Process isolation, transport, lazy-resident hosts, and WASI 0.3 capabilities exist on the `extensions` branch. Per-workspace host scoping and concurrent background services are specified in 0016.

## Summary

Extensions are WebAssembly components that run in a separate host process and reach Kirin only through a versioned interface. Inside Kirin, every area that extensions can reach is served by a *service*: a module of `kirin-app` that answers requests about one area against Kirin's state. WebAssembly is one front end of those services. Tests, a scripting console, or an MCP server can be others.

## Goals

1. **Safe by default.** An extension cannot read files, open connections, or see the environment. A crash, a runaway loop, or a memory leak in an extension ends only its own host process. Anything that changes the project, runs in the background, or opens projects needs a permission that the user granted (0005).
2. **Language agnostic.** The API is defined in WIT, the interface language of the WebAssembly component model. Any toolchain that produces a component can target it. Kirin provides Rust bindings, and other languages generate theirs from the same WIT.
3. **Stable.** An extension keeps working when Kirin is updated. Released WIT interfaces never change, and Kirin keeps running extensions built against older versions (0003).
4. **Versatile.** The API should be broad enough that niche features which would otherwise grow Kirin's code base, such as a format-specific annotator, a custom report, or an MCP bridge, can be written as extensions.
5. **Built into Kirin, not bolted on.** Every area that extensions touch is reached through a narrow, documented service. Kirin's own features use the same services where that is natural so that the extension surface is tested by Kirin itself.
6. **Undoable.** Everything an extension changes in a project is one step that the user can undo (0007).

## Non-goals

- **Native plugins.** Kirin does not load shared libraries. They could not be sandboxed, and their ABI would tie extensions to one build of Kirin.
- **Arbitrary UI.** Extensions do not get access to Kirin's widget tree. They contribute to defined places, such as menus, dialogs, panels, status bar activity, and alerts, with content that Kirin renders in its own style (0008, 0009, 0011, 0016).
- **Hot paths.** Extensions do not run inside per-instruction or per-frame loops. Calls cross a process boundary, so the API favors few calls that each return a lot of data.
- **Shared state between extensions.** Each extension sees Kirin and its own storage, never another extension.

## Layers

```mermaid
flowchart TB
    ext["Extension (wasm component)"]
    wit["WIT interfaces<br/><i>kirin-extension-api/wit/since_vX</i>"]
    host["kirin-extension-host<br/><i>Wasmtime, shared adapters per interface version</i>"]
    protocol["kirin-extension-protocol<br/><i>one module per interface, newest API</i>"]
    transport["kirin_analysis::extension<br/><i>starts the host, frames, limits</i>"]
    services["kirin_app::extensions services<br/><i>one module per interface</i>"]
    ui["kirin::extensions<br/><i>contributions: commands, menus, dialogs</i>"]
    state["Kirin state<br/><i>Program, Knowledge, references, …</i>"]
    other["Other front ends<br/><i>tests, console, MCP</i>"]

    ext --> wit --> host --> protocol --> transport --> services --> state
    ui --> services
    other --> services
```

| Layer | Crate | Owns |
| --- | --- | --- |
| WIT | `kirin-extension-api` | The API as extension authors see it. Frozen versioned interfaces and per-release worlds. |
| Host | `kirin-extension-host` | Running components in Wasmtime and converting each API version to the protocol. The only crate that depends on Wasmtime. |
| Protocol | `kirin-extension-protocol` | The messages between Kirin and the host, in the form of the newest API version. |
| Transport | `kirin-analysis` (`extension`) | Starting the host, framing, memory caps, lifetime management, cancellation. |
| Services | `kirin-app` (`extensions`) | Answering requests against Kirin's state, staging edits, and enforcing permissions. No UI. |
| Contributions | `kirin` (`extensions`) | Registering what manifests contribute and anything that needs the UI thread, such as dialogs, status bar activity, and alerts. |

The services are the center of the design. A service takes plain request types and returns plain answer types. It does not depend on whether the request came from a component, a test, or a future MCP server. This is what lets extensions avoid technical debt: a feature built on the services does not depend on how it is reached.

## Process model

Kirin runs each active extension in its own **per-workspace resident `kirin-extension-host` process**, started the same way as a `kirin-engine` server: its own process group, a memory cap, and no core file. Because each Kirin `Workspace` (main window, including the welcome screen) holds at most one project, scoping hosts to `(Workspace, extension_id)` keeps project APIs, undo stacks, status bar activity, and in-memory guest caches strictly isolated per window without requiring `project-id` handles (0016).

```mermaid
sequenceDiagram
    participant UI as Kirin UI thread
    participant W as Kirin worker
    participant H as kirin-extension-host (per-workspace resident)
    H->>W: Hello (protocol version)
    UI->>W: run command (snapshot of program and knowledge)
    W->>H: Envelope(id, Request::Run)
    loop while the request runs
        H->>W: Envelope(id, Call)
        W->>H: Envelope(id, Return)
    end
    H->>W: Envelope(id, Done)
    W->>UI: commit the staged edits as one undo step
    Note over W,H: Host stays alive for the workspace until reload, disable, policy change, or workspace close
```

- **Handshake.** The host writes `Hello` with its `PROTOCOL` number immediately on startup, before reading any request. If Kirin and the host disagree on the protocol version, Kirin sees the mismatch directly instead of a deserialization crash.
- **Lazy by default, opt-in background activation.** Ordinary command and panel extensions never start eagerly at startup; their host starts on the first command run or panel open in that workspace. Extensions that export `service` and hold `permission.run-in-background` auto-start per workspace on their declared trigger (`on-workspace-open` or `on-program-open`, 0016).
- **Requests and concurrency.** Each request (`Manifest`, `Run`, panel lifecycle calls from 0011, or service lifecycle calls from 0016) travels in an envelope tagged with a request ID. With WASI 0.3 async and `store.run_concurrent` (0015, 0016), background service tasks can run concurrently alongside commands, panel updates, and live `SetNetworkPolicy` updates.
- **Calls.** Every import call of the extension becomes one `Call` message, and Kirin answers with one `Return`. Log lines, progress, activity, and alerts are one-way messages.
- **Snapshots.** A run or background transaction reads the program and the project knowledge as they were when it started, plus its own staged edits. Calls are answered on the worker thread from those snapshots so they never wait for the UI thread. Calls that need the user, such as dialogs, are the exception (0009).
- **Cancellation and traps.** Kirin cancels a running request by stopping the host process group immediately. Because a Wasmtime trap poisons an instance, a trap also tears down the instance (or exits the host). Nothing the failed or cancelled run or open transaction staged is committed, any status bar activity is cleared, and any open panels for that extension show their Reload state (0011).

### Host lifetime

Once started in a workspace (lazily on first use, or automatically for an approved `service` extension), an extension's host process is **long-lived**: it stays alive across follow-up commands, panel lifetimes, and welcome-to-project transitions in that workspace.

Kirin stops and restarts a host process only when:

- **Workspace close, reload, disable, or exit:** The user closes the workspace window, reloads or disables the extension (0010), stops the service (0016), or closes Kirin.
- **Filesystem policy change:** The extension's granted `directory` preferences change and require fresh WASI preopens (0015).
- **Trap or cancellation:** A Wasmtime trap poisons the instance or the user cancels an active run.

### Startup discovery and manifest caching

Discovering installed extensions at startup runs in parallel across a bounded worker pool using short-lived `Manifest` requests rather than leaving hosts resident. Kirin caches validated manifests in its cache folder keyed by `(component SHA-256, PROTOCOL)` so unchanged `.wasm` files skip spawning a host process on later startups. Compiled Wasmtime artifacts are cached separately as `<component SHA-256>.cwasm` in the same cache folder.

## Sandbox and limits

| Resource | Limit |
| --- | --- |
| Files | Default none. WASI 0.3 is linked; scoped directories configured via `directory` preferences may be preopened at `/kirin/<key>` once approved (0015). |
| Network | Default none. Scoped HTTP hosts and raw TCP/UDP endpoints may be enabled once approved (0015), and updated live via `SetNetworkPolicy` for running services (0016). |
| Environment | Empty. |
| Standard output and error | Copied into Kirin's log under the extension's ID. |
| Linear memory | 1 GiB per instance. |
| Host process memory | Linear memory plus 512 MiB for the compiler and copied values (hard cap). |
| Lifetime | Per workspace; lazy-started on first use (or on workspace/program open for approved `service` extensions) and kept alive until workspace close, reload, disable, policy change, or trap. |
| Time | No limit on a command run or service; the user cancels or stops it. Reading a manifest is limited to 60 seconds. |
| Program data per call | Pages of at most 4096 items and `read-bytes` reads of at most 16 MiB. |
| File dialogs | `open-file` reads at most 16 MiB; `save-file` writes at most 64 MiB (0009). |
| UI trees and dialogs | At most 10,000 nodes and depth 64 per panel tree; at most 64 fields per form and 4096 items per chooser (0009, 0011). |

Access beyond this sandbox, such as reading a file the user chooses, is granted per call through a interface that asks the user (0009), or through explicit user-approved permissions and capabilities (0005, 0015, 0016).

## Failures

| Failure | What the user sees | Project |
| --- | --- | --- |
| The host executable is missing | The extension is listed as not loaded, with the reason. | Unchanged. |
| The component cannot be compiled or instantiated | The extension is listed as not loaded. | Unchanged. |
| The manifest breaks a rule | The extension is listed as not loaded. | Unchanged. |
| The command or service returns an error | An error toast with the extension's message. | Unchanged. |
| The extension traps or runs out of memory | An error toast naming the trap (and open panels show Reload). | Unchanged. |
| The host crashes or sends malformed frames | An error toast with the host's last diagnostic line. | Unchanged. |
| The user cancels or stops a service | Nothing (activity cleared; open panels show Reload if the host was stopped). | Unchanged. |
| The command or transaction commits | Command message (or "finished") for commands; silent or extension toast for background transactions. | The staged edits, as one undo step. |

## Open questions

1. Should a project be able to require extensions so that opening it offers to install them? This needs content-addressed extension IDs and is left to 0010.
2. The host executable is found through `KIRIN_EXTENSION_HOST`, next to Kirin, or on `PATH`. Release packages do not include it yet (0010).
