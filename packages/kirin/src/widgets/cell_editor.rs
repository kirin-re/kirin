//! Seamless inline editor shared by editable table and grid cells.

use std::rc::Rc;

use kirin_core::data::DataLayout;
use zgui::prelude::*;
use zgui::reactive::{RenderEffect, UnsyncCallback};
use zgui_ui::prelude::*;

use crate::Boxed;
use crate::widgets::type_input::{TypeCompletion, TypeInputProps, TypeSource};

/// Key-down handler for a [`CellEditor`].
pub type KeyHandler = Rc<dyn Fn(&mut EventCx<'_, events::KeyDown>)>;

/// Type-completion configuration for a [`CellEditor`].
#[derive(Clone)]
pub struct TypeCell {
    pub types: TypeSource,
    pub layout: DataLayout,
    pub completion: TypeCompletion,
    pub on_submit: Option<UnsyncCallback<()>>,
}

/// Inline `Input` or `TypeInput` for editing a table or grid cell.
///
/// Focuses `field` and places the caret at the end on mount.
#[component]
pub fn CellEditor(
    value: RwSignal<String, LocalStorage>,
    field: NodeRef,
    #[prop(into)] label: String,
    #[prop(optional)] type_cell: Option<TypeCell>,
    on_key: KeyHandler,
    on_blur: UnsyncCallback<()>,
) -> impl IntoView {
    install_stylesheet("kirin-cell-editor", include_str!("cell_editor.css"));
    let focus = RenderEffect::new(move |done: Option<bool>| {
        if done == Some(true) || field.get().is_none() {
            return done.unwrap_or(false);
        }
        field.focus();
        let end = value.with_untracked(String::len);
        field.set_selection(end..end);
        true
    });
    on_cleanup_local(move || drop(focus));

    let on_pointer_down = move |ev: &mut EventCx<'_, events::PointerDown>| {
        ev.stop_propagation();
    };
    let on_key_down = move |ev: &mut EventCx<'_, events::KeyDown>| on_key(ev);
    let on_focus_out = move |_: &mut EventCx<'_, events::FocusOut>| on_blur.run(());

    if let Some(type_cell) = type_cell {
        let on_submit = type_cell
            .on_submit
            .unwrap_or_else(|| UnsyncCallback::new(|()| {}));
        view! {
            box(
                class = "kirin-cell-editor",
                on:pointer_down = on_pointer_down,
                on:key_down = on_key_down,
                on:focus_out = on_focus_out
            ) {
                TypeInput(
                    value = value,
                    types = type_cell.types,
                    layout = type_cell.layout,
                    completion = type_cell.completion,
                    on_submit = on_submit,
                    open_on_down = false,
                    node_ref = field,
                    label = label,
                    class = "kirin-cell-input"
                )
            }
        }
        .boxed()
    } else {
        view! {
            box(
                class = "kirin-cell-editor",
                on:pointer_down = on_pointer_down,
                on:key_down = on_key_down,
                on:focus_out = on_focus_out
            ) {
                Input(
                    value = value,
                    node_ref = field,
                    label = label,
                    class = "kirin-cell-input"
                )
            }
        }
        .boxed()
    }
}
