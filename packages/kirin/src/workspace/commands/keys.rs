//! Keys that reach the root of a window.
//!
//! Each key press is turned into chords, which are looked up in the binding table with the scopes
//! that apply where the press happened. Panels handle their fixed keys (e.g. cursor movement, zoom,
//! and copy) before a key reaches the root.

use crate::state::App;
use crate::state::keys::{Scopes, chords};
use zgui::prelude::*;
use zgui::view::current_host;

use crate::workspace::dock::dock_host::Mounts;
use crate::workspace::frame::Frame;

/// Returns an effect that keeps keyboard focus inside the window.
///
/// When nothing has focus, the root takes it so that window shortcuts keep working. This happens
/// when the window first opens, when a dialog closes, and when the focused element is removed. The
/// returned effect must live as long as the window.
pub fn keep_focus(root: NodeRef) -> zgui::reactive::RenderEffect<()> {
    let host = current_host();
    let focused = zgui::view::focused_node();
    zgui::reactive::RenderEffect::new(move |_| {
        // The root is read tracked, because the effect first runs before the root is mounted.
        let node = root.get();
        if focused.get().is_none()
            && let (Some(host), Some(node)) = (host.as_ref(), node)
        {
            host.focus(node);
        }
    })
}

/// Returns the key listener for the window of `frame`.
///
/// The listener handles keys pressed inside `root`, the root element of the window.
pub fn handler(
    frame: Frame,
    root: NodeRef,
) -> impl Fn(&mut EventCx<'_, events::KeyDown>) + 'static {
    let app = App::get();
    let host = current_host();
    let mounts = Mounts::get();
    let workspaces = crate::workspace::dock::workspaces::Workspaces::get();
    move |event| {
        let chords = chords(event);
        if chords.is_empty() {
            return;
        }
        let target = event.target;
        let in_text = host.as_ref().is_some_and(|h| h.is_text_entry(target));
        let asking = frame.asking()
            || workspaces
                .workspace_untracked(frame.main)
                .is_some_and(|w| w.frame.own == frame.own && w.moving.get_untracked());
        // Window shortcuts wait while a text field has focus or the window waits for the user.
        let workspace = root.contains(target) && !in_text && !asking;
        let program = workspace
            && mounts.panel_holding(target).is_some_and(|panel| {
                app.panels.kind(panel) == Some(crate::workspace::dock::panel_kinds::PROGRAM)
            });
        let Some(id) = app.keymap.resolve(&chords, Scopes { workspace, program }) else {
            return;
        };
        event.prevent_default();
        event.stop_propagation();
        crate::workspace::commands::dispatch::run(frame, &id);
    }
}
