//! Shows the selected type as C that can be edited as text.
//!
//! Applying the text replaces every type it defines, matched by name.

use kirin_app::keybindings::COMMAND_KEY;
use zgui::prelude::*;
use zgui_editor::{EditorEvent, EditorProps, KeyFilter};
use zgui_ui::prelude::*;

use super::model::Model;
use crate::windows::types::c_language;

#[component]
pub(crate) fn CView(model: Model) -> impl IntoView {
    let changed = Signal::derive_local(move || model.code_changed());
    let ready = Signal::derive_local(move || model.ready());
    let on_event: Box<dyn Fn(EditorEvent)> = Box::new(move |event| {
        if let EditorEvent::Edited { .. } = event {
            model.code_revision.update(|r| *r += 1);
        }
    });
    // Ctrl+S (Cmd+S) applies.
    let on_key: KeyFilter = Box::new(move |event, modifiers, _| {
        let apply = modifiers.primary()
            && !modifiers.alt()
            && !modifiers.shift()
            && event.key_without_modifiers.as_str() == Some("s");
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
                text(class = "kirin-types-hint kirin-ellipsis") {
                    "// lines above a type describe it; /* 0x10 */ fixes a field's offset"
                }
                Button(
                    variant = ButtonVariant::Ghost,
                    size = ButtonSize::Sm,
                    disabled = Signal::derive_local(move || !changed.get()),
                    on:click = move |_| model.revert_c()
                ) {"Revert"}
                Tooltip {
                    TooltipTrigger {
                        Button(
                            size = ButtonSize::Sm,
                            disabled = Signal::derive_local(move || !ready.get() || !changed.get()),
                            on:click = move |_| model.apply_c()
                        ) {"Apply"}
                    }
                    TooltipContent {{format!("Apply ({COMMAND_KEY}S)")}}
                }
            }
        }
    }
}
