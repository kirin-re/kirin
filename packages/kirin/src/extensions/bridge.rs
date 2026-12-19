//! Workspace-bridge RPC handling for background extension services.

use std::path::PathBuf;
use std::sync::mpsc;
use std::time::Duration;

use kirin_app::extensions::{
    CallError, Cancellation, OpenedProject, Permission, ProjectState, Report, WorkspaceRequest,
    protocol as proto,
};

use crate::state::hub::WindowKey;
use crate::state::tasks;
use crate::workspace::frame::Workspace;

use super::UiReport;
use super::commands::log_report;

pub(super) struct PendingWorkspaceCall {
    request: WorkspaceRequest,
    reply: mpsc::SyncSender<proto::workspace::Return>,
}

pub(super) fn answer_service_call(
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

pub(super) fn default_no_program_return() -> proto::Return {
    proto::Return::Transactions(proto::transactions::Return::Ack(Err(CallError::NoProgram)))
}

pub(super) async fn drive_workspace_calls(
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
                .active_context_untracked()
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
                crate::workspace::session::projects::open_project(workspace, path_buf);
                proto::workspace::Return::Opened(Ok(OpenedProject {
                    same_workspace: true,
                    workspace_id: workspace.key,
                }))
            } else {
                let new_ws = crate::workspace::session::startup::open_window(None);
                let new_key = new_ws.key;
                crate::workspace::session::projects::open_project(new_ws, path_buf);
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
                crate::workspace::session::import::run(workspace, path_buf, None);
                proto::workspace::Return::Opened(Ok(OpenedProject {
                    same_workspace: true,
                    workspace_id: workspace.key,
                }))
            } else {
                let new_ws = crate::workspace::session::startup::open_window(None);
                let new_key = new_ws.key;
                crate::workspace::session::import::run(new_ws, path_buf, None);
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
            let _ = tx.send(UiReport::InvalidatePanel {
                panel_id: (!panel.is_empty()).then_some(panel),
            });
        }
    }
}
