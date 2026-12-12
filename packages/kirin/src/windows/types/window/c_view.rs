//! Editable C text of the selected type.
//!
//! Applying the text sets every type that it defines. If a defined type has the name of an existing
//! type, the existing type is replaced.

use kirin_app::keybindings::COMMAND_KEY;
use zgui::prelude::*;
use zgui::vocab::{Key, NamedKey};
use zgui_editor::{EditorEvent, EditorProps, KeyFilter};
use zgui_ui::prelude::*;

use super::model::Model;
use crate::windows::types::c_language;

/// Shows the selected type as editable C text with Revert and Apply buttons under it.
#[component]
pub(crate) fn CView(model: Model) -> impl IntoView {
    let changed = Signal::derive_local(move || model.code_changed());
    let ready = Signal::derive_local(move || model.ready());
    let on_event: Box<dyn Fn(EditorEvent)> = Box::new(move |event| {
        if let EditorEvent::Edited { .. } = event {
            model.code_revision.update(|r| *r += 1);
        }
    });
    // Ctrl+Enter (Cmd+Enter on macOS) applies the text. The filter consumes the key even when
    // nothing can be applied, because otherwise the editor would insert a new line.
    let on_key: KeyFilter = Box::new(move |event, modifiers, _| {
        let apply = modifiers.primary()
            && !modifiers.alt()
            && !modifiers.shift()
            && matches!(event.key, Key::Named(NamedKey::Enter));
        if apply && !event.repeat && ready.get_untracked() && changed.get_untracked() {
            model.apply_c();
        }
        apply
    });
    view! {
        column(class = "kirin-types-body") {
            Editor(
                document = model.code.get_value(),
                language = c_language::C,
                registry = c_language::registry(),
                autofocus = false,
                on_event = on_event,
                on_key = on_key,
                class = "kirin-types-code"
            )
            row(class = "kirin-types-code-bar") {
                text(class = "kirin-types-hint kirin-ellipsis") {{tr!("types-c-hint")}}
                Button(
                    variant = ButtonVariant::Ghost,
                    size = ButtonSize::Sm,
                    disabled = Signal::derive_local(move || !changed.get()),
                    on:click = move |_| model.revert_c()
                ) {{tr!("revert")}}
                Tooltip {
                    TooltipTrigger {
                        Button(
                            size = ButtonSize::Sm,
                            disabled = Signal::derive_local(move || !ready.get() || !changed.get()),
                            on:click = move |_| model.apply_c()
                        ) {{tr!("apply")}}
                    }
                    TooltipContent {{tr!("label-with-shortcut", label = tr!("apply"), shortcut = format!("{COMMAND_KEY}Enter"))}}
                }
            }
        }
    }
}
