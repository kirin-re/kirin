//! The command palette (`kirin.commands`) and the finder (`kirin.find`).
//!
//! Both open as a command dialog near the top of the window they were asked for in, and Escape or
//! a click outside closes them. Unlike other dialogs, the palette leaves the window behind it
//! undimmed.

mod commands;
mod finder;
mod footer;

use kirin_app::navigation::PanelId;
use zgui::prelude::*;
use zgui_ui::dialog::DialogStyle;
use zgui_ui::overlay::{ModalSurfaceProps, OverlayState, SurfaceLabels};
use zgui_ui::prelude::*;

use crate::Boxed;
use crate::widgets::{IconProps, icons};

use crate::workspace::frame::Frame;
use crate::workspace::workspaces::Workspaces;

/// An open palette.
#[derive(Clone, PartialEq)]
pub struct Request {
    /// The finder, rather than the command palette.
    pub find: bool,
    /// The program view the finder searches and navigates.
    pub source: Option<PanelId>,
    /// Tells openings apart, so reopening builds a fresh palette.
    pub serial: u64,
}

thread_local! {
    static SERIAL: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Opens the palette in the window of `frame`, or the finder if `find` is true.
pub fn open(frame: Frame, find: bool) {
    let source = Workspaces::get()
        .workspace_untracked(frame.main)
        .and_then(|w| w.active_view());
    let serial = SERIAL.with(|s| {
        s.set(s.get() + 1);
        s.get()
    });
    frame.palette.set(Some(Request {
        find,
        source,
        serial,
    }));
}

/// Closes the palette. The dialog puts focus back where it was.
pub fn close(frame: Frame) {
    frame.palette.set(None);
}

/// Shows the palette dialog of `frame`'s window, while it is open.
#[component]
pub fn Palette(frame: Frame) -> impl IntoView {
    let serial = Memo::new(move |_| frame.palette.with(|p| p.as_ref().map(|p| p.serial)));
    let open = Binding::controlled(
        Signal::derive_local(move || serial.get().is_some()),
        move |open: bool| {
            if !open {
                close(frame);
            }
        },
    );
    // Keyed on the serial, so a new request while the palette is open builds a fresh body.
    let body = move || {
        serial.get()?;
        let request = frame.palette.get_untracked()?;
        Some(if request.find {
            view! { finder::Finder(frame = frame, source = request.source) }.boxed()
        } else {
            view! { commands::Commands(frame = frame) }.boxed()
        })
    };
    // `CommandDialog` written out, because it always dims the window behind it.
    install_stylesheet("zui-dialog", DialogStyle::CSS);
    let state = OverlayState::new(open, false, None).provide();
    let labels = SurfaceLabels::provide();
    let named = Attrs::new().a11y_from(A11yBinding::unspecified().labelled_by(labels.title()));
    let surface = format!(
        "{} zui-dialog zui-command__dialog kirin-palette",
        DialogStyle::CLASS
    );
    view! {
        ModalSurface(state = state, role = {Role::Dialog}, scrim = false, class = surface, {..named}) {
            DialogTitle(a11y:hidden = true) {"Command palette"}
            // The query field draws zgui's own magnifier, which the stylesheet hides for this one.
            Icon(icon = icons::SEARCH, class = "kirin-palette__icon")
            Command(class = "kirin-command") {
                {body}
            }
        }
    }
}
