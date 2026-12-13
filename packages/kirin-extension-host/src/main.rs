//! Kirin's extension host: runs one request on a WebAssembly extension and exits.
//!
//! Kirin starts this process for every request (see `kirin_extension_protocol`), so an extension
//! that crashes, loops, or is cancelled takes down only this process. Extensions run in Wasmtime
//! with no file system, network, or environment access. They reach the program only through the
//! calls that this process forwards to Kirin.
//!
//! - `component` compiles components, caches the compiled code, and finds their API version.
//! - `connection` carries frames to and from Kirin over the standard streams.
//! - `since_v0_1_0` binds API version 0.1.0 and converts its types to the protocol's.

mod component;
mod connection;
mod since_v0_1_0;

use kirin_extension_protocol::{Failure, Hello, Message, Outcome, Request};
use wasmtime::{
    StoreLimits, StoreLimitsBuilder,
    component::{Linker, ResourceTable},
};
use wasmtime_wasi::{WasiCtx, WasiCtxView, WasiView};

fn main() {
    let request = match connection::read_request() {
        Ok(request) => request,
        Err(error) => {
            eprintln!("kirin-extension-host: cannot read the request: {error}");
            std::process::exit(2);
        }
    };
    connection::send(&Hello::current());
    connection::send(&Message::Done(serve(request)));
}

fn serve(request: Request) -> Result<Outcome, Failure> {
    let load = match &request {
        Request::Manifest(load) | Request::Run { load, .. } => load.clone(),
    };
    let engine = component::engine();
    let component = component::load(&engine, &load)?;
    let state = State::new(load.memory);
    match component::api_version(&engine, &component)?.as_str() {
        "0.1.0" => since_v0_1_0::serve(&engine, &component, state, request),
        version => Err(Failure::Unsupported(format!(
            "API version {version} is not one that this Kirin runs"
        ))),
    }
}

/// Data of the store in which one extension instance runs.
struct State {
    wasi: WasiCtx,
    table: ResourceTable,
    limits: StoreLimits,

    /// If true, the extension is running a command, and calls into the program reach Kirin.
    /// While Kirin only reads the manifest, there is no program, and such calls trap.
    running: bool,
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
            running: false,
        }
    }

    // Adds WASI 0.2 to `linker`. Rust and other toolchains import parts of it even in an
    // extension that never touches a file, so the interfaces are linked with nothing granted.
    fn add_wasi(linker: &mut Linker<Self>) -> Result<(), Failure> {
        wasmtime_wasi::p2::add_to_linker_sync(linker).map_err(|e| Failure::Load(format!("{e:#}")))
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
