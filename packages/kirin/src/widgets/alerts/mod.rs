//! Alerts in strips and the Notification Center.
//!
//! Strips and notifications both take a [`Tone`].
//!
//! - **Strips** appear above content. Workspace banners use them for import progress, import
//!   failures, and problems with the layout or session. Panels use them for compact notices. A
//!   strip is shown until its condition ends or the user dismisses it.
//! - **Notification Center** unifies transient notices and active progress items, sharing one
//!   card component between the floating toast overlay and the Notification Center flyout.

mod card;
mod notifications;
mod strip;

pub use card::{NotificationCardProps, NotificationSurface, NotificationToasterProps};
pub use notifications::{NotificationCenter, NotificationKey, NotificationKind};
pub use strip::{AlertStripProps, Density};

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
    /// Returns the `data-tone` attribute value. Strips and notification cards use it to choose
    /// their colors.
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
}
