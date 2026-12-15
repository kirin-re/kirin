//! Keys that forms handle in windows and in popovers.
//!
//! Escape closes a form, and Enter in a field submits the form. Application-wide commands such as
//! Preferences and Quit run in a form as they do in a main window.

use crate::state::App;
use crate::state::keys::Scopes;
use zgui::prelude::*;
use zgui::reactive::RenderEffect;

/// Returns `true` if the event is Escape without modifiers.
pub fn is_escape(ev: &EventCx<'_, events::KeyDown>) -> bool {
    ev.key == Key::Named(NamedKey::Escape) && !held(ev.modifiers)
}

/// Returns `true` if the event is Enter without modifiers.
///
/// Shift+Enter does not submit, because it inserts a new line in a comment field.
fn is_enter(ev: &EventCx<'_, events::KeyDown>) -> bool {
    ev.key == Key::Named(NamedKey::Enter) && !held(ev.modifiers) && !ev.modifiers.shift()
}

/// Returns a key handler for the fields of a form that runs `submit` on Enter.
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

/// Focuses `node` once it is in the document so that typing starts in the first field of a form.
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

/// Runs the app-wide command bound to the pressed key in the main window that was focused last.
pub(super) fn app_command(ev: &mut EventCx<'_, events::KeyDown>, _here: &WindowHandle) {
    let app = App::get();
    let chords = crate::state::keys::chords(ev);
    if chords.is_empty() {
        return;
    }
    // Outside a workspace, only global bindings apply.
    let Some(command) = app.keymap.resolve(&chords, Scopes::default()) else {
        return;
    };
    if crate::workspace::dock::shell::run_app_command(&command) {
        ev.stop_propagation();
        ev.prevent_default();
    }
}
