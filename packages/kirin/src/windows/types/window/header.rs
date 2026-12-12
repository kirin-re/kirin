//! Header of the selected type in the Types window.
//!
//! It shows the kind, name, size, and description of the type. The header also has the flags of an
//! enumeration, the layout or C switch, and a More menu.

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
                    placeholder = tr!("column-name"),
                    label = tr!("column-name"),
                    disabled = disabled,
                    class = "kirin-types-field kirin-types-name",
                    on:key_down = save_on_enter,
                    on:focus_out = save
                )
                if move || sized() {
                    text(class = "kirin-types-muted") {{tr!("column-size")}}
                    Input(
                        value = model.size,
                        placeholder = tr!("column-size"),
                        label = tr!("column-size"),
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
                                    a11y:label = tr!("field-flags")
                                )
                                text {{tr!("field-flags")}}
                            }
                        }
                        TooltipContent {{tr!("types-flags-tip")}}
                    }
                } else {}
                box(class = "kirin-spacer")
                Tabs(value = view_value, label = tr!("types-view")) {
                    TabsList(class = "kirin-view-switch") {
                        SwitchPill(index = Signal::derive_local(move || usize::from(model.view.get() == View::C)))
                        TabsTrigger(value = "layout") {{tr!("types-layout")}}
                        TabsTrigger(value = "c") {"C"}
                    }
                }
                More(model = model)
            }
            row(class = "kirin-types-header-row") {
                text(class = "kirin-types-header-label kirin-mono") {"//"}
                Input(
                    value = model.comment,
                    placeholder = tr!("types-add-description"),
                    label = tr!("field-description"),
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
        Tooltip {
            TooltipTrigger {
                DropdownMenu {
                    DropdownMenuTrigger(variant = ButtonVariant::Ghost, size = ButtonSize::IconSm, a11y:label = tr!("more")) {
                        Icon(icon = icons::ELLIPSIS)
                    }
                    DropdownMenuContent {
                        MoreItems(model = model)
                    }
                }
            }
            TooltipContent {{tr!("more")}}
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
            {tr!("types-copy-as-c", kind = kind)}
        }
        MenuItem(disabled = disabled, on_select = UnsyncCallback::new(move |()| model.duplicate(id))) {
            {tr!("types-duplicate", kind = kind)}
        }
        if move || record {
            MenuItem(disabled = disabled, on_select = UnsyncCallback::new(move |()| model.pack())) {{tr!("types-pack-fields")}}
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
        ) {{tr!("types-delete", kind = kind)}}
    })
}
