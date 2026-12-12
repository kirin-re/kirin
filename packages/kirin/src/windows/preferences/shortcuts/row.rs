//! Draws one command's row in the shortcut editor, with its keys and the buttons that change them.

use crate::state::App;
use crate::widgets::{IconProps, icons};
use kirin_app::commands::Command;
use kirin_app::keybindings::display;
use zgui::prelude::*;
use zgui_ui::prelude::*;

use super::State;

/// Shows a command with its keys, its note, and the buttons that add a key or restore the default.
#[component]
pub(super) fn CommandRow(command: Command, state: State) -> impl IntoView {
    let app = App::get();
    let id = command.id.to_string();
    let keys = {
        let id = id.clone();
        Signal::derive_local(move || app.keymap.overrides.with(|b| b.keys(&id)))
    };
    let customized = {
        let id = id.clone();
        Signal::derive_local(move || app.keymap.overrides.with(|b| !b.is_default(&id)))
    };
    let recording = {
        let id = id.clone();
        Signal::derive_local(move || state.recording.with(|r| r.as_deref() == Some(id.as_str())))
    };
    let notice = {
        let id = id.clone();
        Signal::derive_local(move || {
            state.notice.with(|n| {
                n.as_ref()
                    .filter(|(command, _)| *command == id)
                    .map(|(_, text)| text.clone())
            })
        })
    };
    let add = {
        let id = id.clone();
        move |_: &mut EventCx<'_, events::Click>| {
            state.notice.set(None);
            state.recording.set(Some(id.clone()));
        }
    };
    let reset = {
        let id = id.clone();
        move |_: &mut EventCx<'_, events::Click>| {
            state.edit(|bindings| bindings.reset(&id));
            state.notice.set(None);
        }
    };
    let label = command.label.trim_end_matches('…').to_owned();
    view! {
        column(class = "kirin-shortcut") {
            row(class = "kirin-shortcut__row") {
                text(class = "kirin-shortcut__label", class:customized = move || customized.get()) {{label}}
                row(class = "kirin-shortcut__keys") {
                    for key in move || keys.get(), key = |key: &String| key.clone() {
                        KeyChip(command = id.clone(), key = key.clone(), state = state)
                    }
                    if move || recording.get() {
                        text(class = "kirin-shortcut__recording") {"Press a key… (Esc cancels)"}
                    }
                    if move || keys.with(Vec::is_empty) && !recording.get() {
                        text(class = "kirin-hint") {"No shortcut"}
                    }
                }
                row(class = "kirin-shortcut__actions") {
                    Tooltip {
                        TooltipTrigger {
                            Button(
                                variant = ButtonVariant::Ghost,
                                size = ButtonSize::IconXs,
                                disabled = recording,
                                a11y:label = "Add a shortcut",
                                on:click = add
                            ) {
                                Icon(icon = icons::PLUS)
                            }
                        }
                        TooltipContent {"Add a shortcut"}
                    }
                    Tooltip {
                        TooltipTrigger {
                            Button(
                                variant = ButtonVariant::Ghost,
                                size = ButtonSize::IconXs,
                                disabled = Signal::derive_local(move || !customized.get()),
                                a11y:label = "Restore the default shortcut",
                                on:click = reset
                            ) {
                                Icon(icon = icons::UNDO_2)
                            }
                        }
                        TooltipContent {"Restore the default shortcut"}
                    }
                }
            }
            if move || notice.with(Option::is_some) {
                text(class = "kirin-shortcut__notice kirin-hint") {{move || notice.get().unwrap_or_default()}}
            }
        }
    }
}

/// Shows one key of a command with a button that removes it.
#[component]
fn KeyChip(command: String, key: String, state: State) -> impl IntoView {
    let shown = display(&key);
    let tooltip = format!("Remove {shown}");
    let label = tooltip.clone();
    let remove = move |_: &mut EventCx<'_, events::Click>| {
        state.edit(|bindings| bindings.remove(&command, &key));
        state.notice.set(None);
    };
    view! {
        row(class = "kirin-shortcut__chip") {
            Kbd {{shown}}
            Tooltip {
                TooltipTrigger {
                    Button(
                        variant = ButtonVariant::Ghost,
                        size = ButtonSize::IconXs,
                        a11y:label = label,
                        class = "kirin-shortcut__remove",
                        on:click = remove
                    ) {
                        Icon(icon = icons::X)
                    }
                }
                TooltipContent {{tooltip.clone()}}
            }
        }
    }
}
