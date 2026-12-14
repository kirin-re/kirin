//! Shared types across extension API interfaces.

use serde::{Deserialize, Serialize};

/// Capability that an extension declares in its manifest and the user grants at enable time.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Permission {
    /// Changing names, comments, and other knowledge of the project.
    EditProject,
    /// Auto-starting a per-workspace background service and subscribing to events.
    RunInBackground,
    /// Opening, creating, and importing projects from files on disk.
    ManageProjects,
}

/// Reason a host call failed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CallError {
    /// The call needs a permission that the user has not granted.
    Denied(Permission),
    /// An argument is out of range or malformed. The text explains which.
    Invalid(String),
    /// The workspace has no project open (for example, it is on the welcome screen).
    NoProgram,
}
