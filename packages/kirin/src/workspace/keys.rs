//! Handles keys that reach a window's root.
//!
//! A key press is spelled the way the binding table spells it, then looked up with the scopes that
//! apply where it was pressed. Panels handle their fixed keys, such as cursor movement, zoom and
//! copy, before a key gets here.

use crate::state::App;
use crate::state::keys::{Scopes, chords};
use zgui::prelude::*;
use zgui::view::current_host;

use crate::workspace::dock_host::Mounts;
use crate::workspace::frame::Frame;

/// Keeps keyboard focus inside the window.
///
/// When nothing has focus, the root takes it so that window shortcuts keep working. This happens
/// when the window first opens, when a dialog closes, and when the focused element is removed. Keep
/// the returned effect alive as long as the window.
pub fn keep_focus(root: NodeRef) -> zgui::reactive::RenderEffect<()> {
    let host = current_host();
    let focused = zgui::view::focused_node();
    zgui::reactive::RenderEffect::new(move |_| {
        // The root is read tracked: the effect first runs before the root is mounted.
        let node = root.get();
        if focused.get().is_none()
            && let (Some(host), Some(node)) = (host.as_ref(), node)
        {
            host.focus(node);
        }
    })
}

/// Returns the key listener for the root of `frame`'s window, whose element is `root`.
pub fn handler(
    frame: Frame,
    root: NodeRef,
) -> impl Fn(&mut EventCx<'_, events::KeyDown>) + 'static {
    let app = App::get();
    let host = current_host();
    let mounts = Mounts::get();
    let workspaces = crate::workspace::workspaces::Workspaces::get();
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
        let workspace = root.contains(target) && !in_text && !asking;
        let program = workspace
            && mounts.panel_holding(target).is_some_and(|panel| {
                app.panels.kind(panel) == Some(crate::workspace::panel_kinds::PROGRAM)
            });
        let Some(id) = app.keymap.resolve(&chords, Scopes { workspace, program }) else {
            return;
        };
        event.prevent_default();
        event.stop_propagation();
        crate::workspace::dispatch::run(frame, &id);
    }
}
