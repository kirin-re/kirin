//! Workspace Notification Center types.

use serde::{Deserialize, Serialize};

/// Severity/tone of a notice shown in the Notification Center.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum NotificationTone {
    Info,
    Warning,
    Error,
}
