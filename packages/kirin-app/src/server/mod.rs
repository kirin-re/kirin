//! Local loopback server exposing Kirin's analysis and editing APIs over MCP and JSON-RPC.
//!
//! One server instance runs per Kirin process on `127.0.0.1` and serves both:
//! - `POST /mcp` (Streamable HTTP Model Context Protocol) for external CLI agents
//! - `POST /rpc` (stateless JSON-RPC 2.0) for local scripting clients
//!
//! Both endpoints dispatch through the same tool registry (`tools.rs`), which reuses
//! [`crate::extensions::Session`] so edits commit as atomic, undoable project transactions.

pub mod http;
pub mod mcp;
pub mod tools;

use std::io;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};

use kirin_core::program::Program;
use serde::{Deserialize, Serialize};
use tokio::sync::watch;

use crate::knowledge::{Batch, Knowledge};
use crate::pcode::Pcode;
use crate::references::Index;

/// Metadata for one currently open program in Kirin.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProgramSummary {
    /// Stable image identifier (SHA-256 hex digest).
    pub image: String,
    /// Display name of the program.
    pub name: String,
    /// Architecture string (e.g. `x86:LE:64:default`).
    pub architecture: String,
    /// Title of the project containing this program.
    pub project_title: String,
    /// Whether this program is in the currently focused workspace view.
    pub active: bool,
    /// Whether the containing project has unsaved edits.
    pub modified: bool,
}

/// Active workspace cursor and selection context.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActiveContext {
    pub image: String,
    pub name: String,
    pub architecture: String,
    pub address: u64,
    pub selection: Option<(u64, u64)>,
}

/// Snapshot of a single open program used to answer one tool call.
#[derive(Clone)]
pub struct ProgramSnapshot {
    pub image: String,
    pub program: Arc<Program>,
    pub references: Arc<Index>,
    pub knowledge: Arc<Knowledge>,
    pub source: Option<PathBuf>,
    pub pcode: Option<Arc<Pcode>>,
}

/// Result of navigating the UI cursor.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NavigateResult {
    pub image: String,
    pub address: u64,
}

/// Result of committing a staged knowledge [`Batch`] to a project.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommitResult {
    pub image: String,
    pub revision: u64,
    pub changes: usize,
}

/// Bridge between the headless local server and the host application (desktop UI or tests).
pub trait HostBridge: Send + Sync + 'static {
    /// Lists all currently open programs across all windows.
    fn list_programs(&self) -> Vec<ProgramSummary>;

    /// Returns the currently focused program view's cursor and selection, if any.
    fn active_context(&self) -> Option<ActiveContext>;

    /// Returns a consistent snapshot of `image`, or of the active program when `image` is `None`.
    fn snapshot(&self, image: Option<&str>) -> Result<ProgramSnapshot, String>;

    /// Moves the UI cursor to `address` in `image` (or the active program when `None`).
    fn navigate(&self, image: Option<&str>, address: u64) -> Result<NavigateResult, String>;

    /// Commits `batch` atomically onto the latest knowledge of `image`.
    fn commit_batch(&self, image: &str, batch: Batch) -> Result<CommitResult, String>;

    /// Lifts raw SLEIGH P-code for the requested instruction addresses in `image` if available.
    fn lift_pcode(&self, image: &str, addresses: &[u64]) -> Result<Arc<Pcode>, String> {
        let snapshot = self.snapshot(Some(image))?;
        let Some(source) = snapshot.source.as_deref() else {
            return Err("binary source path is unavailable for P-code lifting".into());
        };
        let mut ranges = Vec::new();
        for &addr in addresses {
            if let Ok(idx) = snapshot
                .program
                .instructions
                .binary_search_by_key(&addr, |i| i.address)
            {
                let insn = &snapshot.program.instructions[idx];
                let len = insn.bytes.len().max(1) as u64;
                ranges.push(insn.address..insn.address.saturating_add(len));
            }
        }
        if ranges.is_empty() {
            return Ok(snapshot.pcode.unwrap_or_default());
        }
        let lifted = crate::pcode::lift_ranges(source, &snapshot.program, &ranges)
            .map_err(|err| err.to_string())?;
        let mut merged = snapshot
            .pcode
            .map(|p| (*p).clone())
            .unwrap_or_default();
        merged.merge(lifted);
        Ok(Arc::new(merged))
    }
}

/// Configuration for starting a [`ServerHandle`].
#[derive(Clone, Debug)]
pub struct ServerConfig {
    /// Preferred port on `127.0.0.1` (`0` picks an ephemeral port; if the preferred port is in
    /// use, the server automatically falls back to an ephemeral port).
    pub port: u16,
    /// Initial read-only state. Can be toggled live via [`ServerHandle::set_read_only`].
    pub read_only: bool,
    /// Optional path to write the server discovery JSON file (e.g. `server.json`).
    pub discovery_path: Option<PathBuf>,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            port: crate::preferences::DEFAULT_SERVER_PORT,
            read_only: true,
            discovery_path: Some(default_discovery_path()),
        }
    }
}

/// Default location of the server discovery file used by local tools and future scripting clients.
pub fn default_discovery_path() -> PathBuf {
    kirin_analysis::paths::data().join("server.json")
}

/// Public connection details for a running server instance.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerInfo {
    pub pid: u32,
    pub port: u16,
    pub mcp_url: String,
    pub rpc_url: String,
    pub token: String,
    pub read_only: bool,
}

impl ServerInfo {
    /// Returns a ready-to-paste MCP client configuration snippet for this server.
    pub fn mcp_client_config_json(&self) -> String {
        let payload = serde_json::json!({
            "mcpServers": {
                "kirin": {
                    "type": "http",
                    "url": self.mcp_url,
                    "headers": {
                        "Authorization": format!("Bearer {}", self.token)
                    }
                }
            }
        });
        serde_json::to_string_pretty(&payload).unwrap_or_default()
    }
}

/// Shared runtime state accessed by HTTP tasks.
pub(crate) struct ServerState {
    pub bridge: Arc<dyn HostBridge>,
    pub token: String,
    pub port: u16,
    pub read_only: AtomicBool,
}

impl ServerState {
    pub fn is_read_only(&self) -> bool {
        self.read_only.load(Ordering::Acquire)
    }
}

/// Running local loopback server. Stops cleanly and removes its discovery file on [`Drop`].
pub struct ServerHandle {
    state: Arc<ServerState>,
    shutdown_tx: watch::Sender<bool>,
    addr: SocketAddr,
    discovery_path: Option<PathBuf>,
    runtime_thread: Option<JoinHandle<()>>,
}

impl ServerHandle {
    /// Starts the local server bound strictly to `127.0.0.1`.
    ///
    /// If `config.port` is non-zero and already occupied, automatically falls back to an ephemeral
    /// port (`127.0.0.1:0`).
    pub fn start(bridge: Arc<dyn HostBridge>, config: ServerConfig) -> io::Result<Self> {
        let std_listener = match std::net::TcpListener::bind(("127.0.0.1", config.port)) {
            Ok(listener) => listener,
            Err(err) if config.port != 0 && err.kind() == io::ErrorKind::AddrInUse => {
                log::warn!(
                    target: "kirin::server",
                    "Port {} is already in use; falling back to an ephemeral loopback port",
                    config.port
                );
                std::net::TcpListener::bind(("127.0.0.1", 0))?
            }
            Err(err) => return Err(err),
        };
        std_listener.set_nonblocking(true)?;
        let addr = std_listener.local_addr()?;

        let token = generate_token()?;
        let state = Arc::new(ServerState {
            bridge,
            token,
            port: addr.port(),
            read_only: AtomicBool::new(config.read_only),
        });
        let (shutdown_tx, shutdown_rx) = watch::channel(false);

        let mut handle = Self {
            state: Arc::clone(&state),
            shutdown_tx,
            addr,
            discovery_path: config.discovery_path.clone(),
            runtime_thread: None,
        };

        if let Some(path) = &config.discovery_path
            && let Err(err) = write_discovery_file(path, &handle.info())
        {
            log::warn!(
                target: "kirin::server",
                "Could not write server discovery file {}: {err}",
                path.display()
            );
        }

        let thread = thread::Builder::new()
            .name("kirin-server".into())
            .spawn(move || {
                let runtime = match tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                {
                    Ok(rt) => rt,
                    Err(err) => {
                        log::error!(
                            target: "kirin::server",
                            "Failed to build tokio runtime for local server: {err}"
                        );
                        return;
                    }
                };
                runtime.block_on(async move {
                    match tokio::net::TcpListener::from_std(std_listener) {
                        Ok(listener) => http::serve(listener, state, shutdown_rx).await,
                        Err(err) => {
                            log::error!(
                                target: "kirin::server",
                                "Failed to adopt TCP listener in tokio: {err}"
                            );
                        }
                    }
                });
            })?;
        handle.runtime_thread = Some(thread);
        Ok(handle)
    }

    /// Returns the bound loopback socket address.
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// Returns current connection info (URL, port, bearer token, read-only status).
    pub fn info(&self) -> ServerInfo {
        let port = self.addr.port();
        ServerInfo {
            pid: std::process::id(),
            port,
            mcp_url: format!("http://127.0.0.1:{port}/mcp"),
            rpc_url: format!("http://127.0.0.1:{port}/rpc"),
            token: self.state.token.clone(),
            read_only: self.state.is_read_only(),
        }
    }

    /// Updates the read-only gate live without restarting the listener or rotating the token.
    pub fn set_read_only(&self, read_only: bool) {
        self.state.read_only.store(read_only, Ordering::Release);
        if let Some(path) = &self.discovery_path
            && let Err(err) = write_discovery_file(path, &self.info())
        {
            log::warn!(
                target: "kirin::server",
                "Could not update server discovery file {}: {err}",
                path.display()
            );
        }
    }

    /// Stops the HTTP server and removes the discovery file.
    pub fn stop(&mut self) {
        let _ = self.shutdown_tx.send(true);
        if let Some(handle) = self.runtime_thread.take() {
            let _ = handle.join();
        }
        if let Some(path) = self.discovery_path.take() {
            let _ = std::fs::remove_file(path);
        }
    }
}

impl Drop for ServerHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

fn write_discovery_file(path: &Path, info: &ServerInfo) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let bytes = serde_json::to_vec_pretty(info)
        .map_err(|err| io::Error::other(format!("serialize discovery info: {err}")))?;
    let tmp = path.with_extension("json.tmp");
    {
        use std::io::Write;
        let mut opts = std::fs::OpenOptions::new();
        opts.create(true).write(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut file = opts.open(&tmp)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
    }
    std::fs::rename(tmp, path)?;
    Ok(())
}

/// Generates a 256-bit cryptographically random hex bearer token using the OS CSPRNG.
fn generate_token() -> io::Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes)
        .map_err(|err| io::Error::other(format!("OS randomness unavailable: {err}")))?;
    Ok(hex::encode(bytes))
}
