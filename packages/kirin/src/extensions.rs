//! Extension management, command/menu registration, background services, and execution in the
//! desktop.
//!
//! At startup, Kirin reads the manifests of the extensions in the extensions folder on a worker
//! (reusing cached manifests for unchanged components) and registers every enabled extension's
//! commands and menu items under [`Owner::Extension`].
//!
//! Extensions can be enabled (with enable-time permission and capability review), disabled,
//! reloaded (bypassing the manifest cache and restarting any resident host), or removed without
//! restarting Kirin. Running a command executes on a worker against a snapshot without blocking
//! the project, and commits staged edits onto the latest knowledge with conflict checking
//! with concurrent conflict checking. Extensions that declare a background `service` and hold `run-in-background`
//! auto-start per workspace according to their activation trigger.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use kirin_app::commands::{self, Command, ProvidedText, Requirement, Target};
use kirin_app::extensions::{
    self, Activation, AppliesTo, Broken, CallError, Cancellation, Extension, FilesystemPolicy,
    Host, Invocation, Level, NetworkPolicy, NotificationTone, OpenedProject, Permission,
    ProjectState, Ran, Report, Run, RunError, ServiceEvent,
    ServiceEventPayload, Subject, WorkspaceRequest, folder,
};
use kirin_core::Selection;
use kirin_app::extensions::protocol as proto;
use zgui::prelude::*;

use crate::state::App;
use crate::state::commands::{CommandState, Invocation as CommandInvocation};
use crate::state::hub::WindowKey;
use crate::state::menus::MenuContribution;
use crate::state::owner::Owner;
use crate::state::tasks;
use crate::widgets::alerts::Tone;
use crate::workspace::frame::Workspace;
use crate::workspace::prompt::Prompt;
use crate::workspace::workspaces::Workspaces;

/// Activity owner of the running extension command in the status bar.
const PROGRESS: u64 = u64::MAX - 2;

/// Maximum status-bar progress slots per extension per workspace.
const MAX_PROGRESS_SLOTS: usize = 4;

/// Snapshot of discovered extensions shown in the Extensions management window.
#[derive(Clone, Default)]
pub struct ExtensionCatalog {
    pub loaded: Vec<Arc<Extension>>,
    pub broken: Vec<Broken>,
}

/// Notification broadcast to open panels of an extension when a command finishes, fails, or a
/// background service requests a panel refresh.
#[derive(Clone, Debug)]
pub enum PanelNotice {
    /// A command of the extension completed cleanly; panels should refresh.
    CommandFinished,
    /// A command on the extension's host was cancelled or crashed; panels should show Reload.
    HostFailed(String),
    /// A background service or command invalidated one or all panels of the extension.
    Invalidate(Option<String>),
}

/// UI-bound report forwarded from a worker thread to the UI thread.
pub(crate) enum UiReport {
    ProgressSet { slot: String, message: String, done: u64, total: u64 },
    ProgressClear { slot: String },
    Notify { tone: NotificationTone, message: String },
    InvalidatePanel { panel_id: Option<String> },
}

/// Shared handles for extension discovery, reloading, background services, and running.
#[derive(Copy, Clone)]
pub struct ExtensionManager {
    host: StoredValue<Host, LocalStorage>,
    pub catalog: RwSignal<ExtensionCatalog, LocalStorage>,
    pub running: RwSignal<Option<Cancellation>, LocalStorage>,
    pub reloading: RwSignal<bool, LocalStorage>,
    /// Extension ID currently running a command (so its open panels show a busy state).
    pub busy_extension: RwSignal<Option<String>, LocalStorage>,
    /// Monotonic sequence + extension ID + lifecycle notice for open panels.
    pub panel_notice: RwSignal<Option<(u64, String, PanelNotice)>, LocalStorage>,
    /// Active background services keyed by `(workspace_key, extension_id)`.
    pub running_services: RwSignal<HashSet<(WindowKey, String)>, LocalStorage>,
    /// Active status-bar progress slot IDs owned by `(workspace_key, extension_id)`.
    progress_slots: StoredValue<HashMap<(WindowKey, String), HashSet<String>>, LocalStorage>,
}

thread_local! {
    static MANAGER: std::cell::Cell<Option<ExtensionManager>> = const { std::cell::Cell::new(None) };
}

/// Returns the extension manager once [`register`] has run.
pub fn manager() -> Option<ExtensionManager> {
    MANAGER.with(std::cell::Cell::get)
}

/// Registers built-in extension commands and starts loading installed extensions.
pub fn register() {
    let app = App::get();
    let mgr = ExtensionManager {
        host: StoredValue::new_local(Host::discover()),
        catalog: RwSignal::new_local(ExtensionCatalog::default()),
        running: RwSignal::new_local(None),
        reloading: RwSignal::new_local(false),
        busy_extension: RwSignal::new_local(None),
        panel_notice: RwSignal::new_local(None),
        running_services: RwSignal::new_local(HashSet::new()),
        progress_slots: StoredValue::new_local(HashMap::new()),
    };
    MANAGER.with(|slot| slot.set(Some(mgr)));

    app.commands.register_with_state(
        &commands::CANCEL_EXTENSION,
        move |_| {
            if let Some(cancel) = mgr.running.get_untracked() {
                cancel.cancel();
            }
        },
        move |_| match mgr.running.with(Option::is_some) {
            true => CommandState::READY,
            false => CommandState::disabled(tr!("extension-none-running")),
        },
    );

    app.commands.register_with_state(
        &commands::RELOAD_EXTENSIONS,
        move |_| reload_all(),
        move |_| match mgr.reloading.get() {
            true => CommandState::disabled(tr!("extension-reloading")),
            false => CommandState::READY,
        },
    );

    app.commands
       .register(&commands::MANAGE_EXTENSIONS, move |_| {
            crate::windows::extensions::open();
        });

    discover_and_install(mgr, false);
}

/// Reloads every installed extension from disk, bypassing the manifest cache and restarting
/// resident hosts.
pub fn reload_all() {
    let Some(mgr) = manager() else { return };
    if mgr.reloading.get_untracked() {
        return;
    }
    discover_and_install(mgr, true);
}

/// Reloads a single extension file from disk, bypassing the manifest cache and replacing its
/// commands and menu items in place.
pub fn reload_one(path: PathBuf) {
    let Some(mgr) = manager() else { return };
    let host = mgr.host.with_value(Host::clone);
    tasks::run(async move {
        let result = zgui::reactive::blocking(move || {
            host.stop(&path);
            extensions::discover_one(&host, &path, &Cancellation::default(), false)
        })
       .await;

        let mut old_ids: Vec<String> = Vec::new();
        mgr.catalog.update(|cat| {
            let match_path = match &result {
                Ok(ext) => ext.path.as_path(),
                Err(broken) => broken.path.as_path(),
            };
            cat.loaded.retain(|ext| {
                if ext.path == match_path {
                    old_ids.push(ext.manifest.id.clone());
                    false
                } else {
                    true
                }
            });
            cat.broken.retain(|b| b.path != match_path);
            match &result {
                Ok(ext) => cat.loaded.push(Arc::new(ext.clone())),
                Err(broken) => cat.broken.push(broken.clone()),
            }
        });

        for id in old_ids {
            clear_extension_activities_all(mgr, &id);
            mgr.running_services
               .update(|set| set.retain(|(_, ext_id)| ext_id != &id));
            unregister_owner(&id);
        }
        if let Ok(ext) = result {
            let ext = Arc::new(ext);
            let disabled = App::get()
               .prefs
               .values
               .with_untracked(|v| v.disabled_extensions.contains(&ext.manifest.id));
            if !disabled {
                register_extension(mgr, Arc::clone(&ext));
                if !needs_approval(&ext) {
                    start_service_for_open_workspaces(mgr, ext);
                }
            }
        }
    });
}

/// Returns `true` if `extension` has unapproved permissions or WASI capabilities.
pub(crate) fn needs_approval(extension: &Extension) -> bool {
    let prefs = App::get().prefs;
    let manifest = &extension.manifest;
    let file_name = component_file_name(extension);
    let (existing_grant, stored_prefs) = prefs.values.with_untracked(|values| {
        let grant = values
           .extension_grants
           .get(&manifest.id)
           .cloned()
           .filter(|r| r.file_name.is_empty() || r.file_name == file_name);
        let ext_prefs = values.extension_preferences.get(&manifest.id).cloned();
        (grant, ext_prefs)
    });
    let requested = extensions::requested_capabilities(manifest, stored_prefs.as_ref());
    extensions::needs_approval(&requested, existing_grant.as_ref(), &file_name)
}

/// Returns `true` if `extension_id` currently has a background service running in any workspace.
pub(crate) fn is_service_running(extension_id: &str) -> bool {
    let Some(mgr) = manager() else { return false };
    mgr.running_services
       .with(|set| set.iter().any(|(_, id)| id == extension_id))
}

/// Enables or disables the extension with `id` immediately, updating preferences and registries.
///
/// When enabling an extension that requires permission or capability approval, Kirin prompts the
/// user in `prompt_slot` (or on the frontmost workspace window if none is given) before enabling
/// it and starting any declared background service.
pub fn set_enabled(
    id: &str,
    enabled: bool,
    prompt_slot: Option<RwSignal<Option<Prompt>, LocalStorage>>,
) {
    let Some(mgr) = manager() else { return };
    let extension = mgr
       .catalog
       .with_untracked(|cat| cat.loaded.iter().find(|e| e.manifest.id == id).cloned());

    if enabled {
        if let Some(ext) = extension {
            if needs_approval(&ext) {
                let prompt = enable_approval_prompt(mgr, ext);
                if let Some(slot) = prompt_slot {
                    slot.set(Some(prompt));
                    return;
                }
                if let Some(workspace) = Workspaces::get().frontmost() {
                    workspace.frame.ask(prompt);
                    return;
                }
                return;
            }
            approve_and_enable(mgr, ext, false);
        } else {
            let owned_id = id.to_owned();
            App::get().prefs.edit(move |values| {
                values.disabled_extensions.remove(&owned_id);
            });
        }
    } else {
        let owned_id = id.to_owned();
        App::get().prefs.edit(move |values| {
            values.disabled_extensions.insert(owned_id);
        });
        unregister_owner(id);
        stop_service(id);
        if let Some(ext) = extension {
            let host = mgr.host.with_value(Host::clone);
            let path = ext.path.clone();
            tasks::run(async move {
                zgui::reactive::blocking(move || host.stop(&path)).await;
            });
        }
    }
}

fn enable_approval_prompt(mgr: ExtensionManager, extension: Arc<Extension>) -> Prompt {
    let prefs = App::get().prefs;
    let manifest = &extension.manifest;
    let (stored_prefs, hash_changed) = prefs.values.with_untracked(|v| {
        let ep = v.extension_preferences.get(&manifest.id).cloned();
        let changed = v
            .extension_grants
            .get(&manifest.id)
            .is_some_and(|g| !g.sha256.is_empty() && g.sha256 != extension.sha256);
        (ep, changed)
    });
    let requested = extensions::requested_capabilities(manifest, stored_prefs.as_ref());
    let ext_allow = Arc::clone(&extension);
    crate::extension_permissions::build_approval_prompt(
        &extension,
        &requested,
        hash_changed,
        crate::extension_permissions::ApprovalContext::Enable,
        std::rc::Rc::new(move || {
            approve_and_enable(mgr, Arc::clone(&ext_allow), true);
        }),
        std::rc::Rc::new(|| {}),
    )
}

fn approve_and_enable(mgr: ExtensionManager, extension: Arc<Extension>, write_grant: bool) {
    let prefs = App::get().prefs;
    let id = extension.manifest.id.clone();
    let file_name = component_file_name(&extension);
    if write_grant {
        let stored_prefs = prefs
           .values
           .with_untracked(|v| v.extension_preferences.get(&id).cloned());
        let requested = extensions::requested_capabilities(&extension.manifest, stored_prefs.as_ref());
        let record = extensions::approve_grant(&requested, file_name, extension.sha256.clone());
        let grant_id = id.clone();
        prefs.edit(move |values| {
            values.extension_grants.insert(grant_id.clone(), record);
            values.disabled_extensions.remove(&grant_id);
        });
    } else {
        let enable_id = id.clone();
        prefs.edit(move |values| {
            values.disabled_extensions.remove(&enable_id);
        });
    }

    unregister_owner(&id);
    register_extension(mgr, Arc::clone(&extension));
    if !needs_approval(&extension) {
        start_service_for_open_workspaces(mgr, extension);
    }
}

/// Revokes all approved permissions and capabilities for `extension`, stopping any running
/// background service and shutting down its resident host process so preopened directories and
/// sockets are immediately released.
pub fn revoke_approval(extension: &Extension) {
    let id = extension.manifest.id.clone();
    App::get().prefs.edit(move |values| {
        values.extension_grants.remove(&id);
    });
    stop_service(&extension.manifest.id);
    if let Some(mgr) = manager() {
        let host = mgr.host.get_value();
        let path = extension.path.clone();
        tasks::run(async move {
            zgui::reactive::blocking(move || host.stop(&path)).await;
        });
    }
}

/// Updates a stored preference value for extension `extension_id` and
/// pushes updated network policies to any running background service.
pub fn set_extension_preference(extension_id: &str, key: &str, value: Option<serde_json::Value>) {
    let ext_id = extension_id.to_owned();
    let pref_key = key.to_owned();
    App::get().prefs.edit(move |values| {
        let map = values.extension_preferences.entry(ext_id).or_default();
        match value {
            Some(v) => {
                map.insert(pref_key, v);
            }
            None => {
                map.insert(pref_key, serde_json::Value::Null);
            }
        }
    });
    push_live_network_policy(extension_id);
}

/// Pushes an updated `NetworkPolicy` to any running background service of `extension_id` without
/// restarting its host process.
fn push_live_network_policy(extension_id: &str) {
    let Some(mgr) = manager() else { return };
    let workspace_keys: Vec<WindowKey> = mgr.running_services.with_untracked(|set| {
        set.iter()
           .filter(|(_, id)| id == extension_id)
           .map(|(ws, _)| *ws)
           .collect()
    });
    if workspace_keys.is_empty() {
        return;
    }
    let Some(extension) = mgr
       .catalog
       .with_untracked(|cat| cat.loaded.iter().find(|e| e.manifest.id == extension_id).cloned())
    else {
        return;
    };
    let (_, network, _) = effective_grants_for(&extension);
    let host = mgr.host.with_value(Host::clone);
    let path = extension.path.clone();
    tasks::run(async move {
        zgui::reactive::blocking(move || {
            let cancel = Cancellation::default();
            for ws_key in workspace_keys {
                let _ = host.set_network_policy(ws_key, &path, network.clone(), &cancel);
            }
        })
       .await;
    });
}

/// Clears the user-scoped storage of extension `id`.
pub fn clear_storage(id: &str) -> Result<(), String> {
    extensions::clear_user_storage(&folder(), id).map_err(|e| e.to_string())
}

/// Removes an installed extension `.wasm` file from disk and unregisters all its contributions.
pub fn remove_extension(path: PathBuf, id: Option<String>) -> Result<(), String> {
    if let Some(ref id) = id {
        stop_service(id);
        unregister_owner(id);
    }
    if let Some(mgr) = manager() {
        let host = mgr.host.with_value(Host::clone);
        let stop_path = path.clone();
        tasks::run(async move {
            zgui::reactive::blocking(move || host.stop(&stop_path)).await;
        });
        mgr.catalog.update(|cat| {
            cat.loaded.retain(|e| e.path != path);
            cat.broken.retain(|b| b.path != path);
        });
    }
    match std::fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err.to_string()),
    }
}

/// Called when a new main workspace window opens (including the welcome screen).
/// Starts any enabled, approved `on-workspace-open` background services.
pub fn on_workspace_opened(workspace: Workspace) {
    let Some(mgr) = manager() else { return };
    let loaded = mgr.catalog.with_untracked(|cat| cat.loaded.clone());
    let disabled = App::get()
       .prefs
       .values
       .with_untracked(|v| v.disabled_extensions.clone());
    for ext in loaded {
        if disabled.contains(&ext.manifest.id) || needs_approval(&ext) {
            continue;
        }
        if ext
           .manifest
           .service
           .as_ref()
           .is_some_and(|svc| svc.activation == Activation::OnWorkspaceOpen)
        {
            start_service_in_workspace(mgr, workspace, ext);
        }
    }
}

/// Called when a main workspace window is disposed.
/// Clears its extension status-bar progress slots and shuts down all extension hosts scoped to it.
pub fn on_workspace_closed(key: WindowKey) {
    let Some(mgr) = manager() else { return };
    clear_workspace_activities(mgr, key);
    mgr.running_services
       .update(|set| set.retain(|(ws, _)| *ws != key));
    let host = mgr.host.with_value(Host::clone);
    tasks::run(async move {
        zgui::reactive::blocking(move || host.stop_workspace(key)).await;
    });
}

/// Called when a project opens in `workspace`.
/// Starts `on-program-open` services and delivers `ProgramOpened` events to subscribed services.
pub fn on_program_opened(workspace: Workspace) {
    let Some(mgr) = manager() else { return };
    let loaded = mgr.catalog.with_untracked(|cat| cat.loaded.clone());
    let disabled = App::get()
       .prefs
       .values
       .with_untracked(|v| v.disabled_extensions.clone());
    for ext in loaded {
        if disabled.contains(&ext.manifest.id) || needs_approval(&ext) {
            continue;
        }
        let Some(svc) = ext.manifest.service.as_ref() else {
            continue;
        };
        let is_running = mgr
           .running_services
           .with_untracked(|set| set.contains(&(workspace.key, ext.manifest.id.clone())));
        if !is_running && svc.activation == Activation::OnProgramOpen {
            start_service_in_workspace(mgr, workspace, Arc::clone(&ext));
        } else if is_running && svc.events.contains(&ServiceEvent::ProjectOpened) {
            deliver_service_event(
                mgr,
                workspace,
                Arc::clone(&ext),
                ServiceEventPayload::ProjectOpened,
            );
        }
    }
}

/// Stops a running background service for `extension_id` across all workspaces and clears its
/// status-bar progress slots.
fn stop_service(extension_id: &str) {
    let Some(mgr) = manager() else { return };
    clear_extension_activities_all(mgr, extension_id);
    let workspace_keys: Vec<WindowKey> = mgr.running_services.with_untracked(|set| {
        set.iter()
           .filter(|(_, id)| id == extension_id)
           .map(|(ws, _)| *ws)
           .collect()
    });
    if workspace_keys.is_empty() {
        return;
    }
    mgr.running_services
       .update(|set| set.retain(|(_, id)| id != extension_id));
    let Some(extension) = mgr
       .catalog
       .with_untracked(|cat| cat.loaded.iter().find(|e| e.manifest.id == extension_id).cloned())
    else {
        return;
    };
    let host = mgr.host.with_value(Host::clone);
    let path = extension.path.clone();
    let ext_id = extension_id.to_owned();
    tasks::run(async move {
        zgui::reactive::blocking(move || {
            let cancel = Cancellation::default();
            for ws_key in workspace_keys {
                let _ = host.stop_service(
                    ws_key,
                    &path,
                    &cancel,
                    |_| default_no_program_return(),
                    |report| {
                        if let Report::Log { level, text } = report {
                            log_report(&ext_id, level, &text);
                        }
                    },
                );
                host.stop_in_workspace(ws_key, &path);
            }
        })
       .await;
    });
}

fn start_service_for_open_workspaces(mgr: ExtensionManager, extension: Arc<Extension>) {
    let Some(svc) = extension.manifest.service.as_ref() else {
        return;
    };
    if svc.activation == Activation::OnDemand {
        return;
    }
    for workspace in Workspaces::get().all() {
        let should_start = match svc.activation {
            Activation::OnWorkspaceOpen => true,
            Activation::OnProgramOpen => workspace.occupied(),
            Activation::OnDemand => false,
        };
        if should_start {
            start_service_in_workspace(mgr, workspace, Arc::clone(&extension));
        }
    }
}

fn start_service_in_workspace(
    mgr: ExtensionManager,
    workspace: Workspace,
    extension: Arc<Extension>,
) {
    let ext_id = extension.manifest.id.clone();
    let (granted, network, filesystem) = effective_grants_for(&extension);
    if !granted.contains(&Permission::RunInBackground) {
        return;
    }
    let key = (workspace.key, ext_id.clone());
    if mgr.running_services.with_untracked(|set| set.contains(&key)) {
        return;
    }
    mgr.running_services.update(|set| {
        set.insert(key.clone());
    });

    let host = mgr.host.with_value(Host::clone);
    let path = extension.path.clone();
    let ws_key = workspace.key;
    let can_manage_projects = granted.contains(&Permission::ManageProjects);

    let (ws_tx, ws_rx) = mpsc::channel::<PendingWorkspaceCall>();
    let (report_tx, report_rx) = mpsc::channel::<UiReport>();
    let cancel = Cancellation::default();
    let cancel_worker = cancel.clone();

    let ws_driver = tasks::run_with_reply(drive_workspace_calls(workspace, ws_rx, cancel.clone()));
    let report_driver = tasks::run_with_reply(drive_ui_reports(
        mgr,
        workspace,
        ext_id.clone(),
        report_rx,
        cancel.clone(),
    ));

    tasks::run(async move {
        let ext_id_worker = ext_id.clone();
        let res = zgui::reactive::blocking(move || {
            host.start_service(
                ws_key,
                &path,
                network,
                &filesystem,
                &cancel_worker,
                |call| {
                    answer_service_call(call, ws_key, can_manage_projects, &ws_tx, &cancel_worker)
                },
                |report| forward_report(&ext_id_worker, report, &report_tx),
            )
        })
       .await;
        cancel.cancel();
        let _ = ws_driver.await;
        let _ = report_driver.await;

        if let Err(err) = res {
            log::warn!(
                target: "kirin::extension",
                "Background service {ext_id} failed to start in workspace {ws_key}: {err:?}"
            );
            mgr.running_services.update(|set| {
                set.remove(&(ws_key, ext_id.clone()));
            });
            clear_extension_activities(mgr, ws_key, &ext_id);
        }
    });
}

fn deliver_service_event(
    mgr: ExtensionManager,
    workspace: Workspace,
    extension: Arc<Extension>,
    event: ServiceEventPayload,
) {
    let ext_id = extension.manifest.id.clone();
    let (granted, _, _) = effective_grants_for(&extension);
    let can_manage_projects = granted.contains(&Permission::ManageProjects);
    let host = mgr.host.with_value(Host::clone);
    let path = extension.path.clone();
    let ws_key = workspace.key;

    let (ws_tx, ws_rx) = mpsc::channel::<PendingWorkspaceCall>();
    let (report_tx, report_rx) = mpsc::channel::<UiReport>();
    let cancel = Cancellation::default();
    let cancel_worker = cancel.clone();

    let ws_driver = tasks::run_with_reply(drive_workspace_calls(workspace, ws_rx, cancel.clone()));
    let report_driver = tasks::run_with_reply(drive_ui_reports(
        mgr,
        workspace,
        ext_id.clone(),
        report_rx,
        cancel.clone(),
    ));

    tasks::run(async move {
        let ext_id_worker = ext_id.clone();
        let res = zgui::reactive::blocking(move || {
            host.service_event(
                ws_key,
                &path,
                event,
                &cancel_worker,
                |call| {
                    answer_service_call(call, ws_key, can_manage_projects, &ws_tx, &cancel_worker)
                },
                |report| forward_report(&ext_id_worker, report, &report_tx),
            )
        })
       .await;
        cancel.cancel();
        let _ = ws_driver.await;
        let _ = report_driver.await;

        if let Err(err) = res {
            log::warn!(
                target: "kirin::extension",
                "Background service {ext_id} failed handling event in workspace {ws_key}: {err:?}"
            );
            mgr.running_services.update(|set| {
                set.remove(&(ws_key, ext_id.clone()));
            });
            clear_extension_activities(mgr, ws_key, &ext_id);
        }
    });
}

struct PendingWorkspaceCall {
    request: WorkspaceRequest,
    reply: mpsc::SyncSender<proto::workspace::Return>,
}

fn answer_service_call(
    call: proto::Call,
    ws_key: WindowKey,
    can_manage_projects: bool,
    ws_tx: &mpsc::Sender<PendingWorkspaceCall>,
    cancel: &Cancellation,
) -> proto::Return {
    match call {
        proto::Call::Workspace(ws_call) => {
            let request = match ws_call {
                proto::workspace::Call::State => WorkspaceRequest::State,
                proto::workspace::Call::OpenProject { path } => {
                    if !can_manage_projects {
                        return proto::Return::Workspace(proto::workspace::Return::Opened(Err(
                            CallError::Denied(Permission::ManageProjects),
                        )));
                    }
                    WorkspaceRequest::OpenProject { path }
                }
                proto::workspace::Call::CreateProject {
                    binary_path,
                    project_path,
                } => {
                    if !can_manage_projects {
                        return proto::Return::Workspace(proto::workspace::Return::Opened(Err(
                            CallError::Denied(Permission::ManageProjects),
                        )));
                    }
                    WorkspaceRequest::CreateProject {
                        binary_path,
                        project_path,
                    }
                }
            };
            let (reply_tx, reply_rx) = mpsc::sync_channel(1);
            if ws_tx
               .send(PendingWorkspaceCall {
                    request,
                    reply: reply_tx,
                })
               .is_err()
            {
                return proto::Return::Workspace(proto::workspace::Return::State(ProjectState {
                    workspace_id: ws_key,
                    open: false,
                    name: None,
                }));
            }
            loop {
                match reply_rx.recv_timeout(Duration::from_millis(25)) {
                    Ok(ret) => return proto::Return::Workspace(ret),
                    Err(mpsc::RecvTimeoutError::Timeout) if cancel.is_cancelled() => {
                        return proto::Return::Workspace(proto::workspace::Return::Opened(Err(
                            CallError::Invalid("cancelled".into()),
                        )));
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                    Err(mpsc::RecvTimeoutError::Disconnected) => {
                        return proto::Return::Workspace(proto::workspace::Return::Opened(Err(
                            CallError::Invalid("workspace closed".into()),
                        )));
                    }
                }
            }
        }
        _ => default_no_program_return(),
    }
}

fn default_no_program_return() -> proto::Return {
    proto::Return::Transactions(proto::transactions::Return::Ack(Err(
        CallError::NoProgram,
    )))
}

async fn drive_workspace_calls(
    workspace: Workspace,
    rx: mpsc::Receiver<PendingWorkspaceCall>,
    cancel: Cancellation,
) {
    loop {
        match rx.try_recv() {
            Ok(pending) => {
                let response = handle_workspace_request(workspace, pending.request);
                let _ = pending.reply.send(response);
            }
            Err(mpsc::TryRecvError::Empty) => {
                if cancel.is_cancelled() {
                    break;
                }
                tasks::sleep(Duration::from_millis(25)).await;
            }
            Err(mpsc::TryRecvError::Disconnected) => break,
        }
    }
}

fn handle_workspace_request(
    workspace: Workspace,
    request: WorkspaceRequest,
) -> proto::workspace::Return {
    match request {
        WorkspaceRequest::State => {
            let open = workspace.occupied();
            let name = workspace
               .active_context()
               .map(|ctx| ctx.program.name.clone());
            proto::workspace::Return::State(ProjectState {
                workspace_id: workspace.key,
                open,
                name,
            })
        }
        WorkspaceRequest::OpenProject { path } => {
            let path_buf = PathBuf::from(&path);
            if !path_buf.exists() {
                return proto::workspace::Return::Opened(Err(CallError::Invalid(format!(
                    "project file does not exist: {path}"
                ))));
            }
            if !workspace.occupied() {
                crate::workspace::projects::open_project(workspace, path_buf);
                proto::workspace::Return::Opened(Ok(OpenedProject {
                    same_workspace: true,
                    workspace_id: workspace.key,
                }))
            } else {
                let new_ws = crate::workspace::startup::open_window(None);
                let new_key = new_ws.key;
                crate::workspace::projects::open_project(new_ws, path_buf);
                proto::workspace::Return::Opened(Ok(OpenedProject {
                    same_workspace: false,
                    workspace_id: new_key,
                }))
            }
        }
        WorkspaceRequest::CreateProject {
            binary_path,
            project_path: _,
        } => {
            let path_buf = PathBuf::from(&binary_path);
            if !path_buf.exists() {
                return proto::workspace::Return::Opened(Err(CallError::Invalid(format!(
                    "binary file does not exist: {binary_path}"
                ))));
            }
            if !workspace.occupied() {
                crate::workspace::import::run(workspace, path_buf, None);
                proto::workspace::Return::Opened(Ok(OpenedProject {
                    same_workspace: true,
                    workspace_id: workspace.key,
                }))
            } else {
                let new_ws = crate::workspace::startup::open_window(None);
                let new_key = new_ws.key;
                crate::workspace::import::run(new_ws, path_buf, None);
                proto::workspace::Return::Opened(Ok(OpenedProject {
                    same_workspace: false,
                    workspace_id: new_key,
                }))
            }
        }
    }
}

pub(crate) fn forward_report(id: &str, report: Report, tx: &mpsc::Sender<UiReport>) {
    match report {
        Report::Log { level, text } => log_report(id, level, &text),
        Report::Progress {
            done,
            total,
            message,
        } => {
            let _ = tx.send(UiReport::ProgressSet {
                slot: "progress".to_owned(),
                message,
                done,
                total,
            });
        }
        Report::ProgressSet {
            id: slot,
            message,
            done,
            total,
        } => {
            let _ = tx.send(UiReport::ProgressSet {
                slot,
                message,
                done,
                total,
            });
        }
        Report::ProgressClear { id: slot } => {
            let _ = tx.send(UiReport::ProgressClear { slot });
        }
        Report::Notify { tone, message } => {
            let _ = tx.send(UiReport::Notify { tone, message });
        }
        Report::InvalidatePanel { panel } => {
            let _ = tx.send(UiReport::InvalidatePanel { panel_id: (!panel.is_empty()).then_some(panel) });
        }
    }
}

async fn drive_ui_reports(
    mgr: ExtensionManager,
    workspace: Workspace,
    ext_id: String,
    rx: mpsc::Receiver<UiReport>,
    cancel: Cancellation,
) {
    loop {
        match rx.try_recv() {
            Ok(report) => apply_ui_report(mgr, workspace, &ext_id, report),
            Err(mpsc::TryRecvError::Empty) => {
                if cancel.is_cancelled() {
                    break;
                }
                tasks::sleep(Duration::from_millis(50)).await;
            }
            Err(mpsc::TryRecvError::Disconnected) => break,
        }
    }
}

fn extension_display_name(mgr: ExtensionManager, ext_id: &str) -> String {
    mgr.catalog.with_untracked(|cat| {
        cat.loaded
            .iter()
            .find(|e| e.manifest.id == ext_id)
            .map(|e| e.manifest.name.clone())
            .unwrap_or_else(|| ext_id.to_owned())
    })
}

pub(crate) fn apply_ui_report(
    mgr: ExtensionManager,
    workspace: Workspace,
    ext_id: &str,
    report: UiReport,
) {
    match report {
        UiReport::ProgressSet { slot, message, done, total } => {
            set_extension_progress(mgr, workspace, ext_id, &slot, message, done, total);
        }
        UiReport::ProgressClear { slot } => {
            clear_extension_progress(mgr, workspace.key, ext_id, &slot);
        }
        UiReport::Notify { tone, message } => {
            let ui_tone = match tone {
                NotificationTone::Info => Tone::Info,
                NotificationTone::Warning => Tone::Warning,
                NotificationTone::Error => Tone::Error,
            };
            let source = extension_display_name(mgr, ext_id);
            App::get().notifications.notify(
                workspace.frame.window_id(),
                Some(source),
                ui_tone,
                message,
            );
        }
        UiReport::InvalidatePanel { panel_id } => {
            let next_seq = mgr
               .panel_notice
               .with_untracked(|n| n.as_ref().map_or(1, |(seq, _, _)| seq.wrapping_add(1)));
            mgr.panel_notice.set(Some((
                next_seq,
                ext_id.to_owned(),
                PanelNotice::Invalidate(panel_id),
            )));
        }
    }
}

fn progress_key(workspace_key: WindowKey, ext_id: &str, slot: &str) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in workspace_key.to_le_bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    for byte in ext_id.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash ^= 0xff;
    hash = hash.wrapping_mul(0x0100_0000_01b3);
    for byte in slot.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    // Keep extension activity keys in a reserved high prefix so they never collide with panels.
    (hash & 0x00ff_ffff_ffff_ffff) | 0xe100_0000_0000_0000
}

fn set_extension_progress(
    mgr: ExtensionManager,
    workspace: Workspace,
    ext_id: &str,
    slot: &str,
    message: String,
    done: u64,
    total: u64,
) {
    let workspace_key = workspace.key;
    let allowed = mgr
       .progress_slots
       .try_update_value(|map| {
            let slots = map.entry((workspace_key, ext_id.to_owned())).or_default();
            if slots.contains(slot) || slots.len() < MAX_PROGRESS_SLOTS {
                slots.insert(slot.to_owned());
                true
            } else {
                false
            }
        })
       .unwrap_or(false);
    if allowed {
        let key = progress_key(workspace_key, ext_id, slot);
        let source = extension_display_name(mgr, ext_id);
        let fraction = (total > 0).then_some((done.min(total), total));
        App::get().notifications.set_progress(
            key,
            workspace.frame.window_id(),
            Some(source),
            message,
            fraction,
        );
    }
}

fn clear_extension_progress(
    mgr: ExtensionManager,
    workspace_key: WindowKey,
    ext_id: &str,
    slot: &str,
) {
    mgr.progress_slots.update_value(|map| {
        if let Some(slots) = map.get_mut(&(workspace_key, ext_id.to_owned())) {
            slots.remove(slot);
        }
    });
    let key = progress_key(workspace_key, ext_id, slot);
    App::get().notifications.clear(key);
}

fn clear_extension_activities(mgr: ExtensionManager, workspace_key: WindowKey, ext_id: &str) {
    let slots = mgr
       .progress_slots
       .try_update_value(|map| map.remove(&(workspace_key, ext_id.to_owned())))
       .flatten();
    if let Some(slots) = slots {
        let notifications = App::get().notifications;
        for slot in slots {
            notifications.clear(progress_key(workspace_key, ext_id, &slot));
        }
    }
}

fn clear_extension_activities_all(mgr: ExtensionManager, ext_id: &str) {
    let removed: Vec<(WindowKey, HashSet<String>)> = mgr
       .progress_slots
       .try_update_value(|map| {
            let keys: Vec<_> = map
               .keys()
               .filter(|(_, id)| id == ext_id)
               .cloned()
               .collect();
            keys.into_iter()
               .filter_map(|k| map.remove(&k).map(|slots| (k.0, slots)))
               .collect()
        })
       .unwrap_or_default();
    let notifications = App::get().notifications;
    for (ws_key, slots) in removed {
        for slot in slots {
            notifications.clear(progress_key(ws_key, ext_id, &slot));
        }
    }
}

fn clear_workspace_activities(mgr: ExtensionManager, workspace_key: WindowKey) {
    let removed: Vec<(String, HashSet<String>)> = mgr
       .progress_slots
       .try_update_value(|map| {
            let keys: Vec<_> = map
               .keys()
               .filter(|(ws, _)| *ws == workspace_key)
               .cloned()
               .collect();
            keys.into_iter()
               .filter_map(|k| map.remove(&k).map(|slots| (k.1, slots)))
               .collect()
        })
       .unwrap_or_default();
    let notifications = App::get().notifications;
    for (ext_id, slots) in removed {
        for slot in slots {
            notifications.clear(progress_key(workspace_key, &ext_id, &slot));
        }
    }
}

fn effective_grants_for(
    extension: &Extension,
) -> (Vec<Permission>, NetworkPolicy, FilesystemPolicy) {
    let file_name = component_file_name(extension);
    let (grant, stored_prefs) = App::get().prefs.values.with_untracked(|values| {
        let g = values
           .extension_grants
           .get(&extension.manifest.id)
           .cloned()
           .filter(|r| r.file_name.is_empty() || r.file_name == file_name);
        let p = values.extension_preferences.get(&extension.manifest.id).cloned();
        (g, p)
    });
    let requested = extensions::requested_capabilities(&extension.manifest, stored_prefs.as_ref());
    let granted = grant
       .as_ref()
       .map(|g| g.permissions.clone())
       .unwrap_or_default();
    let (network, filesystem) = extensions::effective_policies(&requested, grant.as_ref());
    (granted, network, filesystem)
}

fn discover_and_install(mgr: ExtensionManager, fresh: bool) {
    mgr.reloading.set(true);
    let host = mgr.host.with_value(Host::clone);
    tasks::run(async move {
        let (found, broken) = zgui::reactive::blocking(move || {
            if fresh {
                host.stop_all();
                extensions::discover_fresh(&host, &folder(), &Cancellation::default())
            } else {
                extensions::discover(&host, &folder(), &Cancellation::default())
            }
        })
       .await;

        let previous_ids: Vec<String> = mgr.catalog.with_untracked(|cat| {
            cat.loaded
               .iter()
               .map(|ext| ext.manifest.id.clone())
               .collect()
        });
        for id in previous_ids {
            clear_extension_activities_all(mgr, &id);
            unregister_owner(&id);
        }
        mgr.running_services.update(HashSet::clear);

        for broken in &broken {
            log::warn!(
                target: "kirin::extension",
                "{} did not load: {}",
                broken.path.display(),
                broken.reason
            );
        }

        let disabled = App::get()
           .prefs
           .values
           .with_untracked(|values| values.disabled_extensions.clone());

        let loaded: Vec<Arc<Extension>> = found.into_iter().map(Arc::new).collect();
        for ext in &loaded {
            log::info!(
                target: "kirin::extension",
                "Loaded {} {} from {}",
                ext.manifest.id,
                ext.manifest.version,
                ext.path.display()
            );
            if !disabled.contains(&ext.manifest.id) {
                register_extension(mgr, Arc::clone(ext));
            }
        }

        let count = loaded.len();
        mgr.catalog.set(ExtensionCatalog {
            loaded: loaded.clone(),
            broken,
        });
        mgr.reloading.set(false);

        for ext in loaded {
            if !disabled.contains(&ext.manifest.id) && !needs_approval(&ext) {
                start_service_for_open_workspaces(mgr, ext);
            }
        }

        if fresh && let Some(workspace) = Workspaces::get().frontmost() {
            workspace
               .frame
               .toast(Tone::Info, tr!("extension-reloaded", count = count));
        }
    });
}

fn unregister_owner(id: &str) {
    let app = App::get();
    let owner = Owner::Extension(id.to_owned());
    app.commands.remove_owner(&owner);
    app.menus.remove_owner(&owner);
    app.panels.remove_owner(&owner);
}

fn register_extension(mgr: ExtensionManager, extension: Arc<Extension>) {
    let app = App::get();
    let host = mgr.host.with_value(Host::clone);
    let manifest = &extension.manifest;
    let owner = Owner::Extension(manifest.id.clone());

    for index in 0..manifest.commands.len() {
        register_command(
            owner.clone(),
            host.clone(),
            Arc::clone(&extension),
            index,
            mgr.running,
        );
    }

    let menu_contributions: Vec<MenuContribution> = manifest
       .menu_items
       .iter()
       .filter_map(|item| {
            let offered = manifest.commands.iter().find(|c| c.id == item.command)?;
            Some(MenuContribution {
                owner: owner.clone(),
                extension_name: manifest.name.clone(),
                command_id: format!("extension.{}.{}", manifest.id, offered.id),
                label: offered.label.clone(),
                place: item.place,
            })
        })
       .collect();
    if !menu_contributions.is_empty() {
        app.menus.extend(menu_contributions);
    }

    if !manifest.panels.is_empty() {
        crate::panels::extension_panel::register_panels(mgr, host, extension);
    }
}

fn requirements_for(applies_to: AppliesTo) -> &'static [Requirement] {
    match applies_to {
        AppliesTo::Always => &[],
        AppliesTo::Program => &[Requirement::Program],
        AppliesTo::Function => &[Requirement::InFunction],
        AppliesTo::Selection => &[Requirement::Selection],
    }
}

// Registers command `index` of `extension` as `extension.<extension ID>.<command ID>`.
fn register_command(
    owner: Owner,
    host: Host,
    extension: Arc<Extension>,
    index: usize,
    running: RwSignal<Option<Cancellation>, LocalStorage>,
) {
    let manifest = &extension.manifest;
    let offered = &manifest.commands[index];
    let command = Command {
        id: Cow::Owned(format!("extension.{}.{}", manifest.id, offered.id)),
        requires: requirements_for(offered.applies_to),
        target: Target::MainWindow,
        discards_edits: false,
        provided: Some(Arc::new(ProvidedText {
            label: tr!(
                "extension-command",
                extension = manifest.name.as_str(),
                command = offered.label.as_str()
            ),
            description: offered.description.clone(),
        })),
    };
    App::get().commands.register_owned(
        owner,
        &command,
        move |invocation| {
            if let Some(workspace) = Workspaces::get().workspace_untracked(invocation.window) {
                ask_then_run(
                    host.clone(),
                    workspace,
                    Arc::clone(&extension),
                    index,
                    invocation.clone(),
                    running,
                );
            }
        },
        move |_| match running.with(Option::is_some) {
            true => CommandState::disabled(tr!("extension-already-running")),
            false => CommandState::READY,
        },
    );
}

fn component_file_name(extension: &Extension) -> String {
    extension
       .path
       .file_name()
       .map(|name| name.to_string_lossy().into_owned())
       .unwrap_or_default()
}

// Asks the user to review and approve any ungranted permissions or WASI capabilities
// (fixed manifest hosts/sockets plus configured URL and directory preferences), then runs the
// command. A different `.wasm` file name claiming an already-granted ID is treated as unconfirmed
// so one file cannot silently impersonate another.
fn ask_then_run(
    host: Host,
    workspace: Workspace,
    extension: Arc<Extension>,
    index: usize,
    command_invocation: CommandInvocation,
    running: RwSignal<Option<Cancellation>, LocalStorage>,
) {
    let prefs = App::get().prefs;
    let manifest = &extension.manifest;
    let file_name = component_file_name(&extension);
    let (existing_grant, stored_prefs) = prefs.values.with_untracked(|values| {
        let grant = values.extension_grants.get(&manifest.id).cloned().filter(|r| {
            r.file_name.is_empty() || r.file_name == file_name
        });
        let ext_prefs = values.extension_preferences.get(&manifest.id).cloned();
        (grant, ext_prefs)
    });
    let requested = extensions::requested_capabilities(manifest, stored_prefs.as_ref());
    if !extensions::needs_approval(&requested, existing_grant.as_ref(), &file_name) {
        let granted = existing_grant
           .as_ref()
           .map(|g| g.permissions.clone())
           .unwrap_or_default();
        let (network, filesystem) =
            extensions::effective_policies(&requested, existing_grant.as_ref());
        start(
            host,
            workspace,
            &extension,
            index,
            command_invocation,
            granted,
            network,
            filesystem,
            running,
        );
        return;
    }

    let hash_changed = prefs.values.with_untracked(|v| {
        v.extension_grants
            .get(&manifest.id)
            .is_some_and(|g| !g.sha256.is_empty() && g.sha256 != extension.sha256)
    });
    let on_allow: std::rc::Rc<dyn Fn()> = {
        let host = host.clone();
        let extension = Arc::clone(&extension);
        let requested = requested.clone();
        let file_name = file_name.clone();
        let command_invocation = command_invocation.clone();
        std::rc::Rc::new(move || {
            let record = extensions::approve_grant(
                &requested,
                file_name.clone(),
                extension.sha256.clone(),
            );
            let id = extension.manifest.id.clone();
            let to_store = record.clone();
            prefs.edit(move |values| {
                values.extension_grants.insert(id, to_store);
            });
            if let Some(mgr) = manager() {
                start_service_for_open_workspaces(mgr, Arc::clone(&extension));
            }
            let (network, filesystem) =
                extensions::effective_policies(&requested, Some(&record));
            start(
                host.clone(),
                workspace,
                &extension,
                index,
                command_invocation.clone(),
                record.permissions,
                network,
                filesystem,
                running,
            );
        })
    };
    let command_label = manifest
        .commands
        .get(index)
        .map(|c| c.label.clone())
        .unwrap_or_default();
    workspace.frame.ask(
        crate::extension_permissions::build_approval_prompt(
            &extension,
            &requested,
            hash_changed,
            crate::extension_permissions::ApprovalContext::Command { command_label },
            on_allow,
            std::rc::Rc::new(|| {}),
        ),
    );
}

// Runs command `index` on a snapshot of the active program without marking the project busy, then
// commits staged edits onto the latest knowledge with conflict checking.
#[allow(clippy::too_many_arguments)]
fn start(
    host: Host,
    workspace: Workspace,
    extension: &Arc<Extension>,
    index: usize,
    command_invocation: CommandInvocation,
    granted: Vec<Permission>,
    network: NetworkPolicy,
    filesystem: FilesystemPolicy,
    running: RwSignal<Option<Cancellation>, LocalStorage>,
) {
    let app = App::get();
    let Some(context) = workspace.active_context() else {
        return;
    };
    let image = context.program.image.clone();
    let Some(snapshot) = crate::project::knowledge::snapshot(&image) else {
        workspace
           .frame
           .toast(Tone::Warning, tr!("extension-project-busy"));
        return;
    };
    if running.with_untracked(Option::is_some) {
        return;
    }
    let cancel = Cancellation::default();
    running.set(Some(cancel.clone()));
    let busy_ext_id = extension.manifest.id.clone();
    if let Some(mgr) = manager() {
        mgr.busy_extension.set(Some(busy_ext_id.clone()));
    }
    let label = extension.manifest.commands[index].label.clone();
    app.hub.set_progress(
        PROGRESS,
        Some(tr!("extension-running", command = label.as_str())),
    );

    let stored_prefs: Option<BTreeMap<String, serde_json::Value>> = app
       .prefs
       .values
       .with_untracked(|values| values.extension_preferences.get(&extension.manifest.id).cloned());

    // The worker writes the latest progress here, and the UI copies it into the status bar.
    let progress: Arc<Mutex<Option<String>>> = Arc::default();
    let (ui_report_tx, ui_report_rx) = mpsc::channel::<UiReport>();
    let invocation = build_invocation(&command_invocation, &context.selection);
    let extension = Arc::clone(extension);
    let reported = Arc::clone(&progress);
    let cancel_worker = cancel.clone();

    let (dialog_sender, dialog_runner) = crate::extension_dialogs::bridge();
    let dialog_task = tasks::run_with_reply(dialog_runner.drive(
        workspace.frame.window_id(),
        cancel.clone(),
    ));

    let shown = label.clone();
    let ext_id_poll = extension.manifest.id.clone();
    let poll = tasks::run_with_reply(async move {
        while running.with_untracked(Option::is_some) {
            if let Some(text) = progress.lock().expect("progress lock").clone() {
                App::get().hub.set_progress(
                    PROGRESS,
                    Some(tr!(
                        "extension-progress",
                        command = shown.as_str(),
                        progress = text
                    )),
                );
            }
            if let Some(mgr) = manager() {
                while let Ok(rep) = ui_report_rx.try_recv() {
                    apply_ui_report(mgr, workspace, &ext_id_poll, rep);
                }
            }
            tasks::sleep(Duration::from_millis(100)).await;
        }
        if let Some(mgr) = manager() {
            while let Ok(rep) = ui_report_rx.try_recv() {
                apply_ui_report(mgr, workspace, &ext_id_poll, rep);
            }
        }
    });

    let source_path = crate::panels::program::source(context.source);
    tasks::run(async move {
        let staged = zgui::reactive::blocking(move || {
            let command = &extension.manifest.commands[index];
            let mut answer_dialog =
                |req, cancel: &Cancellation| dialog_sender.answer(req, cancel);
            extensions::run_on_snapshot(
                &host,
                Run {
                    extension: &extension,
                    command,
                    invocation,
                    program: &context.program,
                    references: &context.references,
                    knowledge: &snapshot,
                    granted: &granted,
                    network,
                    filesystem,
                    preferences: stored_prefs.as_ref(),
                    storage_folder: None,
                    dialogs: Some(&mut answer_dialog),
                    source: source_path.as_deref(),
                },
                &cancel_worker,
                |report| record(&extension.manifest.id, report, &reported, &ui_report_tx),
            )
        })
       .await;
        let _ = dialog_task.await;

        let outcome: Result<Option<String>, RunError> = match staged {
            Ok(staged) => commit_to_project(&image, staged).await,
            Err(error) => Err(error),
        };

        running.set(None);
        if let Some(mgr) = manager() {
            mgr.busy_extension.set(None);
            let next_seq = mgr
               .panel_notice
               .with_untracked(|n| n.as_ref().map_or(1, |(seq, _, _)| seq.wrapping_add(1)));
            let notice = match &outcome {
                Ok(_) => PanelNotice::CommandFinished,
                Err(RunError::Cancelled) => PanelNotice::HostFailed(tr!("extension-cancelled")),
                Err(RunError::Failed(reason)) => PanelNotice::HostFailed(reason.clone()),
            };
            mgr.panel_notice.set(Some((next_seq, busy_ext_id, notice)));
        }
        let _ = poll.await;
        App::get().hub.set_progress(PROGRESS, None);
        let frame = workspace.frame;
        match outcome {
            Ok(Some(message)) => frame.toast(Tone::Info, message),
            Ok(None) => frame.toast(Tone::Info, tr!("extension-finished", command = label)),
            Err(RunError::Cancelled) => {}
            Err(RunError::Failed(reason)) => frame.toast(
                Tone::Error,
                tr!("extension-failed", command = label, reason = reason),
            ),
        }
    });
}

/// Commits staged edits from a snapshot extension command or panel callback onto the latest
/// project knowledge (with conflict checking) and persists user-scoped storage.
pub(crate) async fn commit_to_project(
    image: &str,
    staged: extensions::StagedRun,
) -> Result<Option<String>, RunError> {
    if staged.has_project_changes() {
        let Some(latest) = crate::project::knowledge::document(image) else {
            return Err(RunError::Failed(tr!("extension-project-busy")));
        };
        let committed = crate::project::knowledge::edit(image, move || {
            let res = extensions::commit_staged(&latest, staged);
            Ok(match res {
                Ok(Ran {
                    message,
                    knowledge: Some(edited),
                }) => (Arc::new(edited), Ok(message)),
                Ok(Ran {
                    message,
                    knowledge: None,
                }) => (latest, Ok(message)),
                Err(error) => (latest, Err(error)),
            })
        })
       .await;
        match committed {
            Ok(result) => result,
            Err(reason) => Err(RunError::Failed(reason)),
        }
    } else {
        zgui::reactive::blocking(move || {
            staged.storage.commit_user().map_err(RunError::Failed)?;
            Ok(staged.message)
        })
       .await
    }
}

// Resolves the extension `Invocation` from the desktop `CommandInvocation` and active selection.
fn build_invocation(command: &CommandInvocation, selection: &Selection) -> Invocation {
    let subject = command.subject.clone().unwrap_or_else(|| {
        match selection.byte_ranges() {
            Some(ranges) if !ranges.is_empty() => Subject::Selection(ranges),
            _ => Subject::Address(selection.location().virtual_address),
        }
    });
    Invocation {
        subject,
        source: command.source,
    }
}

fn log_report(id: &str, level: Level, text: &str) {
    let level = match level {
        Level::Debug => log::Level::Debug,
        Level::Info => log::Level::Info,
        Level::Warning => log::Level::Warn,
        Level::Error => log::Level::Error,
    };
    log::log!(target: "kirin::extension", level, "{id}: {text}");
}

fn format_progress(done: u64, total: u64, message: &str) -> String {
    if total == 0 {
        tr!("extension-progress-count", message = message, done = done)
    } else {
        tr!(
            "extension-progress-share",
            message = message,
            done = done,
            total = total
        )
    }
}

// Writes a log line of the extension `id` to Kirin's log, updates progress for the status bar,
// or forwards UI reports (progress slots, toasts, panel invalidations).
fn record(
    id: &str,
    report: Report,
    progress: &Mutex<Option<String>>,
    ui_tx: &mpsc::Sender<UiReport>,
) {
    match report {
        Report::Log { level, text } => log_report(id, level, &text),
        Report::Progress {
            done,
            total,
            message,
        } => {
            *progress.lock().expect("progress lock") = Some(format_progress(done, total, &message));
        }
        Report::ProgressSet {
            id: slot,
            message,
            done,
            total,
        } => {
            let _ = ui_tx.send(UiReport::ProgressSet {
                slot,
                message,
                done,
                total,
            });
        }
        Report::ProgressClear { id: slot } => {
            let _ = ui_tx.send(UiReport::ProgressClear { slot });
        }
        Report::Notify { tone, message } => {
            let _ = ui_tx.send(UiReport::Notify { tone, message });
        }
        Report::InvalidatePanel { panel } => {
            let _ = ui_tx.send(UiReport::InvalidatePanel { panel_id: (!panel.is_empty()).then_some(panel) });
        }
    }
}
