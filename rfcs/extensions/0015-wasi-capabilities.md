# 0015: WASI 0.3 Scoped Network and Filesystem Capabilities

**Status:** Implemented

**Depends on:** 0001, 0005, 0010, 0012

## Summary

Migrates `kirin-extension-host` to **WASI 0.3 (`wasm32-wasip3`) exclusively** and exposes **scoped, permission-gated** **HTTP** (`wasi:http/client@0.3.0`), **raw sockets** (`wasi:sockets@0.3.0`), and **filesystem** (`wasi:filesystem@0.3.0`) capabilities directly inside `kirin-extension-host`:

- **Clear separation between Preferences and Permissions:**
  - **Preferences** (`preferences.wit`, extending RFC 0012) own user-configured values via two new capability-typed preference kinds: `directory` (native folder picker, mounted at `/kirin/<key>`) and `url` (validated HTTP(S) URL whose authority is added to the extension's HTTP allowlist).
  - **`manifest.capabilities`** declares fixed network requirements (`http-hosts` and `socket-endpoints`).
  - **The permission prompt** is strictly a read-only review of the extension's fixed and configured capabilities — never a second settings form.
- **Strictly scoped (no unrestricted full-access tier):** Every HTTP host, raw TCP/UDP endpoint, and mounted directory is explicitly scoped and user-approved rather than adding unrestricted file or network variants to `common.permission`.
- **Host-executed networking:** HTTP and raw socket traffic runs directly in `kirin-extension-host` via `wasmtime-wasi` (`p3`) and `wasmtime-wasi-http` (`p3`) — never piped over Kirin's IPC wire protocol.

Zero network or filesystem access is ever granted during `manifest()` discovery.

## Motivation

Many high-value reverse-engineering extensions need external I/O beyond Kirin's project API and one-off 16 MiB file pickers (`dialogs::open-file` / `save-file`):

- **LLM / AI assistants, symbol servers, webhooks, & threat-intel lookups** need outbound HTTPS (including streaming responses) to both fixed APIs (`api.openai.com`) and user-configured endpoints (`https://my-server.internal:8443/hook`, `http://localhost:11434`).
- **Live debugger & emulator bridges** (GDB RSP, LLDB, QEMU, OpenOCD, J-Link, ADB, Frida), **custom signature servers** (Lumina), **SMT/analysis daemons** (angr/Z3), and **IoT/firmware protocol fuzzers** need raw TCP/UDP sockets.
- **Symbol/header/signature importers, YARA rule runners, and bulk exporters** need streaming filesystem access to user-chosen directories using standard `std::fs` without hitting dialog size caps.

Keeping all network and filesystem access strictly scoped eliminates whole classes of risk (arbitrary exfiltration, accidental modification of unrelated user files, cross-platform root-mount edge cases). Modeling user-chosen folders and destination URLs as **Preferences** keeps `manifest()` 100% static and cacheable while giving users native folder pickers and validated URL inputs in one place.

Standardizing on **WASI 0.3 (`wasm32-wasip3`)** while Kirin's extension API (`0.1.0`) is still pre-release avoids maintaining dual `p2`/`p3` host adapters and gives extensions native Component Model `async`, `stream<T>`, and `future<T>` out of the box (Tier 2 in Rust 1.100+, supported in Wasmtime 48).

*(Note: `wasmtime-wasi`'s `p3` module is still evolving in Wasmtime 48; because Kirin's extension API is itself pre-1.0, adopting `p3` now and tracking Wasmtime's LTS upgrades keeps the host architecture clean without legacy `p2` shims.)*

## Design

### 1. Capability-Typed Preferences (`preferences.wit`)

Extending RFC 0012, `preference-kind` gains two capability-backed variants so users configure folders and custom HTTP destinations on the extension's **Preferences** page:

```wit
enum fs-access {
    read,
    read-write,
}

record directory-preference {
    /// Requested access level for the chosen folder.
    access: fs-access,
    /// Optional suggested default path (supports leading `~/`).
    default: option<string>,
}

record url-preference {
    /// Optional default HTTP(S) URL (e.g. "http://localhost:11434").
    default: option<string>,
}

variant preference-kind {
    toggle(bool),
    number(number-preference),
    decimal(decimal-preference),
    text(string),
    choice(choice-preference),
    /// Native OS folder picker. When configured, mounted inside the guest at `/kirin/<key>`.
    directory(directory-preference),
    /// Validated HTTP(S) URL. When configured, its authority (`host[:port]`) is authorized
    /// for outbound `wasi:http` requests.
    url(url-preference),
}

variant preference-value {
    toggle(bool),
    number(s64),
    decimal(f64),
    text(string),
    choice(string),
    /// Virtual guest mount path (`/kirin/<key>`) if a host folder is configured, else `none`.
    directory(option<string>),
    /// Full configured URL if set, else `none`.
    url(option<string>),
}
```

- **No host-path leakage:** `preferences::get` for a `directory` preference returns `some("/kirin/<key>")` when a folder is bound (and `none` when unset), keeping host paths private and portable across OSes.
- **Static manifest preserved:** Kirin computes the effective `FilesystemPolicy` and `NetworkPolicy` directly in Rust from `manifest.capabilities` plus the extension's saved `directory` and `url` preferences — zero extra Wasmtime calls.

### 2. Fixed Network Capabilities (`extension.wit`)

Fixed network requirements that are not user-configured live in `capabilities` on `extension-manifest` (rather than adding broad network flags to `common.permission`):

```wit
enum socket-protocol {
    tcp,
    udp,
    any,
}

/// Raw TCP/UDP endpoint requested by an extension.
record socket-endpoint {
    /// Hostname or IP literal (e.g. "127.0.0.1", "localhost", "192.168.1.50").
    host: string,
    /// Specific port, or `none` for any port on `host` (e.g. user-configured port preference).
    port: option<u16>,
    /// Allowed transport protocol.
    protocol: socket-protocol,
    /// Whether the extension may also bind/listen on this endpoint.
    allow-bind: bool,
}

/// Fixed WASI 0.3 network capabilities requested by an extension (RFC 0015).
record capabilities {
    /// Fixed allowed HTTP(S) hosts (`host` or `host:port`, optional leading `*.` wildcard).
    http-hosts: list<string>,
    /// Fixed allowed raw TCP/UDP endpoints.
    socket-endpoints: list<socket-endpoint>,
}
```

`extension-manifest` gains `capabilities: capabilities` (defaulting to empty lists when unused).

`world kirin` does **not** hardcode `wasi:*` imports; extensions compiled for `wasm32-wasip3` import the standard `wasi:cli@0.3.0`, `wasi:clocks@0.3.0`, `wasi:random@0.3.0`, `wasi:filesystem@0.3.0`, `wasi:sockets@0.3.0`, and `wasi:http@0.3.0` interfaces emitted by their toolchain, and `kirin-extension-host` links them via `wasmtime-wasi` (`p3`) and `wasmtime-wasi-http` (`p3`).

### 3. Host-Side Network Execution (`kirin-extension-host`)

Network I/O executes directly inside `kirin-extension-host` — never proxied over Kirin's IPC wire protocol.

#### Wasmtime 48 P3 + Async runtime in `kirin-extension-host`

`kirin-extension-host` enables `wasmtime`'s `async` and `component-model-async` features, switches `wasmtime-wasi` from `features = ["p2"]` to `features = ["p3"]` (`wasmtime_wasi::p3::add_to_linker`), adds `wasmtime-wasi-http = { version = "48", features = ["p3"] }`, and runs its stdin/stdout IPC loop on a lightweight single-threaded Tokio runtime (`current_thread`, `net`, `time`, `rt`). Existing Kirin interface host calls remain synchronous over the framed IPC pipe while WASI 0.3 HTTP, sockets, and filesystem run natively async inside the store.

#### Dynamic per-run `NetworkPolicy`

Because `kirin-extension-host` is lazy-resident across runs, network permissions are **not** baked in at process startup. Every execution `Request` (`Run`, `OpenPanel`, `PanelEvent`, `PanelRows`) carries an effective `NetworkPolicy` computed by `kirin-app` from `(manifest.capabilities ∪ configured url preferences) ∩ user_grants`:

```rust
pub enum NetworkPolicy {
    /// No network access (used during `manifest()` and when no network grants are active).
    DenyAll,
    /// Access limited to the explicitly granted HTTP hosts and raw socket endpoints.
    Scoped {
        http_hosts: Vec<String>,
        socket_endpoints: Vec<SocketEndpoint>,
    },
}
```

- During `Request::Manifest`, `State` installs `NetworkPolicy::DenyAll` and `running = false`.
- Before invoking a command or panel callback, `State` updates its `Arc<RwLock<NetworkPolicy>>` to the request's effective policy and resets it to `NetworkPolicy::DenyAll` when the call finishes. Revoking a network grant in Preferences takes effect immediately on the next run without restarting the host.

#### HTTP policy enforcement (`wasi:http/client@0.3.0`)

Every outgoing WASI 0.3 HTTP request passes through Kirin's `WasiHttpView` request hook:

1. **Active-run check:** Rejects immediately if `!state.running` or `NetworkPolicy::DenyAll`.
2. **Host & scheme check:** Under `NetworkPolicy::Scoped { http_hosts, .. }`:
   - The request authority must match an entry in `http_hosts` (exact `host[:port]` or `*.domain` wildcard).
   - Scheme must be `https`, except `http` is permitted for loopback (`localhost`, `127.0.0.1`, `[::1]`).
3. **Redirect & SSRF protection:** Automatic redirect following is disabled (guests receive the `3xx` response and any follow-up request re-enters the host gate). Resolved IPs are checked against private/link-local/cloud-metadata ranges (`127.0.0.0/8`, `10.0.0.0/8`, `172.16.0.0/12`, `192.168.0.0/16`, `169.254.0.0/16`, `::1`, `fc00::/7`, `fe80::/10`) and rejected unless that loopback/private host was explicitly granted in `http_hosts`.
4. **Limits & cancellation:** Enforces connect/response timeouts (default 30s connect, 120s total) and drops in-flight requests immediately if Kirin cancels the run.

#### Raw socket policy enforcement (`wasi:sockets@0.3.0`)

`WasiCtxBuilder` enables TCP/UDP/DNS at the Wasmtime capability layer, but **every** socket operation is gated by `socket_addr_check`:

- If `!state.running` or `NetworkPolicy::DenyAll`, returns `false`.
- Under `NetworkPolicy::Scoped { socket_endpoints, .. }`, matches `(addr, use_kind)` (`TcpConnect`, `TcpBind`, `UdpConnect`, `UdpBind`, `UdpOutgoingDatagram`) against `socket_endpoints` (resolving hostnames in `socket_endpoints` at run start and enforcing `protocol` and `allow_bind`).
- `allow_ip_name_lookup` is enabled only when `socket_endpoints` is non-empty.

Denied HTTP or socket calls return standard WASI errors (`ErrorCode::HttpRequestDenied` / `ErrorCode::AccessDenied`) rather than trapping, so extensions can degrade gracefully just like Kirin's `error.denied`.

### 4. Host-Side Filesystem Execution (`wasi:filesystem@0.3.0`)

WASI preopens (`WasiCtxBuilder::preopened_dir`) are fixed when the store is created, and WASI guests cache preopen descriptors at startup. Filesystem grants are therefore passed in `Load`:

```rust
pub enum FilesystemPolicy {
    /// No preopens (used during `manifest()` and when no directory grants are active).
    None,
    /// Only explicitly granted `/kirin/<key>` directories from `directory` preferences.
    Scoped(Vec<GrantedDirectory>),
}

pub struct GrantedDirectory {
    pub key: String,
    pub host_path: PathBuf,
    pub access: FsAccess,
}
```

- **Discovery isolation:** `host.manifest(...)` always starts the host with `FilesystemPolicy::None`.
- **Scoped directories:** Each granted `directory` preference is preopened at `/kirin/<key>` with `DirPerms::READ` + `FilePerms::READ` (for `read`) or `DirPerms::all()` + `FilePerms::all()` (for `read-write`). Unset or unapproved directories are omitted, so accessing `/kirin/<key>` returns `ENOENT`.
- **Automatic host restart on policy change:** `kirin-analysis::extension::Host` stores the active `FilesystemPolicy` alongside each resident host process. If the user changes a `directory` preference or revokes a grant, `Host` detects the policy mismatch, stops the old resident process, and starts a fresh one with the updated `FilesystemPolicy`.
- **Coexistence with `dialogs`:** `dialogs::open-file` and `dialogs::save-file` remain unchanged for zero-permission one-off file selection.

### 5. Connection Lifetimes & Future Background Extensions

- **Request-driven persistent connections (in scope of RFC 0015):** Because `kirin-extension-host` is long-lived once started (0001 — it is not shut down on idle or when panels close), an extension can open a TCP socket (e.g. to GDB/QEMU/OpenOCD or a local database) and keep the connection alive in guest state across commands and panel interactions for the lifetime of the session.
- **Always-on background servers & push events (specified in RFC 0016):** Persistent local servers (such as MCP bridges) accepting requests while Kirin is idle, or debuggers pushing unsolicited events, are specified in RFC 0016 using a concurrent host loop (`store.run_concurrent`), live host-level `Request::SetNetworkPolicy` updates, unsolicited host → Kirin frames, and explicit transaction boundaries for background project edits.

### 6. Grant UX and Persistence

Permissions remain the unit of trust per extension ID (RFC 0005), persisted in `preferences.json` alongside existing grants (with filename and SHA-256 tracking):

- **Configuration in Preferences:** Users pick folders for `directory` preferences (native folder picker) and edit URLs for `url` preferences on the extension's Preferences page.
- **Review on first enable (RFC 0005):** When enabling an extension with unapproved permissions or capabilities (or when approving newly added/configured capabilities), the permission prompt is purely a **read-only review** of everything the extension will access:
  - Fixed HTTP hosts (`api.openai.com`) and configured `url` preference hosts (`my-server.internal:8443`)
  - Raw TCP/UDP endpoints (`127.0.0.1:*`, TCP connect & bind)
  - Configured `directory` preferences (`/Users/alice/symbols` — Read only)
- **Upgrade safety:** Adding a new HTTP host, socket endpoint, or directory preference, or upgrading a directory from `read` → `read-write`, always re-prompts the user before granting the new capability.
- **Revocation:** The Extensions window (RFC 0010) lets users review and revoke grants at any time.

### 7. Protocol & Limits

- Bumps `kirin_extension_protocol::PROTOCOL` to `9`.
- `Load` gains `filesystem: FilesystemPolicy`.
- `Request::{Run, OpenPanel, PanelEvent, PanelRows}` gain `network: NetworkPolicy`.
- `Manifest` gains `capabilities: Capabilities`; `PreferenceKind` and `PreferenceValue` gain `Directory` and `Url`.
- Validation caps on manifest declarations: max 64 fixed HTTP hosts, max 32 socket endpoints.

## Rollout Plan

1. **WIT & protocol (`kirin-extension-api`, `kirin-extension-protocol`):** Add `preference-kind::{directory, url}`, `capabilities` on `extension-manifest`, `FilesystemPolicy` on `Load`, `NetworkPolicy` on execution `Request`s, and bump `PROTOCOL` to `9`. Update extension build targets/docs from `wasm32-wasip2` to `wasm32-wasip3`.
2. **Host (`kirin-extension-host`):** Enable Wasmtime `async` + `component-model-async` and current-thread Tokio runtime, switch `wasmtime-wasi` to `p3` (`wasmtime_wasi::p3::add_to_linker`), integrate `wasmtime-wasi-http` (`p3`) with policy + SSRF/redirect guards, wire `socket_addr_check` for `wasi:sockets@0.3.0`, and apply `FilesystemPolicy` via `WasiCtxBuilder::preopened_dir`.
3. **Process manager (`kirin-analysis`):** Pass `FilesystemPolicy` on `Load` (always `FilesystemPolicy::None` for manifest discovery), track active `FilesystemPolicy` per resident host process, and restart the host when the effective filesystem policy changes.
4. **Grants & preferences (`kirin-app`):** Support `directory` and `url` preferences in `preferences.rs`, extend stored extension grants in `preferences.json`, and compute effective `NetworkPolicy` and `FilesystemPolicy` from `(manifest.capabilities ∪ configured preferences) ∩ grants`.
5. **Desktop UI & tests (`kirin`, `kirin-app`, `kirin-extension-host`):** Add folder-picker and URL rows to the extension Preferences page, update the read-only permission review prompt and Extensions window, and add integration tests covering WASI 0.3 HTTP allowlist/SSRF/redirect blocking, raw TCP/UDP loopback allowlist, scoped directory read/write isolation, and host restart on directory preference change.

## Open Questions

1. **Loopback HTTP without TLS:** Should `http://localhost:*` and `http://127.0.0.1:*` be allowed automatically when listed in `http-hosts` (convenient for Ollama/local tools), or require an explicit scheme prefix like `http://localhost:11434`?
2. **Implicit vs. reviewed approval of user-edited Preferences:** When the user explicitly picks a folder or types a URL on the extension's Preferences page themselves, should that count as granting access to that folder/host immediately, or should the permission prompt still ask them to confirm it on the next run? (Note: a manifest-supplied `default` path/URL would always require explicit confirmation in the prompt.)
3. **Per-extension sandboxed cache dir:** Should every extension automatically get a private, permission-free scratch/cache directory at `/kirin/cache` (useful for large ML weights or downloaded symbol packs that don't fit in `storage` KV)?
