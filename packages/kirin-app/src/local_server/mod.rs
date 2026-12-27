//! Local loopback server exposing Kirin's analysis and editing APIs over MCP and JSON-RPC.
//!
//! One server instance runs per Kirin process on `127.0.0.1` and serves both:
//! - `POST /mcp` (Streamable HTTP Model Context Protocol) for external CLI agents
//! - `POST /rpc` (stateless JSON-RPC 2.0) for local scripting clients
//!
//! Both endpoints dispatch through the same tool registry (`tools.rs`), which reuses
//! [`crate::extensions::Session`] so edits commit as atomic, undoable project transactions.

pub mod completions;
pub mod events;
pub mod http;
pub mod mcp;
pub mod prompts;
pub mod resources;
pub mod stdio;
pub mod tools;

pub use events::LogLevel;

use std::collections::HashMap;
use std::io;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use std::thread::{self, JoinHandle};
use std::time::Instant;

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
    pub program_id: String,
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
    pub program_id: String,
    pub name: String,
    pub architecture: String,
    pub address: u64,
    pub selection: Option<(u64, u64)>,
}

/// Snapshot of a single open program used to answer one tool call.
#[derive(Clone)]
pub struct ProgramSnapshot {
    pub program_id: String,
    pub program: Arc<Program>,
    pub references: Arc<Index>,
    pub knowledge: Arc<Knowledge>,
    pub source: Option<PathBuf>,
    pub pcode: Option<Arc<Pcode>>,
}

/// Result of navigating the UI cursor.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NavigateResult {
    pub program_id: String,
    pub address: u64,
}

/// Result of committing a staged knowledge [`Batch`] to a project.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommitResult {
    pub program_id: String,
    pub revision: u64,
    pub changes: usize,
}

/// Result of undoing or redoing one project transaction.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryResult {
    pub program_id: String,
    pub revision: u64,
    pub label: Option<String>,
}

/// Request to open an existing `.kirin` project file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenProjectRequest {
    pub path: PathBuf,
    pub new_window: bool,
}

/// Result of opening a `.kirin` project file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenProjectResult {
    pub path: String,
    pub already_open: bool,
    pub programs: Vec<ProgramSummary>,
}

/// One memory region specification for multi-region raw binary imports.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RawRegionSpec {
    pub name: String,
    pub address: u64,
    pub length: u64,
    pub offset: u64,
    pub initialized: Option<u64>,
    pub readable: bool,
    pub writable: bool,
    pub executable: bool,
    pub volatile: bool,
    /// Optional path to a secondary binary file to embed and map for this region.
    pub source_path: Option<PathBuf>,
}

/// Raw binary import parameters for files without an executable header.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RawImportSpec {
    /// Target ID (`processor:endian:size:variant:compiler`), e.g. `ARM:LE:32:Cortex:default`.
    pub target: String,
    /// Optional instruction set name for targets that support multiple ISAs (e.g. `Thumb`).
    pub isa: Option<String>,
    /// Load address for the file bytes (used when `regions` is omitted).
    pub base_address: u64,
    /// Optional initial entry point address for analysis.
    pub entry: Option<u64>,
    /// Optional explicit multi-region layout (Flash, SRAM, MMIO, overlays).
    pub regions: Option<Vec<RawRegionSpec>>,
}

/// Structured analysis note or warning attached to a program baseline.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnalysisNoteInfo {
    pub kind: String,
    pub message: String,
}

/// Atomic edit closure executed against the latest project knowledge and program baseline.
pub type KnowledgeEditFn = Box<
    dyn FnOnce(Arc<Knowledge>, Arc<Program>, Option<PathBuf>) -> Result<Knowledge, String> + Send,
>;

/// Patch for a program's [`kirin_core::analysis::AnalysisOptions`].
///
/// Omitted (`None`) fields preserve the program's current option (or defaults on initial import).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnalysisOptionsPatch {
    pub dwarf: Option<bool>,
    pub pdb: Option<bool>,
    /// `Some(None)` selects automatic lanes; `Some(Some(n))` selects `n` fixed lanes.
    pub lanes: Option<Option<usize>>,
    pub folder: Option<bool>,
    pub signatures: Option<Vec<PathBuf>>,
    /// `Some(None)` clears the raw entry point; `Some(Some(addr))` sets it.
    pub entry: Option<Option<u64>>,
    /// `Some(None)` removes the CMSIS-SVD file; `Some(Some(path))` loads and embeds it.
    pub svd_path: Option<Option<PathBuf>>,
}

/// Request to import a binary (executable, static archive, or raw program_id) into a new or open project.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportBinaryRequest {
    pub path: PathBuf,
    /// Optional image ID of an existing open project to add the binary into.
    pub into_project: Option<String>,
    /// Start background analysis immediately after loading.
    pub analyze: bool,
    /// Block until background analysis completes before returning.
    pub wait_for_analysis: bool,
    /// Optional `.kirin` file path to save the project immediately after import.
    pub save_as: Option<PathBuf>,
    /// Optional member names when importing a static archive (`.a` / `.lib`).
    pub members: Option<Vec<String>>,
    /// Optional raw-image specification when importing a headerless binary.
    pub raw: Option<RawImportSpec>,
    /// Optional analysis options override (DWARF, PDB, lanes, signatures, SVD, entry).
    pub analysis_options: Option<AnalysisOptionsPatch>,
}

/// Request to apply updated analysis options or re-run analysis on an open program.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnalyzeProgramRequest {
    pub options: Option<AnalysisOptionsPatch>,
    /// When `true`, forces full reanalysis even if only SVD/signatures/lanes changed.
    pub reanalyze: bool,
    pub wait: bool,
}

/// Readable summary of a program's currently configured analysis options.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnalysisOptionsSummary {
    pub dwarf: bool,
    pub pdb: bool,
    pub lanes: String,
    pub folder: bool,
    pub signatures: Vec<String>,
    pub entry: Option<String>,
    pub svd: Option<String>,
}

/// Result of importing one or more programs from a binary file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportBinaryResult {
    pub programs: Vec<ProgramSummary>,
    pub project_file: Option<String>,
    pub analysis_started: bool,
    pub analysis_completed: bool,
    pub analysis_error: Option<String>,
}

/// Result of saving an open project.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SaveProjectResult {
    pub program_id: String,
    pub path: String,
    pub title: String,
    pub revision: u64,
}

/// Result of closing an open project.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CloseProjectResult {
    pub program_id: String,
    pub title: String,
    pub closed: bool,
    pub discarded_changes: bool,
}

/// Current background analysis state for an open program.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnalysisStatusResult {
    pub program_id: String,
    pub running: bool,
    pub failed: Option<String>,
    pub functions_count: usize,
    pub peripherals_count: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub options: Option<AnalysisOptionsSummary>,
}

/// Bridge between the headless local server and the host application (desktop UI or tests).
pub trait HostBridge: Send + Sync + 'static {
    /// Lists all currently open programs across all windows.
    fn list_programs(&self) -> Vec<ProgramSummary>;

    /// Returns the currently focused program view's cursor and selection, if any.
    fn active_context(&self) -> Option<ActiveContext>;

    /// Returns a consistent snapshot of `program_id`, or of the active program when `program_id` is `None`.
    fn snapshot(&self, program_id: Option<&str>) -> Result<ProgramSnapshot, String>;

    /// Moves the UI cursor to `address` in `program_id` (or the active program when `None`).
    fn navigate(&self, program_id: Option<&str>, address: u64) -> Result<NavigateResult, String>;

    /// Commits `batch` atomically onto the latest knowledge of `program_id`.
    fn commit_batch(&self, program_id: &str, batch: Batch) -> Result<CommitResult, String>;

    /// Undoes the most recent knowledge transaction for `program_id`.
    fn undo(&self, _program_id: &str) -> Result<HistoryResult, String> {
        Err("undo is not supported by this host".into())
    }

    /// Redoes the most recently undone knowledge transaction for `program_id`.
    fn redo(&self, _program_id: &str) -> Result<HistoryResult, String> {
        Err("redo is not supported by this host".into())
    }

    /// Opens an existing `.kirin` project file.
    fn open_project(&self, _request: OpenProjectRequest) -> Result<OpenProjectResult, String> {
        Err("open_project is not supported by this host".into())
    }

    /// Imports a binary into a new project or into an existing open project.
    fn import_binary(&self, _request: ImportBinaryRequest) -> Result<ImportBinaryResult, String> {
        Err("import_binary is not supported by this host".into())
    }

    /// Saves the project containing `program_id` to its current file or to `path` (Save As).
    fn save_project(
        &self,
        _program_id: &str,
        _path: Option<PathBuf>,
    ) -> Result<SaveProjectResult, String> {
        Err("save_project is not supported by this host".into())
    }

    /// Closes the project containing `program_id`.
    fn close_project(&self, _program_id: &str, _force: bool) -> Result<CloseProjectResult, String> {
        Err("close_project is not supported by this host".into())
    }

    /// Applies updated analysis options (e.g. SVD or signatures) or re-runs analysis on `program_id`.
    fn analyze_program(
        &self,
        _program_id: &str,
        _request: AnalyzeProgramRequest,
    ) -> Result<AnalysisStatusResult, String> {
        Err("analyze_program is not supported by this host".into())
    }

    /// Commits a custom [`Knowledge`] mutation atomically against the latest project state.
    fn edit_knowledge(&self, _program_id: &str, _edit: KnowledgeEditFn) -> Result<u64, String> {
        Err("edit_knowledge is not supported by this host".into())
    }

    /// Cancels any in-flight background analysis for `program_id`. Returns `true` if a run was cancelled.
    fn cancel_analysis(&self, _program_id: &str) -> Result<bool, String> {
        Err("cancel_analysis is not supported by this host".into())
    }

    /// Returns analysis notes, warnings, and refusals recorded for `program_id`.
    fn analysis_notes(&self, _program_id: &str) -> Result<Vec<AnalysisNoteInfo>, String> {
        Ok(Vec::new())
    }

    /// Returns the background analysis status of `program_id`.
    fn analysis_status(&self, program_id: &str) -> Result<AnalysisStatusResult, String> {
        let snap = self.snapshot(Some(program_id))?;
        Ok(AnalysisStatusResult {
            program_id: snap.program_id,
            running: false,
            failed: None,
            functions_count: snap.program.functions.len(),
            peripherals_count: snap.program.peripheral_registers.len(),
            mode: None,
            options: snap
                .program
                .analysis
                .as_ref()
                .map(summarize_analysis_options),
        })
    }

    /// Lifts raw SLEIGH P-code for the requested instruction addresses in `program_id` if available.
    fn lift_pcode(&self, program_id: &str, addresses: &[u64]) -> Result<Arc<Pcode>, String> {
        let snapshot = self.snapshot(Some(program_id))?;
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
        let mut merged = snapshot.pcode.map(|p| (*p).clone()).unwrap_or_default();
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
    /// Optional path to persist the Bearer token across restarts (e.g. `server.token`).
    /// When `None`, a fresh ephemeral token is generated for this server instance.
    pub token_path: Option<PathBuf>,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            port: crate::preferences::DEFAULT_SERVER_PORT,
            read_only: true,
            discovery_path: Some(default_discovery_path()),
            token_path: Some(default_token_path()),
        }
    }
}

/// Default location of the server discovery file used by local tools and future scripting clients.
pub fn default_discovery_path() -> PathBuf {
    kirin_analysis::paths::data().join("server.json")
}

/// Default location of the persisted Bearer token file (stored with mode `0600` on Unix).
pub fn default_token_path() -> PathBuf {
    kirin_analysis::paths::data().join("server.token")
}

/// Reads a running server's discovery file (`server.json`).
pub fn read_discovery_file(path: &Path) -> io::Result<ServerInfo> {
    let bytes = std::fs::read(path)?;
    serde_json::from_slice(&bytes).map_err(|err| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("parse discovery info: {err}"),
        )
    })
}

/// Loads the persisted Bearer token from `path`, creating and saving a new one if absent or empty.
pub fn load_or_create_token(path: &Path) -> io::Result<String> {
    if let Ok(contents) = std::fs::read_to_string(path) {
        let trimmed = contents.trim();
        if !trimmed.is_empty() {
            return Ok(trimmed.to_owned());
        }
    }
    regenerate_persisted_token(path)
}

/// Generates a fresh 256-bit Bearer token and persists it to `path` with owner-only permissions.
pub fn regenerate_persisted_token(path: &Path) -> io::Result<String> {
    let token = generate_token()?;
    write_secret_file(
        path,
        format!(
            "{token}
"
        )
        .as_bytes(),
    )?;
    Ok(token)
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

/// Snapshot of one connected MCP or RPC client session.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClientSessionInfo {
    pub id: String,
    pub client_name: String,
    pub client_version: Option<String>,
    pub transport: String,
    pub request_count: u64,
    pub active_tool: Option<String>,
    pub idle_secs: u64,
}

struct TrackedSession {
    id: String,
    client_name: String,
    client_version: Option<String>,
    transport: String,
    request_count: u64,
    active_tool: Option<String>,
    active_sse: usize,
    last_seen: Instant,
    close_tx: watch::Sender<bool>,
}

impl ServerInfo {
    /// Returns a ready-to-paste HTTP MCP client configuration snippet for this server.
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

/// Returns a ready-to-paste MCP client configuration snippet using the `kirin mcp` stdio bridge.
pub fn mcp_stdio_config_json() -> String {
    let payload = serde_json::json!({
        "mcpServers": {
            "kirin": {
                "command": "kirin",
                "args": ["mcp"]
            }
        }
    });
    serde_json::to_string_pretty(&payload).unwrap_or_default()
}

const SESSION_IDLE_PRUNE_SECS: u64 = 15 * 60;
pub(crate) const DEFAULT_MCP_SESSION_ID: &str = "mcp-default";

/// Shared runtime state accessed by HTTP tasks.
pub(crate) struct ServerState {
    pub bridge: Arc<dyn HostBridge>,
    pub token: RwLock<String>,
    pub port: u16,
    pub read_only: AtomicBool,
    pub events: events::EventHub,
    sessions: RwLock<HashMap<String, TrackedSession>>,
    session_rev: AtomicU64,
}

impl ServerState {
    pub fn is_read_only(&self) -> bool {
        self.read_only.load(Ordering::Acquire)
    }

    pub fn token(&self) -> String {
        self.token.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn register_mcp_session(
        &self,
        existing_id: Option<&str>,
        client_name: String,
        client_version: Option<String>,
    ) -> String {
        let id = existing_id
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(generate_session_id);
        let now = Instant::now();
        let mut map = self.sessions.write().unwrap_or_else(|e| e.into_inner());
        if id != DEFAULT_MCP_SESSION_ID {
            map.remove(DEFAULT_MCP_SESSION_ID);
        }
        map.entry(id.clone())
            .and_modify(|s| {
                if !client_name.is_empty() {
                    s.client_name = client_name.clone();
                }
                if client_version.is_some() {
                    s.client_version = client_version.clone();
                }
                s.last_seen = now;
            })
            .or_insert_with(|| {
                let (close_tx, _) = watch::channel(false);
                TrackedSession {
                    id: id.clone(),
                    client_name: if client_name.is_empty() {
                        "MCP client".to_owned()
                    } else {
                        client_name
                    },
                    client_version,
                    transport: "mcp".to_owned(),
                    request_count: 0,
                    active_tool: None,
                    active_sse: 0,
                    last_seen: now,
                    close_tx,
                }
            });
        self.session_rev.fetch_add(1, Ordering::Release);
        id
    }

    pub fn most_recent_mcp_session_id(&self) -> Option<String> {
        let now = Instant::now();
        let map = self.sessions.read().unwrap_or_else(|e| e.into_inner());
        map.values()
            .filter(|s| {
                s.transport == "mcp"
                    && s.id != DEFAULT_MCP_SESSION_ID
                    && (s.active_tool.is_some()
                        || s.active_sse > 0
                        || now.saturating_duration_since(s.last_seen).as_secs()
                            < SESSION_IDLE_PRUNE_SECS)
            })
            .max_by_key(|s| s.last_seen)
            .map(|s| s.id.clone())
    }

    /// Marks an existing session as executing a request; returns `false` if the session is unknown
    /// or has already been terminated.
    pub fn try_begin_existing_session(&self, id: &str, tool: Option<String>) -> bool {
        let now = Instant::now();
        let mut map = self.sessions.write().unwrap_or_else(|e| e.into_inner());
        let Some(entry) = map.get_mut(id) else {
            return false;
        };
        entry.request_count = entry.request_count.saturating_add(1);
        entry.active_tool = tool;
        entry.last_seen = now;
        self.session_rev.fetch_add(1, Ordering::Release);
        true
    }

    pub fn begin_session_request(
        &self,
        id: &str,
        transport: &str,
        fallback_name: &str,
        tool: Option<String>,
    ) {
        let now = Instant::now();
        let mut map = self.sessions.write().unwrap_or_else(|e| e.into_inner());
        let entry = map.entry(id.to_owned()).or_insert_with(|| {
            let (close_tx, _) = watch::channel(false);
            TrackedSession {
                id: id.to_owned(),
                client_name: fallback_name.to_owned(),
                client_version: None,
                transport: transport.to_owned(),
                request_count: 0,
                active_tool: None,
                active_sse: 0,
                last_seen: now,
                close_tx,
            }
        });
        entry.request_count = entry.request_count.saturating_add(1);
        entry.active_tool = tool;
        entry.last_seen = now;
        self.session_rev.fetch_add(1, Ordering::Release);
    }

    pub fn finish_session_request(&self, id: &str) {
        let mut map = self.sessions.write().unwrap_or_else(|e| e.into_inner());
        if let Some(entry) = map.get_mut(id) {
            entry.active_tool = None;
            entry.last_seen = Instant::now();
            self.session_rev.fetch_add(1, Ordering::Release);
        }
    }

    /// Attaches a live SSE stream to an existing session, returning a receiver that signals `true`
    /// when the session is terminated. Returns `None` if `id` is unknown or already closed.
    pub fn attach_sse(&self, id: &str) -> Option<watch::Receiver<bool>> {
        let mut map = self.sessions.write().unwrap_or_else(|e| e.into_inner());
        let entry = map.get_mut(id)?;
        entry.active_sse = entry.active_sse.saturating_add(1);
        entry.last_seen = Instant::now();
        let rx = entry.close_tx.subscribe();
        self.session_rev.fetch_add(1, Ordering::Release);
        Some(rx)
    }

    /// Detaches a closed SSE stream from `id`.
    pub fn detach_sse(&self, id: &str) {
        let mut map = self.sessions.write().unwrap_or_else(|e| e.into_inner());
        if let Some(entry) = map.get_mut(id) {
            entry.active_sse = entry.active_sse.saturating_sub(1);
            entry.last_seen = Instant::now();
            self.session_rev.fetch_add(1, Ordering::Release);
        }
    }

    /// Terminates a single session, closing any attached SSE streams and clearing its event state.
    /// Returns `true` if the session existed.
    pub fn remove_session(&self, id: &str) -> bool {
        let removed = {
            let mut map = self.sessions.write().unwrap_or_else(|e| e.into_inner());
            let entry = map.remove(id);
            if entry.is_some() {
                self.session_rev.fetch_add(1, Ordering::Release);
            }
            entry
        };
        if let Some(session) = removed {
            let _ = session.close_tx.send(true);
            self.events.remove_session(id);
            true
        } else {
            false
        }
    }

    /// Terminates every session belonging to the same client identity as `id`, closing all
    /// attached SSE streams immediately.
    pub fn remove_client_group(&self, id: &str) {
        let removed: Vec<TrackedSession> = {
            let mut map = self.sessions.write().unwrap_or_else(|e| e.into_inner());
            let Some(target) = map.get(id) else {
                return;
            };
            let key = (
                target.transport.clone(),
                target.client_name.clone(),
                target.client_version.clone(),
            );
            let ids: Vec<String> = map
                .iter()
                .filter(|(_, s)| {
                    s.transport == key.0 && s.client_name == key.1 && s.client_version == key.2
                })
                .map(|(sid, _)| sid.clone())
                .collect();
            let mut entries = Vec::with_capacity(ids.len());
            for sid in ids {
                if let Some(entry) = map.remove(&sid) {
                    entries.push(entry);
                }
            }
            if !entries.is_empty() {
                self.session_rev.fetch_add(1, Ordering::Release);
            }
            entries
        };
        for session in removed {
            let _ = session.close_tx.send(true);
            self.events.remove_session(&session.id);
        }
    }

    /// Terminates every tracked session and closes all attached SSE streams (used on server stop).
    pub fn close_all_sessions(&self) {
        let removed: Vec<TrackedSession> = {
            let mut map = self.sessions.write().unwrap_or_else(|e| e.into_inner());
            if map.is_empty() {
                return;
            }
            self.session_rev.fetch_add(1, Ordering::Release);
            map.drain().map(|(_, s)| s).collect()
        };
        for session in removed {
            let _ = session.close_tx.send(true);
            self.events.remove_session(&session.id);
        }
    }

    pub fn session_revision(&self) -> u64 {
        self.session_rev.load(Ordering::Acquire)
    }

    pub fn sessions_snapshot(&self) -> Vec<ClientSessionInfo> {
        let now = Instant::now();
        let mut expired = Vec::new();
        let mut map = self.sessions.write().unwrap_or_else(|e| e.into_inner());
        let expired_ids: Vec<String> = map
            .iter()
            .filter(|(_, s)| {
                s.active_tool.is_none()
                    && s.active_sse == 0
                    && now.saturating_duration_since(s.last_seen).as_secs()
                        >= SESSION_IDLE_PRUNE_SECS
            })
            .map(|(sid, _)| sid.clone())
            .collect();
        for sid in expired_ids {
            if let Some(entry) = map.remove(&sid) {
                expired.push(entry);
            }
        }
        if !expired.is_empty() {
            self.session_rev.fetch_add(1, Ordering::Release);
        }

        // Coalesce multiple sessions belonging to the same client identity so the UI
        // shows one row per client while preserving per-session IDs internally.
        let mut grouped: HashMap<(&str, &str, Option<&str>), (Instant, ClientSessionInfo)> =
            HashMap::new();
        for s in map.values() {
            let key = (
                s.transport.as_str(),
                s.client_name.as_str(),
                s.client_version.as_deref(),
            );
            let idle_secs = now.saturating_duration_since(s.last_seen).as_secs();
            grouped
                .entry(key)
                .and_modify(|(best_seen, info)| {
                    info.request_count = info.request_count.saturating_add(s.request_count);
                    if s.last_seen > *best_seen {
                        *best_seen = s.last_seen;
                        info.id = s.id.clone();
                        info.idle_secs = idle_secs;
                    }
                    if let Some(ref tool) = s.active_tool
                        && (info.active_tool.is_none() || s.last_seen >= *best_seen)
                    {
                        info.active_tool = Some(tool.clone());
                    }
                })
                .or_insert_with(|| {
                    (
                        s.last_seen,
                        ClientSessionInfo {
                            id: s.id.clone(),
                            client_name: s.client_name.clone(),
                            client_version: s.client_version.clone(),
                            transport: s.transport.clone(),
                            request_count: s.request_count,
                            active_tool: s.active_tool.clone(),
                            idle_secs,
                        },
                    )
                });
        }

        let mut out: Vec<ClientSessionInfo> = grouped.into_values().map(|(_, info)| info).collect();
        drop(map);
        for session in expired {
            let _ = session.close_tx.send(true);
            self.events.remove_session(&session.id);
        }
        out.sort_by(|a, b| {
            b.active_tool
                .is_some()
                .cmp(&a.active_tool.is_some())
                .then_with(|| a.idle_secs.cmp(&b.idle_secs))
                .then_with(|| a.client_name.cmp(&b.client_name))
        });
        out
    }
}

/// Running local loopback server. Stops cleanly and removes its discovery file on [`Drop`].
pub struct ServerHandle {
    state: Arc<ServerState>,
    shutdown_tx: watch::Sender<bool>,
    addr: SocketAddr,
    discovery_path: Option<PathBuf>,
    token_path: Option<PathBuf>,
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

        let token = match config.token_path.as_deref() {
            Some(path) => load_or_create_token(path)?,
            None => generate_token()?,
        };
        let state = Arc::new(ServerState {
            bridge,
            token: RwLock::new(token),
            port: addr.port(),
            read_only: AtomicBool::new(config.read_only),
            events: events::EventHub::new(),
            sessions: RwLock::new(HashMap::new()),
            session_rev: AtomicU64::new(0),
        });
        let (shutdown_tx, shutdown_rx) = watch::channel(false);

        let mut handle = Self {
            state: Arc::clone(&state),
            shutdown_tx,
            addr,
            discovery_path: config.discovery_path.clone(),
            token_path: config.token_path.clone(),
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
                runtime.shutdown_timeout(std::time::Duration::from_secs(2));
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
            token: self.state.token(),
            read_only: self.state.is_read_only(),
        }
    }

    /// Updates the read-only gate live without restarting the listener or rotating the token.
    ///
    /// Broadcasts `notifications/tools/list_changed` to connected SSE clients when the mode flips.
    pub fn set_read_only(&self, read_only: bool) {
        let prev = self.state.read_only.swap(read_only, Ordering::AcqRel);
        if prev != read_only {
            self.state.events.notify_tools_list_changed();
        }
        self.refresh_discovery_file();
    }

    /// Notifies subscribed MCP clients that a resource URI has updated.
    pub fn notify_resource_updated(&self, uri: &str) {
        self.state.events.notify_resource_updated(uri);
    }

    /// Notifies connected MCP clients that the list of available resources changed.
    pub fn notify_resources_list_changed(&self) {
        self.state.events.notify_resources_list_changed();
    }

    /// Emits a structured MCP log notification to sessions whose log level permits `level`.
    pub fn emit_log(&self, level: LogLevel, logger: &str, data: serde_json::Value) {
        self.state.events.emit_log(level, logger, data);
    }

    /// Rotates the Bearer token live without restarting the listener, updating the persisted
    /// token file and discovery file when configured.
    /// Returns the currently tracked MCP and RPC client sessions.
    pub fn sessions(&self) -> Vec<ClientSessionInfo> {
        self.state.sessions_snapshot()
    }

    /// Monotonic counter incremented whenever client session state changes.
    pub fn session_revision(&self) -> u64 {
        self.state.session_revision()
    }

    /// Removes a tracked client (and any coalesced sessions for it) from the active list.
    pub fn disconnect_session(&self, id: &str) {
        self.state.remove_client_group(id);
    }

    pub fn regenerate_token(&self) -> io::Result<ServerInfo> {
        let token = match self.token_path.as_deref() {
            Some(path) => regenerate_persisted_token(path)?,
            None => generate_token()?,
        };
        *self.state.token.write().unwrap_or_else(|e| e.into_inner()) = token;
        self.refresh_discovery_file();
        Ok(self.info())
    }

    fn refresh_discovery_file(&self) {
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
    let bytes = serde_json::to_vec_pretty(info)
        .map_err(|err| io::Error::other(format!("serialize discovery info: {err}")))?;
    write_secret_file(path, &bytes)
}

fn write_secret_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut tmp = path.as_os_str().to_os_string();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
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
        file.write_all(bytes)?;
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

fn generate_session_id() -> String {
    let mut bytes = [0u8; 16];
    if getrandom::fill(&mut bytes).is_ok() {
        hex::encode(bytes)
    } else {
        format!(
            "sess-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        )
    }
}

/// Builds a JSON-friendly summary of [`kirin_core::analysis::AnalysisOptions`].
pub fn summarize_analysis_options(
    opts: &kirin_core::analysis::AnalysisOptions,
) -> AnalysisOptionsSummary {
    let lanes = match opts.lanes {
        kirin_core::analysis::Lanes::Automatic => "automatic".to_owned(),
        kirin_core::analysis::Lanes::Fixed(n) => n.to_string(),
    };
    let svd = opts
        .svd
        .as_deref()
        .map(|id| crate::project::registered_name(id).unwrap_or_else(|| id.to_owned()));
    AnalysisOptionsSummary {
        dwarf: opts.dwarf,
        pdb: opts.pdb,
        lanes,
        folder: opts.folder,
        signatures: opts
            .signatures
            .iter()
            .map(|p| p.display().to_string())
            .collect(),
        entry: opts.entry.map(|a| format!("0x{a:x}")),
        svd,
    }
}
