//! Keys that every form window handles.
//!
//! Escape closes the form and Enter submits it. Application-wide commands, such as Preferences and
//! Quit, work here as they do in a main window.

use crate::state::App;
use crate::state::keys::Scopes;
use zgui::prelude::*;
use zgui::reactive::RenderEffect;

use crate::state::commands::APPLICATION;

/// Returns true if the event is Escape without modifiers.
pub fn is_escape(ev: &EventCx<'_, events::KeyDown>) -> bool {
    ev.key == Key::Named(NamedKey::Escape) && !held(ev.modifiers)
}

/// Returns true if the event is Enter without modifiers.
///
/// Shift+Enter is a new line in a comment.
fn is_enter(ev: &EventCx<'_, events::KeyDown>) -> bool {
    ev.key == Key::Named(NamedKey::Enter) && !held(ev.modifiers) && !ev.modifiers.shift()
}

/// Returns a key handler that runs `submit` on Enter, for the fields of a form.
pub fn on_enter(submit: impl Fn() + 'static) -> impl Fn(&mut EventCx<'_, events::KeyDown>) {
    move |ev| {
        if is_enter(ev) {
            ev.prevent_default();
            ev.stop_propagation();
            submit();
        }
    }
}

fn held(modifiers: Modifiers) -> bool {
    modifiers.control() || modifiers.alt() || modifiers.meta()
}

/// Focuses `node` once it is in the document, so typing starts in a form's first field.
pub fn autofocus(node: NodeRef) {
    let effect = RenderEffect::new(move |done: Option<bool>| {
        if done == Some(true) {
            return true;
        }
        let bound = node.get().is_some();
        if bound {
            node.focus();
        }
        bound
    });
    on_cleanup_local(move || drop(effect));
}

/// Runs the app-wide command bound to the pressed key, in the main window focused last.
pub(super) fn app_command(app: App, ev: &mut EventCx<'_, events::KeyDown>, _here: &WindowHandle) {
    let chords = crate::state::keys::chords(ev);
    if chords.is_empty() {
        return;
    }
    // Outside a workspace only global bindings apply.
    let Some(command) = app.keymap.resolve(&chords, Scopes::default()) else {
        return;
    };
    if !APPLICATION.contains(&command.as_str()) {
        return;
    }
    ev.stop_propagation();
    ev.prevent_default();
    crate::workspace::shell::run_app_command(&command);
}
