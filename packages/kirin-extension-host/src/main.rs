//! Kirin's extension host: runs a WebAssembly extension in a lazy-resident process.
//!
//! Kirin starts one host process per active extension (see `kirin_extension_protocol`), so an
//! extension that crashes, loops, or is cancelled takes down only its own process. Extensions run
//! in Wasmtime with no file system, network, or environment access. They reach the program only
//! through the calls that this process forwards to Kirin.
//!
//! - `component` compiles components, caches the compiled code, and finds their API version.
//! - `connection` carries framed envelopes to and from Kirin over the standard streams.
//! - `worlds` binds each supported API version and runs its request loop.
//! - `sections` implements per-section host adapters shared across worlds.

mod component;
mod connection;
mod sections;
mod worlds;

use kirin_extension_protocol::{Call, Failure, Message, Request, Return};
use wasmtime::{
    StoreLimits, StoreLimitsBuilder,
    component::{Linker, ResourceTable},
};
use wasmtime_wasi::{WasiCtx, WasiCtxView, WasiView};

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

    let state = State::new(load.memory);
    match version.as_str() {
        "0.1.0" => worlds::v0_1_0::serve(&engine, &component, state),
        other => fail_first_request(Failure::Unsupported(format!(
            "API version {other} is not one that this Kirin runs"
        ))),
    }
}

// Answers the first pending request with `failure` and exits.
fn fail_first_request(failure: Failure) {
    if let Ok(Some(envelope)) = connection::read_request() {
        if !matches!(envelope.payload, Request::Shutdown) {
            connection::send_message(envelope.id, Message::Done(Err(failure)));
        }
    }
}

/// Data of the store in which one extension instance runs.
pub(crate) struct State {
    wasi: WasiCtx,
    table: ResourceTable,
    limits: StoreLimits,

    /// Identifier of the request currently executing in this store.
    pub(crate) request_id: u64,

    /// If true, the extension is running a command and calls into the program reach Kirin.
    /// While Kirin only reads the manifest, only `log` is available and other calls trap.
    pub(crate) running: bool,
}

impl State {
    fn new(memory: u64) -> Self {
        let mut wasi = WasiCtx::builder();
        // The standard output of this process carries frames to Kirin, so whatever the extension
        // prints goes to standard error, which Kirin writes to its log.
        wasi.stdout(std::io::stderr())
            .inherit_stderr()
            .allow_tcp(false)
            .allow_udp(false)
            .allow_ip_name_lookup(false);
        Self {
            wasi: wasi.build(),
            table: ResourceTable::new(),
            limits: StoreLimitsBuilder::new()
                .memory_size(usize::try_from(memory).unwrap_or(usize::MAX))
                .build(),
            request_id: 0,
            running: false,
        }
    }

    // Adds WASI 0.2 to `linker`. Rust and other toolchains import parts of it even in an
    // extension that never touches a file, so the interfaces are linked with nothing granted.
    pub(crate) fn add_wasi(linker: &mut Linker<Self>) -> Result<(), Failure> {
        wasmtime_wasi::p2::add_to_linker_sync(linker).map_err(|e| Failure::Load(format!("{e:#}")))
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
