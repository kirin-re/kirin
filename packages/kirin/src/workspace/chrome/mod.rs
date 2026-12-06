//! Window chrome around the dock.
//!
//! This includes the title bar with its menubar and window buttons, the banners below it and the
//! status bar.

mod activity;
mod banners;
mod status;
mod title_bar;

pub use banners::BannersProps;
pub use status::StatusBarProps;
pub use title_bar::TitleBarProps;

use crate::state::App;
use zgui::prelude::*;
use zgui::reactive::RenderEffect;

use crate::workspace::frame::Frame;

/// Installs the chrome style sheet once per window.
pub fn install_sheet() {
    install_stylesheet("kirin-shell", include_str!("shell.css"));
}

/// Keeps `frame.size` following the window's size, for as long as the returned effect lives.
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

/// Registers this window's toast queue so that toasts meant for this window appear in it.
///
/// Place it inside the window's `Toaster`.
#[component]
pub fn RegisterToasts() -> impl IntoView {
    App::get().toasts.register();
}
