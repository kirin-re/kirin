//! Command palette and finder.
//!
//! The command palette (`kirin.commands`) and finder (`kirin.find`) open as a command dialog near
//! the top of their window.
//!
//! Escape or a click outside closes them. Unlike other dialogs, the palette does not dim the window
//! behind it.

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

/// Open palette.
#[derive(Clone, PartialEq)]
pub struct Request {
    /// If true, the finder is open instead of the command palette.
    pub find: bool,
    /// Program view that the finder searches and navigates.
    pub source: Option<PanelId>,
    /// Value that changes on each opening so that reopening builds a new palette.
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

/// Shows the palette dialog of the window of `frame` while it is open.
#[component]
pub fn Palette(frame: Frame) -> impl IntoView {
    let serial = Memo::new(move |_| frame.palette.with(|p| p.as_ref().map(|p| p.serial)));
    let open = Binding::controlled(
        Signal::derive_local(move || serial.get().is_some()),
        move |open: bool| {
            if !open {
                frame.palette.set(None);
            }
        },
    );
    // The body is keyed on the serial, so a new request while the palette is open builds a new
    // body.
    let body = move || {
        serial.get()?;
        let request = frame.palette.get_untracked()?;
        Some(if request.find {
            view! { finder::Finder(frame = frame, source = request.source) }.boxed()
        } else {
            view! { commands::Commands(frame = frame) }.boxed()
        })
    };
    // `CommandDialog` is written out here, because it always dims the window behind it.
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
            // The query field of zgui draws its own magnifier. The stylesheet hides that one so
            // that only this icon is shown.
            Icon(icon = icons::SEARCH, class = "kirin-palette__icon")
            Command(class = "kirin-command") {
                {body}
            }
        }
    }
}
