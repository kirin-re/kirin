//! Extension command registration, permission prompting, execution, and project commits.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use kirin_app::commands::{Command, ProvidedText, Requirement, Target};
use kirin_app::extensions::{
    self, AppliesTo, Cancellation, Extension, FilesystemPolicy, Host, Invocation, Level,
    NetworkPolicy, Permission, Ran, Report, Run, RunError, Subject,
};
use kirin_core::Selection;
use zgui::prelude::*;

use crate::state::commands::{CommandState, Invocation as CommandInvocation};
use crate::state::owner::Owner;
use crate::state::{App, tasks};
use crate::widgets::notifications::Tone;
use crate::workspace::dock::workspaces::Workspaces;
use crate::workspace::frame::Workspace;

use super::grants::component_file_name;
use super::services::{apply_ui_report, start_service_for_open_workspaces};
use super::{PROGRESS, PanelNotice, UiReport, dialogs, manager, permissions};

fn requirements_for(applies_to: AppliesTo) -> &'static [Requirement] {
    match applies_to {
        AppliesTo::Always => &[],
        AppliesTo::Program => &[Requirement::Program],
        AppliesTo::Function => &[Requirement::InFunction],
        AppliesTo::Selection => &[Requirement::Selection],
    }
}

// Registers command `index` of `extension` as `extension.<extension ID>.<command ID>`.
pub(super) fn register_command(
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
        let grant = values
            .extension_grants
            .get(&manifest.id)
            .cloned()
            .filter(|r| r.file_name.is_empty() || r.file_name == file_name);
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
            let record =
                extensions::approve_grant(&requested, file_name.clone(), extension.sha256.clone());
            let id = extension.manifest.id.clone();
            let to_store = record.clone();
            prefs.edit(move |values| {
                values.extension_grants.insert(id, to_store);
            });
            if let Some(mgr) = manager() {
                start_service_for_open_workspaces(mgr, Arc::clone(&extension));
            }
            let (network, filesystem) = extensions::effective_policies(&requested, Some(&record));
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
    workspace.frame.ask(permissions::build_approval_prompt(
        &extension,
        &requested,
        hash_changed,
        permissions::ApprovalContext::Command { command_label },
        on_allow,
        std::rc::Rc::new(|| {}),
    ));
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
    let Some(context) = workspace.active_context_untracked() else {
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

    let stored_prefs: Option<BTreeMap<String, serde_json::Value>> =
        app.prefs.values.with_untracked(|values| {
            values
                .extension_preferences
                .get(&extension.manifest.id)
                .cloned()
        });

    // The worker writes the latest progress here, and the UI copies it into the status bar.
    let progress: Arc<Mutex<Option<String>>> = Arc::default();
    let (ui_report_tx, ui_report_rx) = mpsc::channel::<UiReport>();
    let invocation = build_invocation(&command_invocation, &context.selection);
    let extension = Arc::clone(extension);
    let reported = Arc::clone(&progress);
    let cancel_worker = cancel.clone();

    let (dialog_sender, dialog_runner) = dialogs::bridge();
    let dialog_task =
        tasks::run_with_reply(dialog_runner.drive(workspace.frame.window_id(), cancel.clone()));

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
            let mut answer_dialog = |req, cancel: &Cancellation| dialog_sender.answer(req, cancel);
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
    let subject = command
        .subject
        .clone()
        .unwrap_or_else(|| match selection.byte_ranges() {
            Some(ranges) if !ranges.is_empty() => Subject::Selection(ranges),
            _ => Subject::Address(selection.location().virtual_address),
        });
    Invocation {
        subject,
        source: command.source,
    }
}

pub(super) fn log_report(id: &str, level: Level, text: &str) {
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
            let _ = ui_tx.send(UiReport::InvalidatePanel {
                panel_id: (!panel.is_empty()).then_some(panel),
            });
        }
    }
}
