//! Header of the selected type in the Types window.
//!
//! The header of the selected type shows its kind, name, size, and description. The header also has
//! the flags of an enumeration, the layout or C switch, and a More menu.

use crate::widgets::controls::SwitchPillProps;
use crate::widgets::{IconProps, icons};
use kirin_core::types::TypeKind;
use zgui::prelude::*;
use zgui::reactive::UnsyncCallback;
use zgui_ui::prelude::*;

use super::model::{Model, View};
use super::numbers::kind_label;

#[component]
pub(crate) fn Header(model: Model) -> impl IntoView {
    let ready = Signal::derive_local(move || model.ready());
    let disabled = Signal::derive_local(move || !ready.get());
    let kind = move || {
        model
            .current()
            .map(|(_, def)| kind_label(&def))
            .unwrap_or_default()
    };
    let sized = move || {
        model.current().is_some_and(|(_, def)| {
            matches!(
                def.kind,
                TypeKind::Struct { .. }
                    | TypeKind::Union { .. }
                    | TypeKind::Enum { .. }
                    | TypeKind::Opaque { .. }
            )
        })
    };
    let flags = move || match model.current().map(|(_, def)| def.kind) {
        Some(TypeKind::Enum { flags, .. }) => Some(flags),
        _ => None,
    };
    // A header field is saved both on Enter and when it loses focus.
    let save_on_enter = move |ev: &mut EventCx<'_, events::KeyDown>| {
        if ev.key == Key::Named(NamedKey::Enter) && !ev.repeat {
            ev.prevent_default();
            model.save_header();
        }
    };
    let save = move |_: &mut EventCx<'_, events::FocusOut>| model.save_header();
    let view_value = Binding::controlled(
        Signal::derive_local(move || match model.view.get() {
            View::Layout => "layout".to_owned(),
            View::C => "c".to_owned(),
        }),
        move |value: String| model.show(if value == "c" { View::C } else { View::Layout }),
    );
    view! {
        column(class = "kirin-types-header") {
            row(class = "kirin-types-header-row") {
                text(class = "kirin-types-header-label") {{kind}}
                Input(
                    value = model.name,
                    node_ref = model.name_field,
                    placeholder = "Name",
                    label = "Name",
                    disabled = disabled,
                    class = "kirin-types-field kirin-types-name",
                    on:key_down = save_on_enter,
                    on:focus_out = save
                )
                if move || sized() {
                    text(class = "kirin-types-muted") {"Size"}
                    Input(
                        value = model.size,
                        placeholder = "Size",
                        label = "Size",
                        disabled = disabled,
                        class = "kirin-types-field kirin-types-size",
                        on:key_down = save_on_enter,
                        on:focus_out = save
                    )
                } else {}
                if move || flags().is_some() {
                    Tooltip {
                        TooltipTrigger {
                            row(class = "kirin-types-flags") {
                                Checkbox(
                                    checked = Binding::controlled(
                                        Signal::derive_local(move || {
                                            if flags() == Some(true) { Checked::Yes } else { Checked::No }
                                        }),
                                        move |checked: Checked| model.set_flags(checked == Checked::Yes)
                                    ),
                                    disabled = disabled,
                                    a11y:label = "Flags"
                                )
                                text {"Flags"}
                            }
                        }
                        TooltipContent {"Values combine members with |"}
                    }
                } else {}
                box(class = "kirin-spacer")
                Tabs(value = view_value, label = "View") {
                    TabsList(class = "kirin-view-switch") {
                        SwitchPill(index = Signal::derive_local(move || usize::from(model.view.get() == View::C)))
                        TabsTrigger(value = "layout") {"Layout"}
                        TabsTrigger(value = "c") {"C"}
                    }
                }
                More(model = model)
            }
            row(class = "kirin-types-header-row") {
                text(class = "kirin-types-header-label kirin-mono") {"//"}
                Input(
                    value = model.comment,
                    placeholder = "Add a description",
                    label = "Description",
                    disabled = disabled,
                    class = "kirin-types-field kirin-types-comment",
                    on:key_down = save_on_enter,
                    on:focus_out = save
                )
            }
        }
    }
}

/// Shows the More menu with the less common actions for the selected type.
#[component]
fn More(model: Model) -> impl IntoView {
    view! {
        DropdownMenu {
            Tooltip {
                TooltipTrigger {
                    DropdownMenuTrigger(variant = ButtonVariant::Ghost, size = ButtonSize::IconSm, a11y:label = "More") {
                        Icon(icon = icons::ELLIPSIS)
                    }
                }
                TooltipContent {"More"}
            }
            DropdownMenuContent {
                MoreItems(model = model)
            }
        }
    }
}

#[component]
fn MoreItems(model: Model) -> impl IntoView {
    let Some((id, def)) = model.current_untracked() else {
        return AnyView::new(());
    };
    let kind = kind_label(&def);
    let record = matches!(def.kind, TypeKind::Struct { .. } | TypeKind::Union { .. });
    let disabled = Signal::derive_local(move || !model.ready());
    AnyView::new(view! {
        MenuItem(on_select = UnsyncCallback::new(move |()| crate::windows::types::copy_as_c(&model.program(), id))) {
            {format!("Copy {kind} as C")}
        }
        MenuItem(disabled = disabled, on_select = UnsyncCallback::new(move |()| model.duplicate(id))) {
            {format!("Duplicate {kind}")}
        }
        if move || record {
            MenuItem(disabled = disabled, on_select = UnsyncCallback::new(move |()| model.pack())) {"Pack fields"}
        } else {}
        MenuSeparator()
        MenuItem(
            destructive = true,
            disabled = disabled,
            on_select = UnsyncCallback::new(move |()| {
                let context = model.context.get_value();
                let window = model.window.get_value().map(|w| w.id());
                crate::windows::types::delete(context, id, window);
            })
        ) {{format!("Delete {kind}")}}
    })
}
