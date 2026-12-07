//! Alerts in strips, toasts and the status bar, which all use the same tones.
//!
//! - **Strips** sit above content. They are used for workspace banners, such as import progress,
//!   import failures and problems with the layout or session, and for compact notices in panels. A
//!   strip stays until its condition ends or the user dismisses it.
//! - **Toasts** report that something the user asked for could not happen right now. They hide by
//!   themselves.
//! - **The status bar** only shows ambient state, such as background analysis and running tasks. It
//!   never shows errors, which would be easy to miss there.

mod strip;
mod toasts;

pub use strip::{AlertStripProps, Density};
pub use toasts::Toasts;

use zgui_ui::toast::ToastKind;

use crate::widgets::icons;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tone {
    /// Work in progress. Shows a spinner.
    Progress,
    Info,
    Warning,
    Error,
}

impl Tone {
    /// Returns the attribute value that strips select their colors by.
    pub const fn key(self) -> &'static str {
        match self {
            Self::Progress => "progress",
            Self::Info => "info",
            Self::Warning => "warning",
            Self::Error => "error",
        }
    }

    pub const fn icon(self) -> &'static str {
        match self {
            Self::Progress => icons::LOADER_CIRCLE,
            Self::Info => icons::INFO,
            Self::Warning => icons::TRIANGLE_ALERT,
            Self::Error => icons::CIRCLE_X,
        }
    }

    pub const fn toast_kind(self) -> ToastKind {
        match self {
            Self::Progress => ToastKind::Loading,
            Self::Info => ToastKind::Info,
            Self::Warning => ToastKind::Warning,
            Self::Error => ToastKind::Error,
        }
    }
}
