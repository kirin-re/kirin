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

pub mod dialogs;
pub mod fields;
pub mod permissions;
pub mod ui;

mod bridge;
mod commands;
mod grants;
mod services;

pub(crate) use bridge::forward_report;
pub(crate) use commands::commit_to_project;
pub(crate) use grants::needs_approval;
pub use grants::{revoke_approval, set_enabled, set_extension_preference};
pub(crate) use services::{apply_ui_report, is_service_running};
pub use services::{on_program_opened, on_workspace_closed, on_workspace_opened};

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use kirin_app::commands as app_commands;
use kirin_app::extensions::{
    self, Broken, Cancellation, Extension, Host, NotificationTone, folder,
};
use zgui::prelude::*;

use crate::state::commands::CommandState;
use crate::state::hub::WindowKey;
use crate::state::menus::MenuContribution;
use crate::state::owner::Owner;
use crate::state::{App, tasks};
use crate::widgets::notifications::Tone;
use crate::workspace::dock::workspaces::Workspaces;

use commands::register_command;
use grants::needs_approval as extension_needs_approval;
use services::{clear_extension_activities_all, start_service_for_open_workspaces, stop_service};

pub(super) const PROGRESS: u64 = u64::MAX - 2;

/// Maximum status-bar progress slots per extension per workspace.
pub(super) const MAX_PROGRESS_SLOTS: usize = 4;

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
    ProgressSet {
        slot: String,
        message: String,
        done: u64,
        total: u64,
    },
    ProgressClear {
        slot: String,
    },
    Notify {
        tone: NotificationTone,
        message: String,
    },
    InvalidatePanel {
        panel_id: Option<String>,
    },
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
        &app_commands::CANCEL_EXTENSION,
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
        &app_commands::RELOAD_EXTENSIONS,
        move |_| reload_all(),
        move |_| match mgr.reloading.get() {
            true => CommandState::disabled(tr!("extension-reloading")),
            false => CommandState::READY,
        },
    );

    app.commands
        .register(&app_commands::MANAGE_EXTENSIONS, move |_| {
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
                if !extension_needs_approval(&ext) {
                    start_service_for_open_workspaces(mgr, ext);
                }
            }
        }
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
            if !disabled.contains(&ext.manifest.id) && !extension_needs_approval(&ext) {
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

pub(super) fn unregister_owner(id: &str) {
    let app = App::get();
    let owner = Owner::Extension(id.to_owned());
    app.commands.remove_owner(&owner);
    app.menus.remove_owner(&owner);
    app.panels.remove_owner(&owner);
}

pub(super) fn register_extension(mgr: ExtensionManager, extension: Arc<Extension>) {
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
        crate::panels::extension::register_panels(mgr, host, extension);
    }
}
