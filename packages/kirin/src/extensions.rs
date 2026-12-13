//! Extension management, command/menu registration, and execution in the desktop (RFC 0006–0012).
//!
//! At startup, Kirin reads the manifests of the extensions in the extensions folder on a worker
//! (reusing cached manifests for unchanged components) and registers every enabled extension's
//! commands and menu items under [`Owner::Extension`].
//!
//! Extensions can be enabled, disabled, reloaded (bypassing the manifest cache and restarting any
//! resident host), or removed without restarting Kirin. Running a command executes on a worker
//! against a snapshot without blocking the project, and commits staged edits onto the latest
//! knowledge with conflict checking (RFC 0007).

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use kirin_app::commands::{self, Command, ProvidedText, Requirement, Target};
use kirin_app::extensions::{
    self, AppliesTo, Broken, Cancellation, Extension, Host, Invocation, Level,
    Permission, Ran, Report, Run, RunError, Subject, folder,
};
use kirin_app::preferences::ExtensionGrant;
use kirin_core::Selection;
use zgui::prelude::*;

use crate::state::App;
use crate::state::commands::{CommandState, Invocation as CommandInvocation};
use crate::state::menus::MenuContribution;
use crate::state::owner::Owner;
use crate::state::tasks;
use crate::widgets::alerts::Tone;
use crate::workspace::frame::Workspace;
use crate::workspace::prompt::{Choice, Emphasis, Prompt};
use crate::workspace::workspaces::Workspaces;

/// Activity owner of the running extension command in the status bar.
const ACTIVITY: u64 = u64::MAX - 2;

/// Snapshot of discovered extensions shown in the Extensions management window (RFC 0010).
#[derive(Clone, Default)]
pub struct ExtensionCatalog {
    pub loaded: Vec<Arc<Extension>>,
    pub broken: Vec<Broken>,
}

/// Notification broadcast to open panels of an extension when a command finishes or fails.
#[derive(Clone, Debug)]
pub enum PanelNotice {
    /// A command of the extension completed cleanly; panels should refresh.
    CommandFinished,
    /// A command on the extension's host was cancelled or crashed; panels should show Reload.
    HostFailed(String),
}

/// Shared handles for extension discovery, reloading, and running.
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
/// resident hosts (RFC 0010).
pub fn reload_all() {
    let Some(mgr) = manager() else { return };
    if mgr.reloading.get_untracked() {
        return;
    }
    discover_and_install(mgr, true);
}

/// Reloads a single extension file from disk, bypassing the manifest cache and replacing its
/// commands and menu items in place (RFC 0010).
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
            unregister_owner(&id);
        }
        if let Ok(ext) = result {
            let ext = Arc::new(ext);
            let disabled = App::get()
                .prefs
                .values
                .with_untracked(|v| v.disabled_extensions.contains(&ext.manifest.id));
            if !disabled {
                register_extension(mgr, ext);
            }
        }
    });
}

/// Enables or disables the extension with `id` immediately, updating preferences and registries.
pub fn set_enabled(id: &str, enabled: bool) {
    let Some(mgr) = manager() else { return };
    let owned_id = id.to_owned();
    App::get().prefs.edit(move |values| {
        if enabled {
            values.disabled_extensions.remove(&owned_id);
        } else {
            values.disabled_extensions.insert(owned_id);
        }
    });

    let extension = mgr
        .catalog
        .with_untracked(|cat| cat.loaded.iter().find(|e| e.manifest.id == id).cloned());
    if enabled {
        if let Some(ext) = extension {
            unregister_owner(id);
            register_extension(mgr, ext);
        }
    } else {
        unregister_owner(id);
        if let Some(ext) = extension {
            let host = mgr.host.with_value(Host::clone);
            let path = ext.path.clone();
            tasks::run(async move {
                zgui::reactive::blocking(move || host.stop(&path)).await;
            });
        }
    }
}

/// Grants or revokes `permission` for the extension `extension`.
pub fn set_permission(extension: &Extension, permission: Permission, granted: bool) {
    let id = extension.manifest.id.clone();
    let file_name = component_file_name(extension);
    let sha256 = extension.sha256.clone();
    App::get().prefs.edit(move |values| {
        let entry = values.extension_grants.entry(id).or_default();
        if granted {
            if !entry.permissions.contains(&permission) {
                entry.permissions.push(permission);
                entry.permissions.sort();
            }
            entry.file_name = file_name;
            entry.sha256 = sha256;
        } else {
            entry.permissions.retain(|p| *p != permission);
        }
    });
}

/// Clears the user-scoped storage of extension `id` (RFC 0010, RFC 0012).
pub fn clear_storage(id: &str) -> Result<(), String> {
    extensions::clear_user_storage(&folder(), id).map_err(|e| e.to_string())
}

/// Removes an installed extension `.wasm` file from disk and unregisters all its contributions.
pub fn remove_extension(path: PathBuf, id: Option<String>) -> Result<(), String> {
    if let Some(ref id) = id {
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
            unregister_owner(&id);
        }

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
        mgr.catalog.set(ExtensionCatalog { loaded, broken });
        mgr.reloading.set(false);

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

// Asks for the permissions that the extension declares and that the user has not granted, then
// runs the command. A different `.wasm` file name claiming an already-granted ID is treated as
// unconfirmed so one file cannot silently impersonate another.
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
    let granted: Vec<Permission> = prefs.values.with_untracked(|values| {
        match values.extension_grants.get(&manifest.id) {
            Some(record) if record.file_name.is_empty() || record.file_name == file_name => {
                record.permissions.clone()
            }
            _ => Vec::new(),
        }
    });
    let missing: Vec<Permission> = manifest
        .permissions
        .iter()
        .copied()
        .filter(|permission| !granted.contains(permission))
        .collect();
    if missing.is_empty() {
        start(
            host,
            workspace,
            &extension,
            index,
            command_invocation,
            granted,
            running,
        );
        return;
    }
    let list = missing
        .iter()
        .map(|permission| permission_text(*permission))
        .collect::<Vec<_>>()
        .join(", ");
    let choice = |label: String, emphasis: Emphasis, allow: bool| {
        let host = host.clone();
        let extension = Arc::clone(&extension);
        let granted = granted.clone();
        let missing = missing.clone();
        let file_name = file_name.clone();
        let command_invocation = command_invocation.clone();
        Choice {
            label,
            emphasis,
            run: std::rc::Rc::new(move || {
                let mut granted = granted.clone();
                if allow {
                    granted.extend(missing.iter().copied());
                    granted.sort();
                    granted.dedup();
                    let id = extension.manifest.id.clone();
                    let record = ExtensionGrant {
                        permissions: granted.clone(),
                        file_name: file_name.clone(),
                        sha256: extension.sha256.clone(),
                    };
                    prefs.edit(move |values| {
                        values.extension_grants.insert(id, record);
                    });
                }
                start(
                    host.clone(),
                    workspace,
                    &extension,
                    index,
                    command_invocation.clone(),
                    granted,
                    running,
                );
            }),
        }
    };
    workspace.frame.ask(Prompt {
        title: tr!(
            "extension-permission-title",
            extension = manifest.name.as_str()
        ),
        description: tr!(
            "extension-permission-description",
            extension = manifest.name.as_str(),
            permissions = list
        ),
        choices: vec![
            choice(tr!("extension-permission-deny"), Emphasis::Secondary, false),
            choice(tr!("extension-permission-allow"), Emphasis::Primary, true),
        ],
        dismiss: None,
    });
}

pub(crate) fn permission_text(permission: Permission) -> String {
    match permission {
        Permission::EditProject => tr!("extension-permission-edit-project"),
    }
}

// Runs command `index` on a snapshot of the active program without marking the project busy, then
// commits staged edits onto the latest knowledge with conflict checking (RFC 0007).
fn start(
    host: Host,
    workspace: Workspace,
    extension: &Arc<Extension>,
    index: usize,
    command_invocation: CommandInvocation,
    granted: Vec<Permission>,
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
    app.hub.set_activity(
        ACTIVITY,
        Some(tr!("extension-running", command = label.as_str())),
    );

    let stored_prefs: Option<BTreeMap<String, serde_json::Value>> = app
        .prefs
        .values
        .with_untracked(|values| values.extension_preferences.get(&extension.manifest.id).cloned());

    // The worker writes the latest progress here, and the UI copies it into the status bar.
    let progress: Arc<Mutex<Option<String>>> = Arc::default();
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
    let poll = tasks::run_with_reply(async move {
        while running.with_untracked(Option::is_some) {
            if let Some(text) = progress.lock().expect("progress lock").clone() {
                App::get().hub.set_activity(
                    ACTIVITY,
                    Some(tr!(
                        "extension-progress",
                        command = shown.as_str(),
                        progress = text
                    )),
                );
            }
            tasks::sleep(Duration::from_millis(200)).await;
        }
    });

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
                    preferences: stored_prefs.as_ref(),
                    storage_folder: None,
                    dialogs: Some(&mut answer_dialog),
                },
                &cancel_worker,
                |report| record(&extension.manifest.id, report, &reported),
            )
        })
        .await;
        let _ = dialog_task.await;

        let outcome: Result<Option<String>, RunError> = match staged {
            Ok(staged) if staged.has_project_changes() => {
                match crate::project::knowledge::document(&image) {
                    Some(latest) => {
                        let committed = crate::project::knowledge::edit(&image, move || {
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
                    }
                    None => Err(RunError::Failed(tr!("extension-project-busy"))),
                }
            }
            Ok(staged) => {
                // Only user storage (or no edits) — commit user storage without touching project.
                zgui::reactive::blocking(move || {
                    staged.storage.commit_user().map_err(RunError::Failed)?;
                    Ok(staged.message)
                })
                .await
            }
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
        App::get().hub.set_activity(ACTIVITY, None);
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

// Writes a log line of the extension `id` to Kirin's log, or keeps its progress for the status
// bar.
fn record(id: &str, report: Report, progress: &Mutex<Option<String>>) {
    match report {
        Report::Log { level, text } => {
            let level = match level {
                Level::Debug => log::Level::Debug,
                Level::Info => log::Level::Info,
                Level::Warning => log::Level::Warn,
                Level::Error => log::Level::Error,
            };
            log::log!(target: "kirin::extension", level, "{id}: {text}");
        }
        Report::Progress {
            done,
            total,
            message,
        } => {
            let text = if total == 0 {
                tr!("extension-progress-count", message = message, done = done)
            } else {
                tr!(
                    "extension-progress-share",
                    message = message,
                    done = done,
                    total = total
                )
            };
            *progress.lock().expect("progress lock") = Some(text);
        }
    }
}
