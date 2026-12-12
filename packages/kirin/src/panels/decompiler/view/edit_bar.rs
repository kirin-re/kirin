//! A bar appears under the code while a draft is open.
//!
//! The bar shows the title and state of the draft. It also has the Cancel and Save buttons.

use crate::widgets::{IconProps, icons};
use zgui::prelude::*;
use zgui_ui::prelude::*;

use crate::panels::decompiler::model::Decompiler;

#[component]
pub(crate) fn EditBar(model: Decompiler) -> impl IntoView {
    let title = move || {
        model
            .edit
            .with(|e| e.as_ref().map(|e| e.title()).unwrap_or_default())
    };
    let comment = move || {
        model
            .edit
            .with(|e| e.as_ref().is_some_and(|e| e.is_comment()))
    };
    let state = move || {
        if model.saving.get() {
            "Saving…"
        } else if model.edit_error.with(Option::is_some) {
            "Not saved"
        } else if model
            .edit
            .with(|e| e.as_ref().is_some_and(|e| e.draft.changed()))
        {
            "Unsaved changes"
        } else {
            "No changes"
        }
    };
    let saving = Signal::derive_local(move || model.saving.get());
    view! {
        column(class = "kirin-decompiler__draft", a11y:role = Role::Region, a11y:label = "Draft") {
            row(class = "kirin-decompiler__draft-row") {
                column(class = "kirin-decompiler__draft-text") {
                    Tooltip {
                        TooltipTrigger {
                            text(class = "kirin-decompiler__draft-title kirin-ellipsis") {{title}}
                        }
                        TooltipContent {{title}}
                    }
                    text(class = "kirin-decompiler__draft-state", a11y:live = zgui::vocab::Live::Polite) {{state}}
                }
                Tooltip {
                    TooltipTrigger {
                        Button(
                            variant = ButtonVariant::Ghost,
                            size = ButtonSize::Sm,
                            disabled = saving,
                            on:click = move |_| model.cancel_edit()
                        ) {"Cancel"}
                    }
                    TooltipContent {"Cancel (Esc)"}
                }
                Tooltip {
                    TooltipTrigger {
                        Button(
                            size = ButtonSize::Sm,
                            disabled = saving,
                            on:click = move |_| model.commit_edit()
                        ) {"Save"}
                    }
                    TooltipContent {{move || if comment() {
                        "Save (Enter). New line (Shift+Enter)"
                    } else {
                        "Save (Enter)"
                    }}}
                }
            }
            if move || model.edit_error.with(Option::is_some) {
                row(class = "kirin-decompiler__draft-error", a11y:role = Role::Alert) {
                    Icon(icon = icons::TRIANGLE_ALERT, class = "kirin-decompiler__draft-error-icon")
                    text(class = "kirin-decompiler__draft-error-text") {
                        {move || model.edit_error.get().unwrap_or_default()}
                    }
                }
            }
        }
    }
}
