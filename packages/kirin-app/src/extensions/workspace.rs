//! Workspace project control service.

use crate::extensions::session::Session;
use kirin_extension_protocol::{CallError, Permission, ProjectState, workspace as proto};

/// Workspace request delegated from an extension session to the desktop/front-end layer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WorkspaceRequest {
    State,
    OpenProject {
        path: String,
    },
    CreateProject {
        binary_path: String,
        project_path: Option<String>,
    },
}

/// Handles `workspace` interface calls from an extension against the owning workspace.
pub type WorkspaceHandler<'a> = &'a mut dyn FnMut(WorkspaceRequest) -> proto::Return;

impl<'a> Session<'a> {
    pub(crate) fn answer_workspace(&mut self, call: proto::Call) -> proto::Return {
        match call {
            proto::Call::State => {
                if let Some(handler) = self.workspace.as_deref_mut() {
                    handler(WorkspaceRequest::State)
                } else {
                    proto::Return::State(ProjectState {
                        workspace_id: 0,
                        open: true,
                        name: Some(self.program.name.clone()),
                    })
                }
            }
            proto::Call::OpenProject { path } => {
                if !self.has_permission(Permission::ManageProjects) {
                    return proto::Return::Opened(Err(CallError::Denied(
                        Permission::ManageProjects,
                    )));
                }
                if path.trim().is_empty() {
                    return proto::Return::Opened(Err(CallError::Invalid(
                        "project path must not be empty".into(),
                    )));
                }
                if let Some(handler) = self.workspace.as_deref_mut() {
                    handler(WorkspaceRequest::OpenProject { path })
                } else {
                    proto::Return::Opened(Err(CallError::Invalid(
                        "workspace control is not available in this session".into(),
                    )))
                }
            }
            proto::Call::CreateProject {
                binary_path,
                project_path,
            } => {
                if !self.has_permission(Permission::ManageProjects) {
                    return proto::Return::Opened(Err(CallError::Denied(
                        Permission::ManageProjects,
                    )));
                }
                if binary_path.trim().is_empty() {
                    return proto::Return::Opened(Err(CallError::Invalid(
                        "binary path must not be empty".into(),
                    )));
                }
                if let Some(handler) = self.workspace.as_deref_mut() {
                    handler(WorkspaceRequest::CreateProject {
                        binary_path,
                        project_path,
                    })
                } else {
                    proto::Return::Opened(Err(CallError::Invalid(
                        "workspace control is not available in this session".into(),
                    )))
                }
            }
        }
    }
}
