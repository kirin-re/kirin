//! Per-workspace background service types.

use serde::{Deserialize, Serialize};

/// When Kirin automatically starts an extension's workspace service.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "kebab-case")]
pub enum Activation {
    /// Never auto-start; start lazily on first command or panel open (default).
    #[default]
    OnDemand,
    /// Auto-start as soon as a workspace opens, including the welcome screen.
    OnWorkspaceOpen,
    /// Auto-start when a project/program is opened in a workspace.
    OnProgramOpen,
}

/// Optional workspace and program events a service may subscribe to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ServiceEvent {
    ProjectOpened,
    ProjectClosed,
    AnalysisCompleted,
    AnnotationsChanged,
    SelectionChanged,
}

/// Service activation and event subscription settings declared in the manifest.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ServiceConfig {
    pub activation: Activation,
    pub events: Vec<ServiceEvent>,
}

/// Event payload delivered to a running workspace service.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ServiceEventPayload {
    ProjectOpened,
    ProjectClosed,
    AnalysisCompleted,
    AnnotationsChanged,
    SelectionChanged(u64),
}
