# 0016: Background Services, Notifications, and Workspace Control

**Status:** Draft

**Depends on:** 0001, 0005, 0007, 0010, 0011, 0015

## Summary

Adds **per-workspace background services** to Kirin's extension system, along with the supporting host and UI primitives needed to run long-lived background tasks safely:

- **Per-workspace host scoping:** Extension hosts are scoped to a single `Workspace` (main window, including the welcome screen). Because each `Workspace` holds at most one project, all existing WIT APIs (`program`, `functions`, `annotations`, `storage(project)`) remain unambiguous without `project-id` handles.
- **Opt-in `service` activation:** Ordinary command and panel extensions stay lazy-started on first use. Extensions that export `service` and hold `permission.run-in-background` auto-start per workspace on a declared trigger: `on-workspace-open` (including the welcome screen, enabling MCP servers that can open projects on demand) or `on-program-open`.
- **Concurrent host loop:** `kirin-extension-host` moves to an async stdin dispatch loop backed by Wasmtime's `store.run_concurrent` so background tasks (TCP/HTTP listeners, WebSocket clients, polling loops) stay live while concurrently handling commands, panel events, and live `SetNetworkPolicy` updates.
- **Explicit background transactions:** Background tasks can read freely, but any project mutation outside `run-command` must be wrapped in `begin(label)` / `commit()` / `abort()`, committing as one named undo step via RFC 0007's conflict checks and auto-aborting on error, disconnect, or project close.
- **Background UI communication:** Generalizes Kirin's status bar activity (`app.hub.progress`) to per-extension slots, adds non-blocking toasts (`notifications::notify`), adds live panel refresh (`panels::invalidate`), and defines clear rules for `dialogs` called from background tasks.
- **Workspace project control:** Adds `workspace::open-project` and `workspace::create-project` gated by a dedicated `permission.manage-projects` grant. When called from a workspace that already has a project open, Kirin opens a **new workspace window** rather than replacing the active project.

## Motivation

RFC 0015 gave extensions scoped WASI 0.3 HTTP, raw sockets, and filesystem access inside a long-lived `kirin-extension-host`, but execution is still strictly request-driven: the host only runs guest code while a command or panel callback is in flight. Several high-value reverse-engineering workflows need unsolicited background execution:

- **MCP and external RPC servers** that listen on loopback (`127.0.0.1`) even while Kirin is on the welcome screen, open a requested project, and answer live analysis queries.
- **Live debugger and emulator bridges** (GDB RSP, LLDB, QEMU, Frida) that push breakpoint hits, register updates, or memory changes into open panels while the user works.
- **Collaborative and symbol-sync clients** (Lumina, BinSync, team servers) that maintain persistent connections and apply incoming renames or comments as clean undoable batches.
- **Background watchers and remote analyzers** that stream progress in the status bar and notify the user when results arrive.

## Design

### 1. Per-Workspace Host Scoping

Each Kirin `Workspace` (main window, including the welcome screen) owns at most one open project, one status bar, one toast target, and one undo stack. Scoping extension hosts to `(Workspace, extension_id)` rather than globally across projects gives three guarantees:

1. **Unambiguous project APIs:** Every `program::*`, `functions::*`, `annotations::*`, and `storage(project)` call targets the workspace's single open project. While the workspace is on the welcome screen (no project open), project-scoped calls return `error.no-program` rather than trapping.
2. **Isolated in-memory state:** Caches, symbol tables, and remote connections in Wasm memory never bleed across unrelated projects open in other windows.
3. **Clean teardown:** Closing a workspace window shuts down all of its extension hosts, aborts any open transactions, and clears its status bar activity slots.

#### Multi-window listening services

Because each workspace spawns its own host for an enabled service, two open Kirin windows will each run an instance of a listening service (such as an MCP server). If the service binds a fixed port (e.g. `127.0.0.1:8765`), the second window's `bind()` will return `EADDRINUSE`; listening extensions should handle this gracefully (for example, by falling back to an ephemeral port and advertising it in their panel or status bar, or reporting a clear status).

### 2. Permissions (Extending RFC 0005)

Two new coarse permissions are added to `common.permission` and approved at **enable time** (RFC 0005):

| Permission | Allows |
| --- | --- |
| `run-in-background` | Auto-starting a workspace service on declared activation triggers and subscribing to workspace/program events. |
| `manage-projects` | Opening, creating, and importing projects from files on disk via `workspace`. |

- A service extension never auto-starts until the user has enabled it and approved its requested permissions and RFC 0015 capabilities.
- Because loading a binary into Kirin allows reading its bytes via `program::read-bytes`, the enable-time prompt for `manage-projects` explicitly states that the extension can open, create, and import projects from files on the user's computer.

### 3. Activation Triggers & Service Interface

Ordinary command and panel extensions remain lazy-started on first command run or panel open. An extension opts into background execution by declaring an activation trigger and optional event subscriptions in `extension-manifest`, and exporting the `service` interface:

```wit
/// When Kirin automatically starts an extension's workspace service.
enum activation {
    /// Never auto-start; start lazily on first command or panel open (default).
    on-demand,
    /// Auto-start as soon as a workspace opens, including the welcome screen.
    on-workspace-open,
    /// Auto-start when a project/program is opened in a workspace.
    on-program-open,
}

/// Optional workspace and program events a service may subscribe to.
enum service-event {
    project-opened,
    project-closed,
    analysis-completed,
    annotations-changed,
    selection-changed,
}

record service-config {
    activation: activation,
    events: list<service-event>,
}
```

`extension-manifest` gains `service: option<service-config>` (defaults to `none` for lazy extensions). Declaring `service: some(...)` with `on-workspace-open` or `on-program-open` requires `permission.run-in-background` in `manifest.permissions`; manifest validation rejects manifests that omit it.

```wit
/// Exported by extensions that run a per-workspace background service.
interface service {
    use common.{address};

    /// Event delivered to a running service.
    variant event {
        project-opened,
        project-closed,
        analysis-completed,
        annotations-changed,
        selection-changed(address),
    }

    /// Called once when the service starts in a workspace.
    ///
    /// May return immediately or run a long-lived async loop (WASI 0.3).
    /// Returning `err(msg)` logs the error, shows an error toast, and stops the service.
    start: async func() -> result<_, string>;

    /// Called for each subscribed workspace or program event.
    on-event: async func(event: event);

    /// Called before Kirin stops the host (workspace close, disable, reload, or user stop).
    /// Kirin enforces a short grace timeout (e.g. 2 seconds) before terminating the process.
    stop: async func();
}
```

- **Composable worlds:** `world kirin-service` includes `kirin` plus the new imports (`transactions`, `notifications`, `workspace`) and exports `service`; extensions that contribute both panels and a background service target `world kirin-full` (exporting `extension`, `panels`, and `service`).
- **Opt-in event delivery:** Kirin only delivers events listed in `service-config.events` so idle services are not woken up on high-frequency changes like cursor moves.

### 4. Concurrent Host Runtime (`kirin-extension-host`)

To keep background tasks live while still answering commands, panel updates, and policy changes:

1. **Async IPC loop:** `kirin-extension-host` reads framed requests from `stdin` asynchronously on its Tokio runtime and dispatches them concurrently into the Wasmtime store via `store.run_concurrent`.
2. **Unsolicited host → Kirin messages:** Because background tasks can initiate calls (`transactions`, `notifications`, `panels::invalidate`, `workspace`, or read calls) outside any active `Run` envelope, the wire protocol uses distinct request/call IDs so Kirin can multiplex unsolicited service calls alongside foreground commands and panel requests.
3. **Live `SetNetworkPolicy`:** Instead of resetting `NetworkPolicy` to `DenyAll` between individual requests, a running service keeps its effective `NetworkPolicy` active while running. When the user changes a `url` preference or revokes a network grant, Kirin sends a host-level `Request::SetNetworkPolicy(policy)` that updates `PolicyHandle` immediately without restarting the process. (Filesystem preopen changes still restart the host as in RFC 0015.)

### 5. Explicit Background Transactions (`transactions.wit`)

Inside `run-command`, Kirin continues to stage edits implicitly and commit them when the command returns (RFC 0007). Outside `run-command` (in a background service task), reads are allowed at any time, but any project mutation (`annotations`, `functions`, `types`, `data`, `locals`, or project `storage`) requires an active explicit transaction:

```wit
/// Explicit undoable transactions for edits made outside `run-command`.
interface transactions {
    use common.{error};

    /// Starts a staged write transaction against the current project.
    ///
    /// Needs `permission.edit-project`. Fails with `invalid` if a transaction is already open
    /// for this host or if no project is open.
    begin: func(label: string) -> result<_, error>;

    /// Commits all staged edits as a single undo step labelled `<label> (<extension>)`.
    ///
    /// Uses RFC 0007 conflict detection; fails with `invalid` on conflict and discards the batch.
    commit: func() -> result<_, error>;

    /// Discards all staged edits in the current transaction.
    abort: func();
}
```

- Calling a project setter outside `run-command` without an active transaction returns `error.invalid("no active transaction")`.
- **Automatic rollback:** If the extension traps, disconnects, is disabled/stopped, or the workspace closes its project while a transaction is open, Kirin discards the staged batch automatically.
- **Undo label:** Committed background transactions record `Action::ExtensionTransaction { extension, label }` with `Origin::Extension(id)`.

### 6. Status Bar Activity, Toasts, Panel Refresh, and Dialogs

Background services communicate with the user through four mechanisms that match Kirin's existing alert guidelines (`widgets/alerts/mod.rs`):

#### Generalized status bar activity (`notifications.wit`)

Kirin's status bar shows only ambient state (never errors). `app.hub.progress` is generalized from a single hardcoded extension command key to **per-extension (and per-task) activity slots**:

```wit
/// Ambient background status shown in Kirin's status bar.
interface notifications {
    /// Sets or updates an activity slot for this extension in the workspace's status bar.
    ///
    /// `total == 0` renders an indeterminate spinner/message; `total > 0` renders `done / total`.
    set: func(id: string, message: string, done: u64, total: u64);

    /// Clears a previously set activity slot.
    clear: func(id: string);
}
```

- All activity slots owned by a host are automatically cleared when the host stops or crashes.
- Clicking an extension's status bar activity lets the user inspect active extension tasks and stop the service.

#### Non-blocking toasts (`notifications.wit`)

```wit
/// Non-blocking transient notices shown in the workspace's toast area.
interface notifications {
    enum tone {
        info,
        warning,
        error,
    }

    /// Shows a self-hiding toast in the owning workspace window.
    ///
    toast: func(tone: tone, message: string);
}
```

- Available to both commands and background services.
- Maps directly to `App::toasts.show(window, tone, message)`.

#### Live panel invalidation (`panels.wit`)

`panels` gains a host import `invalidate(panel: string)` so a background service can ask Kirin to re-render an open panel of the same extension in that workspace when fresh background data arrives (for example, after a remote sync or debugger event).

#### Dialogs from background tasks

Modal `dialogs` remain callable from background tasks with three rules:

1. **Window targeting:** Modals open on the host's owning workspace window (or return `none` / cancelled if the window is closing).
2. **Serialization:** If another modal dialog is already open in that workspace, incoming background dialog requests are queued (or rejected with `busy` if the queue limit is reached).
3. **No modals inside a write transaction:** Calling any `dialogs` function while a `transactions::begin` batch is open fails with `error.invalid("cannot show dialog during an active transaction")` so a stalled modal never leaves a project edit transaction hanging indefinitely.

### 7. Workspace Project Control (`workspace.wit`)

Gated by `permission.manage-projects`:

```wit
/// Opening and creating projects in Kirin workspaces.
interface workspace {
    use common.{error};

    /// Information about the workspace's current project state.
    record project-state {
        /// Opaque session-local ID of this workspace.
        workspace-id: u64,
        open: bool,
        name: option<string>,
    }

    /// Outcome of opening or creating a project.
    record opened-project {
        /// True if opened in the calling workspace (welcome screen -> project);
        /// false if Kirin opened a new workspace window.
        same-workspace: bool,
        /// Opaque session-local ID of the workspace that opened the project.
        workspace-id: u64,
    }

    /// Returns whether a project is currently open in this workspace.
    state: func() -> project-state;

    /// Opens an existing `.kirin` project at `path`.
    ///
    /// If this workspace is on the welcome screen, opens the project in this workspace.
    /// If this workspace already has a project open, opens a new workspace window for it.
    open-project: async func(path: string) -> result<opened-project, error>;

    /// Creates a new project from the binary at `binary-path` (saving to `project-path` if given).
    ///
    /// Uses the same workspace placement rule as `open-project`.
    create-project: async func(
        binary-path: string,
        project-path: option<string>,
    ) -> result<opened-project, error>;
}
```

- **Welcome → active project:** When called from a welcome-screen workspace (no project open), the project opens directly in that workspace (`same-workspace: true`), keeping the calling service's connections (such as an MCP session) attached to the newly opened project.
- **Already-open workspace → new window:** When called from a workspace that already has a project open, Kirin opens a **new workspace window** (`same-workspace: false`) instead of replacing or closing the user's current project. Multi-window services (such as an MCP server) can correlate windows via the opaque `workspace-id` (for example, publishing each window's bound port under `storage(user)`) without requiring cross-workspace IPC in Kirin.

## Protocol & Limits

- Bumps `kirin_extension_protocol::PROTOCOL` to `10`.
- Adds `Request::StartService`, `Request::ServiceEvent`, `Request::StopService`, and `Request::SetNetworkPolicy`.
- Supports unsolicited host → Kirin `Call` frames with host-allocated call IDs.
- Limits: max 4 active status-bar activity slots per extension; max 1 open background transaction per host; 2-second graceful `stop()` timeout before host termination.

## Rollout Plan

1. **Enable-time grants (RFC 0005 / 0010 / 0015):** Move permission and capability approval to extension enable/install time; add `run-in-background` and `manage-projects` to `common.permission`.
2. **Per-workspace host manager (`kirin-analysis`, `kirin`):** Key resident hosts by `(WindowKey, extension_id)`, wire workspace close teardown, and generalize `app.hub.progress` to per-extension activity slots.
3. **WIT & protocol (`kirin-extension-api`, `kirin-extension-protocol`):** Add `service`, `transactions`, `notifications`, `workspace`, and `panels::invalidate`; bump `PROTOCOL` to `10`.
4. **Concurrent host (`kirin-extension-host`):** Move stdin dispatch to an async loop with `store.run_concurrent`, add live `SetNetworkPolicy`, and support multiplexed unsolicited host calls.
5. **Services & UI (`kirin-app`, `kirin`):** Implement background transaction staging/rollback, workspace event dispatch, `open-project` / `create-project` window routing, and service status/stop controls in the Extensions window and status bar.

## Open Questions (Deferred)

1. **Event coalescing:** For high-frequency events like `selection-changed` or `annotations-changed`, whether Kirin should coalesce/debounce bursts (e.g. delivering only the latest cursor address per 100ms) before sending `ServiceEvent` over IPC.
2. **Interactive toast actions:** Whether `notifications::notify` should later accept an optional action button (e.g. `"Show panel"` or a command ID) so background services can prompt the user non-intrusively before opening a modal dialog.
