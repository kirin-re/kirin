//! Extensions: WebAssembly components that add commands to Kirin.
//!
//! The user installs an extension by putting its `.wasm` file in the extensions folder
//! (`kirin_analysis::extension::folder`). [`discover`] reads the manifest of each one in parallel
//! through the extension host (reusing cached manifests for unchanged components). [`run`] runs a
//! command on a program and commits what the command changed as one undo step.
//!
//! The extension runs in its lazy-resident host process. While it runs, a [`Session`] on the
//! calling thread answers its calls from the snapshots that the command started with. Reading the
//! program needs no permission. Every other call checks the intersection of the manifest's
//! declared permissions and the permissions that the user granted.
//!
//! `agents/docs/extensions.md` describes the whole design and the API.

mod annotations;
mod data;
mod decompiler;
pub mod dialogs;
mod functions;
mod instructions;
pub mod panels;
pub mod preferences;
mod program;
mod references;
mod session;
pub mod storage;
pub mod transactions;
mod types;
pub mod workspace;

pub use dialogs::{DialogAnswerer, DialogRequest, DialogResponse};
pub use kirin_analysis::{
    Cancellation,
    extension::{Host, Report, folder, sha256_hex},
};
pub use kirin_extension_protocol as protocol;
pub use kirin_extension_protocol::ui;
pub use kirin_extension_protocol::{
    Activation, AddressLink, AppliesTo, ButtonNode, ButtonStyle, CallError, Capabilities,
    CheckboxNode, ChoiceField, Command, ConfirmButton, DecompilerToken, DecompilerTokenKind,
    DialogFile, DialogForm, DirectoryPreference, EmptyStateNode, Field, FieldKind, FieldValue,
    FilesystemPolicy, FsAccess, GrantedDirectory, Invocation, InvocationSource, Level,
    MAX_TREE_DEPTH, MAX_TREE_NODES, Manifest, MenuItem, MenuPlace, NetworkPolicy, NodeKind,
    NotificationTone, NumberField, NumberInputNode, OpenedProject, Panel, PanelEvent,
    PanelPlacement, PanelScope, Permission, Preference, PreferenceKind, PreferenceValue,
    ProgressNode, ProjectState, Scope, SelectNode, ServiceConfig, ServiceEvent,
    ServiceEventPayload, SocketEndpoint, SocketProtocol, Subject, TableCell, TableColumn,
    TableNode, TableRow, TableSort, TextField, TextInputNode, TextNode, TextStyle, TreeItem,
    TreeNode, UrlPreference, ViewNode, ViewTree, WindowSize,
};
pub use panels::{
    PanelContext, PanelQueue, PanelRowsQuery, PanelWork, StagedPanelTree, close_panel_best_effort,
    close_panel_on_snapshot, open_panel_on_snapshot, panel_event_on_snapshot, panel_kind_id,
    panel_rows_on_snapshot, save_panel_on_snapshot, show_panel_command_id,
};
pub use preferences::{
    RequestedCapabilities, approve_grant, effective_policies, needs_approval,
    requested_capabilities,
};
pub use session::Session;
pub use storage::{StagedStorage, clear_user_storage, user_storage_bytes};
pub use transactions::TransactionCommitter;
pub use workspace::{WorkspaceHandler, WorkspaceRequest};

use crate::{
    knowledge::{Batch, Knowledge, action::Action},
    references::Index,
};
use kirin_analysis::extension::Error;
use kirin_core::program::Program;
use kirin_extension_protocol::Failure;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
};

/// Maximum number of concurrent manifest-discovery workers at startup.
const DISCOVERY_WORKERS: usize = 4;

/// Extension that loaded, with its manifest and component SHA-256 hash.
#[derive(Clone, Debug)]
pub struct Extension {
    /// Path of the component.
    pub path: PathBuf,
    /// Lowercase hex SHA-256 hash of the `.wasm` component when it was loaded.
    pub sha256: String,
    pub manifest: Manifest,
}

/// Extension file that did not load, or the extension folder if it cannot be read.
#[derive(Clone, Debug)]
pub struct Broken {
    pub path: PathBuf,
    /// Reason for the user.
    pub reason: String,
}

/// Reads the manifest of every `.wasm` file in `folder` using a bounded worker pool.
///
/// The extensions are returned in order of path. An extension whose ID repeats that of an earlier
/// one is broken, because commands and grants are keyed by the ID. A missing folder contains no
/// extensions, and a folder that cannot be read is returned as the only broken entry.
pub fn discover(
    host: &Host,
    folder: &Path,
    cancel: &Cancellation,
) -> (Vec<Extension>, Vec<Broken>) {
    discover_with_cache(host, folder, cancel, true)
}

/// Reads the manifest of every `.wasm` file in `folder`, bypassing the manifest cache.
///
/// Used when reloading extensions.
pub fn discover_fresh(
    host: &Host,
    folder: &Path,
    cancel: &Cancellation,
) -> (Vec<Extension>, Vec<Broken>) {
    discover_with_cache(host, folder, cancel, false)
}

/// Reads the manifest of a single `.wasm` component at `path`.
///
/// When `use_cache` is `false`, the on-disk manifest cache is bypassed and refreshed.
///
/// # Errors
///
/// Returns [`Broken`] if the component cannot be loaded or its manifest is invalid.
pub fn discover_one(
    host: &Host,
    path: &Path,
    cancel: &Cancellation,
    use_cache: bool,
) -> Result<Extension, Broken> {
    let outcome = if use_cache {
        host.manifest(path, cancel)
    } else {
        host.manifest_uncached(path, cancel)
    };
    match outcome {
        Ok(manifest) => {
            let sha256 = sha256_hex(path).unwrap_or_default();
            Ok(Extension {
                path: path.to_path_buf(),
                sha256,
                manifest,
            })
        }
        Err(error) => Err(Broken {
            path: path.to_path_buf(),
            reason: error_text(&error),
        }),
    }
}

fn discover_with_cache(
    host: &Host,
    folder: &Path,
    cancel: &Cancellation,
    use_cache: bool,
) -> (Vec<Extension>, Vec<Broken>) {
    let mut paths: Vec<PathBuf> = match std::fs::read_dir(folder) {
        Ok(entries) => entries
            .filter_map(|entry| Some(entry.ok()?.path()))
            .filter(|path| {
                path.extension()
                    .is_some_and(|extension| extension == "wasm")
            })
            .collect(),
        // The folder does not exist until the user installs an extension.
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(error) => {
            let broken = Broken {
                path: folder.to_path_buf(),
                reason: error.to_string(),
            };
            return (Vec::new(), vec![broken]);
        }
    };
    paths.sort();

    let count = paths.len();
    if count == 0 {
        return (Vec::new(), Vec::new());
    }

    let workers = count.min(DISCOVERY_WORKERS);
    let next = AtomicUsize::new(0);
    type DiscoverySlot = std::sync::Mutex<Option<Result<(Manifest, String), Error>>>;
    let slots: Vec<DiscoverySlot> = (0..count).map(|_| std::sync::Mutex::new(None)).collect();

    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    let index = next.fetch_add(1, Ordering::Relaxed);
                    if index >= count {
                        break;
                    }
                    let path = &paths[index];
                    let outcome = if use_cache {
                        host.manifest(path, cancel)
                    } else {
                        host.manifest_uncached(path, cancel)
                    }
                    .map(|manifest| {
                        let sha256 = sha256_hex(path).unwrap_or_default();
                        (manifest, sha256)
                    });
                    *slots[index].lock().expect("discovery slot lock") = Some(outcome);
                }
            });
        }
    });

    let mut extensions: Vec<Extension> = Vec::new();
    let mut broken = Vec::new();
    for (path, slot) in paths.into_iter().zip(slots) {
        let outcome = slot
            .into_inner()
            .expect("discovery slot lock")
            .expect("discovery slot filled");
        match outcome {
            Ok((manifest, _)) if extensions.iter().any(|e| e.manifest.id == manifest.id) => {
                broken.push(Broken {
                    reason: tr!("extension-duplicate-id", id = manifest.id.as_str()),
                    path,
                });
            }
            Ok((manifest, sha256)) => extensions.push(Extension {
                path,
                sha256,
                manifest,
            }),
            Err(error) => broken.push(Broken {
                reason: error_text(&error),
                path,
            }),
        }
    }
    (extensions, broken)
}

/// Command of an extension to run, and the state it runs on.
pub struct Run<'a> {
    pub extension: &'a Extension,
    pub command: &'a Command,
    pub invocation: Invocation,
    pub program: &'a Program,
    /// Reference index of `program`.
    pub references: &'a Index,
    pub knowledge: &'a Knowledge,
    /// Permissions that the user granted the extension.
    pub granted: &'a [Permission],
    /// Effective WASI network policy for this run.
    pub network: NetworkPolicy,
    /// Effective WASI filesystem policy for this run.
    pub filesystem: FilesystemPolicy,
    /// Stored preference values for this extension from `preferences.json`.
    pub preferences: Option<&'a BTreeMap<String, serde_json::Value>>,
    /// Folder containing per-extension user storage (`storage.json`). Defaults to [`folder`].
    pub storage_folder: Option<&'a Path>,
    /// Optional answerer for modal dialogs and file pickers. When `None`, dialogs
    /// immediately return dismissed (`None` / `false`).
    pub dialogs: Option<DialogAnswerer<'a>>,
    /// Path of the binary on disk, used for on-demand decompilation.
    pub source: Option<&'a Path>,
}

/// Output of a command that finished on a snapshot, before committing to the project.
pub struct StagedRun {
    pub extension_name: String,
    pub command_label: String,
    pub base_revision: u64,
    pub message: Option<String>,
    pub batch: Batch,
    pub storage: StagedStorage,
}

impl StagedRun {
    /// Returns `true` if the run staged any project knowledge or project storage changes.
    pub fn has_project_changes(&self) -> bool {
        !self.batch.is_empty() || self.storage.project_dirty
    }
}

/// Result of a command that finished and committed its changes.
pub struct Ran {
    /// Message for the user that the command returned.
    pub message: Option<String>,
    /// Snapshot with the command's changes committed, or `None` if it changed nothing in the
    /// project.
    pub knowledge: Option<Knowledge>,
}

/// Reason a command did not finish.
#[derive(Debug)]
pub enum RunError {
    Cancelled,
    /// The run failed. The text is for the user.
    Failed(String),
}

/// Executes a command against its snapshots without mutating the project or disk yet.
///
/// Call [`commit_staged`] on the latest project [`Knowledge`] to commit the staged edits with
/// concurrent assertion conflict checking.
///
/// # Errors
///
/// Returns `RunError::Cancelled` if cancelled or `RunError::Failed` if the extension fails.
pub fn run_on_snapshot(
    host: &Host,
    run: Run<'_>,
    cancel: &Cancellation,
    report: impl FnMut(Report),
) -> Result<StagedRun, RunError> {
    let Run {
        extension,
        command,
        invocation,
        program,
        references,
        knowledge,
        granted,
        network,
        filesystem,
        preferences: stored_prefs,
        storage_folder,
        dialogs,
        source,
    } = run;
    let manifest = &extension.manifest;
    let resolved_prefs = preferences::resolve(manifest, stored_prefs, &filesystem);
    let default_folder;
    let storage_root = match storage_folder {
        Some(path) => path,
        None => {
            default_folder = folder();
            &default_folder
        }
    };
    let mut session = Session::new(
        program,
        references,
        knowledge,
        &manifest.id,
        &manifest.permissions,
        granted,
        resolved_prefs,
        storage_root,
    )
    .with_source(source)
    .with_cancel(cancel.clone());
    if let Some(answerer) = dialogs {
        session = session.with_dialogs(manifest.name.clone(), cancel.clone(), answerer);
    }
    let message = host
        .run(
            &extension.path,
            &command.id,
            invocation,
            network,
            &filesystem,
            cancel,
            |call| session.answer(call),
            report,
        )
        .map_err(|error| match error {
            Error::Cancelled => RunError::Cancelled,
            error => RunError::Failed(error_text(&error)),
        })?;
    let (batch, storage) = session.into_staged();
    Ok(StagedRun {
        extension_name: manifest.name.clone(),
        command_label: command.label.clone(),
        base_revision: knowledge.revision(),
        message,
        batch,
        storage,
    })
}

/// Commits the staged edits and storage of a completed [`StagedRun`] onto `current_knowledge`,
/// checking for concurrent assertion conflicts.
///
/// # Errors
///
/// Returns `RunError::Failed` if a concurrent edit conflicted or persisting storage failed.
pub fn commit_staged(current_knowledge: &Knowledge, staged: StagedRun) -> Result<Ran, RunError> {
    let mut updated: Option<Knowledge> = None;

    if !staged.batch.is_empty() {
        let action = Action::RunExtension {
            extension: staged.extension_name,
            command: staged.command_label,
        };
        let committed = current_knowledge
            .commit_batch_merging(staged.base_revision, action, staged.batch)
            .map_err(RunError::Failed)?;
        updated = Some(committed);
    }

    if let Some((namespace, payload)) = staged.storage.project_update() {
        let base = updated.as_ref().unwrap_or(current_knowledge);
        let committed = base
            .set_extension_payload(base.revision(), &namespace, payload)
            .map_err(RunError::Failed)?;
        updated = Some(committed);
    }

    staged.storage.commit_user().map_err(RunError::Failed)?;

    Ok(Ran {
        message: staged.message,
        knowledge: updated,
    })
}

/// Runs a command and commits its changes as one undo step.
///
/// `report` receives the log lines and progress of the extension. The call blocks until the
/// command finishes, so callers run it on a worker thread.
///
/// # Errors
///
/// Returns `RunError::Failed` if the extension fails or returns an error, or if the project changed
/// in a conflicting area while the command ran. Nothing is committed then.
pub fn run(
    host: &Host,
    run: Run<'_>,
    cancel: &Cancellation,
    report: impl FnMut(Report),
) -> Result<Ran, RunError> {
    let knowledge = run.knowledge;
    let staged = run_on_snapshot(host, run, cancel, report)?;
    commit_staged(knowledge, staged)
}

/// Returns the text that tells the user why an extension request failed.
pub fn error_text(error: &Error) -> String {
    match error {
        Error::Start(reason) => tr!("extension-host-missing", reason = reason.as_str()),
        Error::Crashed(reason) | Error::Protocol(reason) => {
            tr!("extension-host-failed", reason = reason.as_str())
        }
        Error::Failed(Failure::Command(message)) => message.clone(),
        Error::Failed(Failure::Unsupported(reason)) => {
            tr!("extension-unsupported", reason = reason.as_str())
        }
        Error::Failed(Failure::Load(reason)) => {
            tr!("extension-load-failed", reason = reason.as_str())
        }
        Error::Failed(Failure::Trap(reason)) => tr!("extension-trapped", reason = reason.as_str()),
        Error::Failed(Failure::Manifest(reason)) => {
            tr!("extension-bad-manifest", reason = reason.as_str())
        }
        Error::Memory => tr!("extension-out-of-memory"),
        Error::TimedOut => tr!("extension-timed-out"),
        Error::Cancelled => tr!("extension-cancelled"),
    }
}
