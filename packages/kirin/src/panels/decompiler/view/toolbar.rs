//! The toolbar of the decompiler panel.
//!
//! It has buttons to refresh the code, choose its language, adopt recovered types, edit a statement
//! comment, show warnings, copy the function, follow a program view, and find text.

use crate::state::App;
use crate::widgets::{IconProps, icons};
use kirin_app::decompile::fields::comment_field;
use kirin_app::keybindings::COMMAND_KEY;
use kirin_app::navigation::Binding;
use zgui::prelude::*;
use zgui::reactive::UnsyncCallback;
use zgui_ui::prelude::*;

use crate::widgets::controls::ToolButtonProps;
use crate::widgets::source_menu::SourceToggleProps;
use crate::widgets::warnings::WarningsButtonProps;

use crate::panels::decompiler::menu;
use crate::panels::decompiler::model::Decompiler;

#[component]
pub(crate) fn Toolbar(model: Decompiler) -> impl IntoView {
    let app = App::get();
    let source_available = Memo::new(move |_| {
        let source = model.context.with(|c| c.as_ref().map(|c| c.source));
        // Program views publish their context once their source is known, so this memo reruns
        // when `contexts` changes.
        app.hub.contexts.track();
        source.is_some_and(|source| crate::panels::program::source(source).is_some())
    });
    let current = Memo::new(move |_| model.is_current());
    let warnings = Memo::new(move |_| {
        model
            .result
            .with(|r| r.as_ref().map_or(0, |r| r.warnings.len()))
    });
    let suggestions = Memo::new(move |_| {
        let suggestions = model.suggestions();
        suggestions.len()
    });
    let language = Memo::new(move |_| {
        let state = model.language_state();
        (state.label, state.tooltip, state.disabled)
    });
    let comment_disabled = Signal::derive_local(move || {
        !current.get()
            || model.preview.with(Option::is_some)
            || !source_available.get()
            || model.edit.with(Option::is_some)
            || model.binding.with(|b| matches!(b, Binding::Pinned { .. }))
            || {
                let cursor = model
                    .selection
                    .with(|(range, reversed)| if *reversed { range.start } else { range.end });
                model
                    .result
                    .with(|r| r.as_ref().and_then(|r| comment_field(r, cursor)).is_none())
            }
    });
    view! {
        row(class = "kirin-toolbar kirin-decompiler__toolbar", a11y:role = Role::Toolbar, a11y:label = "Decompiler") {
            ToolButton(
                icon = icons::ROTATE_CW,
                label = "Refresh decompilation".to_owned(),
                tooltip = Signal::derive_local(move || if source_available.get() {
                    "Decompile this function again".to_owned()
                } else {
                    "Open the source binary to decompile".to_owned()
                }),
                disabled = Signal::derive_local(move || {
                    model.pending.get() || model.key.with(Option::is_none) || !source_available.get()
                }),
                on_click = UnsyncCallback::new(move |_| model.retry())
            )
            Tooltip {
                TooltipTrigger {
                    DropdownMenu {
                        DropdownMenuTrigger(
                            variant = ButtonVariant::Ghost,
                            size = ButtonSize::Sm,
                            disabled = Signal::derive_local(move || language.get().2)
                        ) {
                            text {{move || language.get().0}}
                            Icon(icon = icons::CHEVRON_DOWN)
                        }
                        DropdownMenuContent {
                            {menu::render(model.language_menu())}
                        }
                    }
                }
                TooltipContent {{move || language.get().1}}
            }
            if move || suggestions.get() > 0 {
                Tooltip {
                    TooltipTrigger {
                        DropdownMenu {
                            DropdownMenuTrigger(
                                variant = ButtonVariant::Ghost,
                                size = ButtonSize::Sm,
                                a11y:label = move || format!("{} suggested types", suggestions.get()),
                                disabled = Signal::derive_local(move || {
                                    model.saving.get() || model.edit.with(Option::is_some)
                                })
                            ) {
                                Icon(icon = icons::BRACES)
                                text(class = "kirin-decompiler__count") {{move || suggestions.get().to_string()}}
                            }
                            DropdownMenuContent {
                                {menu::render(model.suggestions_menu(model.suggestions_untracked()))}
                            }
                        }
                    }
                    TooltipContent {{move || match suggestions.get() {
                        1 => "1 recovered type to adopt".to_owned(),
                        n => format!("{n} recovered types to adopt"),
                    }}}
                }
            }
            ToolButton(
                icon = icons::MESSAGE_SQUARE,
                label = "Edit statement comment".to_owned(),
                tooltip = "Add or edit statement comment".to_owned(),
                disabled = comment_disabled,
                on_click = UnsyncCallback::new(move |_| model.begin_comment())
            )
            WarningsButton(
                title = "Decompiler warnings",
                count = Signal::derive_local(move || warnings.get()),
                line = std::rc::Rc::new(move |index: usize| {
                    model.result.with(|r| r.as_ref().and_then(|r| r.warnings.get(index).cloned()).unwrap_or_default())
                }),
                open = model.warnings_open
            )
            ToolButton(
                icon = icons::COPY,
                label = "Copy function".to_owned(),
                tooltip = "Copy decompiled function".to_owned(),
                disabled = Signal::derive_local(move || !current.get()),
                on_click = UnsyncCallback::new(move |_| model.copy_function())
            )
            box(class = "kirin-spacer")
            SourceToggle(
                state = Signal::derive_local(move || model.source_state()),
                enabled = Signal::derive_local(move || model.edit.with(Option::is_none)),
                on_change = UnsyncCallback::new(move |mode| model.change_source(mode))
            )
            ToolButton(
                icon = icons::SEARCH,
                label = "Find in decompiled text".to_owned(),
                tooltip = Signal::derive_local(move || if model.search_open.get() {
                    "Close search (Esc)".to_owned()
                } else {
                    format!("Find ({COMMAND_KEY}F)")
                }),
                pressed = Signal::derive_local(move || model.search_open.get()),
                disabled = Signal::derive_local(move || model.result.with(Option::is_none)),
                on_click = UnsyncCallback::new(move |_| {
                    if model.search_open.get_untracked() {
                        model.close_search();
                    } else {
                        model.open_search();
                    }
                })
            )
        }
    }
}

impl Decompiler {
    /// Copies the shown function, or the text of the open draft if there is one.
    pub(crate) fn copy_function(self) {
        if !self.current_untracked() {
            return;
        }
        let text = self
            .edit
            .with_untracked(|edit| edit.as_ref().map(|edit| edit.draft.document()));
        let Some(text) = text.or_else(|| {
            self.result
                .with_untracked(|r| r.as_ref().map(|r| r.code.clone()))
        }) else {
            return;
        };
        if let Some(handle) = self.editor.get_untracked() {
            handle.copy_text(zgui_editor::Clipboard::Standard, text);
        }
    }
}
