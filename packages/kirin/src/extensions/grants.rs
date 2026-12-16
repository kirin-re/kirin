//! Extension permission grants, approval prompts, and preference updates.

use std::sync::Arc;

use kirin_app::extensions::{
    self, Cancellation, Extension, FilesystemPolicy, Host, NetworkPolicy, Permission,
};
use zgui::prelude::*;

use crate::state::hub::WindowKey;
use crate::state::{App, tasks};
use crate::widgets::dialogs::{Prompt, show_prompt};
use crate::workspace::dock::workspaces::Workspaces;

use super::services::{start_service_for_open_workspaces, stop_service};
use super::{ExtensionManager, manager, permissions, register_extension, unregister_owner};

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

/// Enables or disables the extension with `id` immediately, updating preferences and registries.
///
/// When enabling an extension that requires permission or capability approval, Kirin prompts the
/// user over `window` (or the frontmost workspace window if `None`) before enabling it and
/// starting any declared background service.
pub fn set_enabled(id: &str, enabled: bool, window: Option<WindowId>) {
    let Some(mgr) = manager() else { return };
    let extension = mgr
        .catalog
        .with_untracked(|cat| cat.loaded.iter().find(|e| e.manifest.id == id).cloned());

    if enabled {
        if let Some(ext) = extension {
            if needs_approval(&ext) {
                let target = window.or_else(|| {
                    Workspaces::get()
                        .frontmost()
                        .and_then(|workspace| workspace.frame.window_id())
                });
                let _ = show_prompt(target, enable_approval_prompt(mgr, ext));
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
    permissions::build_approval_prompt(
        &extension,
        &requested,
        hash_changed,
        permissions::ApprovalContext::Enable,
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
        let requested =
            extensions::requested_capabilities(&extension.manifest, stored_prefs.as_ref());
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
    let Some(extension) = mgr.catalog.with_untracked(|cat| {
        cat.loaded
            .iter()
            .find(|e| e.manifest.id == extension_id)
            .cloned()
    }) else {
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

pub(super) fn effective_grants_for(
    extension: &Extension,
) -> (Vec<Permission>, NetworkPolicy, FilesystemPolicy) {
    let file_name = component_file_name(extension);
    let (grant, stored_prefs) = App::get().prefs.values.with_untracked(|values| {
        let g = values
            .extension_grants
            .get(&extension.manifest.id)
            .cloned()
            .filter(|r| r.file_name.is_empty() || r.file_name == file_name);
        let p = values
            .extension_preferences
            .get(&extension.manifest.id)
            .cloned();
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

pub(super) fn component_file_name(extension: &Extension) -> String {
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
