//! Alerts in strips, toasts, and the status bar.
//!
//! Kirin shows alerts in strips, toasts, and the status bar. Strips and toasts both take a
//! [`Tone`].
//!
//! - **Strips** appear above content. Workspace banners use them for import progress, import
//!   failures, and problems with the layout or session. Panels use them for compact notices. A
//!   strip is shown until its condition ends or the user dismisses it.
//! - **Toasts** show that something the user asked for cannot happen right now. They hide
//!   themselves.
//! - **The status bar** shows only ambient state (background analysis and running tasks, for
//!   example). It never shows errors, because they would be easy to miss there.

mod strip;
mod toasts;

pub use strip::{AlertStripProps, Density};
pub use toasts::Toasts;

use zgui_ui::toast::ToastKind;

use crate::widgets::icons;

/// Tone of an alert. The icon and colors of the alert depend on the tone.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tone {
    /// Work in progress, drawn with a spinner.
    Progress,
    Info,
    Warning,
    Error,
}

impl Tone {
    /// Returns the `data-tone` attribute value. Strips use it to choose their colors.
    pub const fn key(self) -> &'static str {
        match self {
            Self::Progress => "progress",
            Self::Info => "info",
            Self::Warning => "warning",
            Self::Error => "error",
        }
    }

    /// Returns the icon that marks an alert of this tone.
    pub const fn icon(self) -> &'static str {
        match self {
            Self::Progress => icons::LOADER_CIRCLE,
            Self::Info => icons::INFO,
            Self::Warning => icons::TRIANGLE_ALERT,
            Self::Error => icons::CIRCLE_X,
        }
    }

    /// Returns the toast kind that shows an alert of this tone.
    pub const fn toast_kind(self) -> ToastKind {
        match self {
            Self::Progress => ToastKind::Loading,
            Self::Info => ToastKind::Info,
            Self::Warning => ToastKind::Warning,
            Self::Error => ToastKind::Error,
        }
    }
}
