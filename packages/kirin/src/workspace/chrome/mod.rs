//! Window chrome around the dock.
//!
//! It consists of the title bar with its menubar and window buttons, banners below the title bar,
//! and the status bar.

mod banners;
mod notifications;
mod status;
mod title_bar;

pub use banners::BannersProps;
pub use status::StatusBarProps;
pub use title_bar::TitleBarProps;

use zgui::prelude::*;
use zgui::reactive::RenderEffect;

use crate::workspace::frame::Frame;

/// Installs the chrome style sheet once per window.
pub fn install_sheet() {
    install_stylesheet("kirin-shell", include_str!("shell.css"));
}

/// Updates `frame.size` when the window resizes, as long as the returned effect lives.
pub fn attach_window(frame: Frame, window: &WindowHandle) -> RenderEffect<()> {
    let size = window.size();
    RenderEffect::new(move |_| {
        let size = size.get();
        let size = (size.width.0, size.height.0);
        if frame.size.get_untracked() != size {
            frame.size.set(size);
        }
    })
}
