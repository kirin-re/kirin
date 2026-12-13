//! Dockable extension panel types (RFC 0011).

use serde::{Deserialize, Serialize};

/// Initial logical pixel size for a detached panel window.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowSize {
    pub width: u32,
    pub height: u32,
}

/// Where an extension panel opens the first time.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PanelPlacement {
    Left,
    Right,
    Bottom,
    Center,
    Detached(WindowSize),
}

/// Controls how open instances of an extension panel are keyed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PanelScope {
    ProgramView,
    Application,
}

/// Panel declared in an extension's manifest.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Panel {
    /// Local panel ID within the extension, such as `findings`.
    pub id: String,
    /// Tab title of the panel.
    pub title: String,
    /// Where the panel opens the first time.
    pub placement: PanelPlacement,
    /// Whether the panel is scoped per program view or once per application.
    pub scope: PanelScope,
    /// If true, Kirin sends `PanelEvent::CursorMoved` when the active program view's cursor moves.
    pub follows_cursor: bool,
}

/// Event delivered to an open extension panel.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PanelEvent {
    Button(String),
    TextChanged { key: String, value: String },
    NumberChanged { key: String, value: i64 },
    CheckboxChanged { key: String, checked: bool },
    ChoiceChanged { key: String, value: String },
    CursorMoved(Option<u64>),
    Refresh,
}
