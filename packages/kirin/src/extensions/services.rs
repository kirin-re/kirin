//! Background extension service lifecycle, event dispatch, and status-bar progress.

use std::collections::HashSet;
use std::sync::{Arc, mpsc};
use std::time::Duration;

use kirin_app::extensions::{
    Activation, Cancellation, Extension, Host, NotificationTone, Permission, Report, ServiceEvent,
    ServiceEventPayload,
};
use zgui::prelude::*;

use crate::state::hub::WindowKey;
use crate::state::{App, tasks};
use crate::widgets::notifications::Tone;
use crate::workspace::dock::workspaces::Workspaces;
use crate::workspace::frame::Workspace;

use super::bridge::{
    PendingWorkspaceCall, answer_service_call, default_no_program_return, drive_workspace_calls,
    forward_report,
};
use super::commands::log_report;
use super::grants::{effective_grants_for, needs_approval};
use super::{ExtensionManager, MAX_PROGRESS_SLOTS, PanelNotice, UiReport, manager};

/// Returns `true` if `extension_id` currently has a background service running in any workspace.
pub(crate) fn is_service_running(extension_id: &str) -> bool {
    let Some(mgr) = manager() else { return false };
    mgr.running_services
        .with(|set| set.iter().any(|(_, id)| id == extension_id))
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
pub(super) fn stop_service(extension_id: &str) {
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
    let Some(extension) = mgr.catalog.with_untracked(|cat| {
        cat.loaded
            .iter()
            .find(|e| e.manifest.id == extension_id)
            .cloned()
    }) else {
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

pub(super) fn start_service_for_open_workspaces(mgr: ExtensionManager, extension: Arc<Extension>) {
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

pub(super) fn start_service_in_workspace(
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
    if mgr
        .running_services
        .with_untracked(|set| set.contains(&key))
    {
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

pub(super) fn extension_display_name(mgr: ExtensionManager, ext_id: &str) -> String {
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
        UiReport::ProgressSet {
            slot,
            message,
            done,
            total,
        } => {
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
            Vec::new(),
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

pub(super) fn clear_extension_activities_all(mgr: ExtensionManager, ext_id: &str) {
    let removed: Vec<(WindowKey, HashSet<String>)> = mgr
        .progress_slots
        .try_update_value(|map| {
            let keys: Vec<_> = map.keys().filter(|(_, id)| id == ext_id).cloned().collect();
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
