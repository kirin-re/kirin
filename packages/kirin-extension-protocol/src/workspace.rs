//! Workspace project control calls.

use crate::common::CallError;
use serde::{Deserialize, Serialize};

/// Information about the workspace's current project state.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectState {
    /// Opaque session-local ID of this workspace.
    pub workspace_id: u64,
    pub open: bool,
    pub name: Option<String>,
}

/// Outcome of opening or creating a project.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenedProject {
    /// True if opened in the calling workspace (welcome screen -> project);
    /// false if Kirin opened a new workspace window.
    pub same_workspace: bool,
    /// Opaque session-local ID of the workspace that opened the project.
    pub workspace_id: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Call {
    State,
    OpenProject {
        path: String,
    },
    CreateProject {
        binary_path: String,
        project_path: Option<String>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Return {
    State(ProjectState),
    Opened(Result<OpenedProject, CallError>),
}
