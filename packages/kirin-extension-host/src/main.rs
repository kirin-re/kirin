//! Kirin's extension host: runs a WebAssembly extension in a long-lived resident process.
//!
//! Kirin starts one host process per active extension (see `kirin_extension_protocol`), so an
//! extension that crashes, loops, or is cancelled takes down only its own process. Extensions run
//! in Wasmtime with WASI 0.3 (`wasm32-wasip3`), where network and filesystem access are denied by
//! default and scoped exclusively to the grants supplied by Kirin. They reach the
//! program only through the calls that this process forwards to Kirin.
//!
//! - `component` compiles components, caches the compiled code, and finds their API version.
//! - `connection` carries framed envelopes to and from Kirin over the standard streams.
//! - `policy` enforces per-run network policies and load-time preopened directory policies.
//! - `worlds` binds each supported API version and runs its request loop.
//! - `interfaces` implements per-interface host adapters shared across worlds.

mod component;
mod connection;
mod interfaces;
mod policy;
mod worlds;

use kirin_extension_protocol::{Call, Failure, FilesystemPolicy, Message, Request, Return};
use policy::{KirinHttpHooks, PolicyHandle, apply_filesystem_policy};
use wasmtime::{
    StoreLimits, StoreLimitsBuilder,
    component::{Linker, ResourceTable},
};
use wasmtime_wasi::{WasiCtx, WasiCtxView, WasiView};
use wasmtime_wasi_http::{WasiHttpCtx, WasiHttpCtxView, WasiHttpView};

fn main() {
    // Write `Hello` immediately on startup before reading anything from stdin so Kirin can detect
    // a protocol version mismatch cleanly without risking a deserialization failure.
    connection::send_hello();

    let load = match connection::read_load() {
        Ok(Some(load)) => load,
        Ok(None) => return,
        Err(error) => {
            eprintln!("kirin-extension-host: cannot read load frame: {error}");
            std::process::exit(2);
        }
    };

    let engine = component::engine();
    let loaded = component::load(&engine, &load)
        .and_then(|component| Ok((component::api_version(&engine, &component)?, component)));

    let (version, component) = match loaded {
        Ok(pair) => pair,
        Err(failure) => {
            fail_first_request(failure);
            return;
        }
    };

    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            fail_first_request(Failure::Load(format!(
                "Cannot initialize extension host async runtime: {error}"
            )));
            return;
        }
    };

    let state = State::new(load.memory, &load.filesystem);
    match version.as_str() {
        "0.1.0" => runtime.block_on(worlds::v0_1_0::serve(&engine, &component, state)),
        other => fail_first_request(Failure::Unsupported(format!(
            "API version {other} is not one that this Kirin runs"
        ))),
    }
}

// Answers the first pending request with `failure` and exits.
fn fail_first_request(failure: Failure) {
    if let Ok(Some(envelope)) = connection::read_request()
        && !matches!(envelope.payload, Request::Shutdown)
    {
        connection::send_message(envelope.id, Message::Done(Err(failure)));
    }
}

/// Data of the store in which one extension instance runs.
pub(crate) struct State {
    wasi: WasiCtx,
    http: WasiHttpCtx,
    http_hooks: KirinHttpHooks,
    table: ResourceTable,
    limits: StoreLimits,

    /// Shared handle controlling per-request network policy enforcement.
    pub(crate) policy: PolicyHandle,

    /// Identifier of the request currently executing in this store.
    pub(crate) request_id: u64,

    /// If true, the extension is running a command, panel callback, or background service and
    /// calls into Kirin are enabled. While Kirin only reads the manifest, only `log` is available.
    pub(crate) running: bool,

    /// True while a background service (`Request::StartService`) is active in this host.
    pub(crate) service_active: bool,
}

impl State {
    fn new(memory: u64, filesystem: &FilesystemPolicy) -> Self {
        let policy = PolicyHandle::default();
        let socket_policy = policy.clone();

        let mut wasi = WasiCtx::builder();
        // The standard output of this process carries frames to Kirin, so whatever the extension
        // prints goes to standard error, which Kirin writes to its log.
        wasi.stdout(std::io::stderr())
            .inherit_stderr()
            .allow_tcp(true)
            .allow_udp(true)
            .allow_ip_name_lookup(true)
            .socket_addr_check(move |addr, use_kind| {
                let allowed = socket_policy.allows_socket(addr, use_kind);
                Box::pin(async move { allowed })
            });
        apply_filesystem_policy(&mut wasi, filesystem);

        let http_hooks = KirinHttpHooks::new(policy.clone());

        Self {
            wasi: wasi.build(),
            http: WasiHttpCtx::new(),
            http_hooks,
            table: ResourceTable::new(),
            limits: StoreLimitsBuilder::new()
                .memory_size(usize::try_from(memory).unwrap_or(usize::MAX))
                .build(),
            policy,
            request_id: 0,
            running: false,
            service_active: false,
        }
    }

    /// Adds WASI 0.3 (`cli`, `clocks`, `filesystem`, `random`, `sockets`, and `http`) to `linker`.
    pub(crate) fn add_wasi(linker: &mut Linker<Self>) -> Result<(), Failure> {
        wasmtime_wasi::p3::add_to_linker(linker).map_err(|e| Failure::Load(format!("{e:#}")))?;
        wasmtime_wasi_http::p3::add_to_linker(linker)
            .map_err(|e| Failure::Load(format!("{e:#}")))?;
        Ok(())
    }

    /// Forwards `call` to Kirin. Kirin has no program while it reads a manifest, so calls other
    /// than `log` trap then.
    pub(crate) fn call(&mut self, call: Call) -> wasmtime::Result<Return> {
        if !self.running {
            wasmtime::bail!("{call:?} is not available while Kirin reads the manifest");
        }
        connection::call(self.request_id, call)
            .map_err(|e| wasmtime::format_err!("Kirin stopped answering: {e}"))
    }
}

impl WasiView for State {
    fn ctx(&mut self) -> WasiCtxView<'_> {
        WasiCtxView {
            ctx: &mut self.wasi,
            table: &mut self.table,
        }
    }
}

impl WasiHttpView for State {
    fn http(&mut self) -> WasiHttpCtxView<'_> {
        WasiHttpCtxView {
            ctx: &mut self.http,
            table: &mut self.table,
            hooks: &mut self.http_hooks,
        }
    }
}
