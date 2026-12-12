//! Type input field.
//!
//! The type input is a text field for a type that offers type names under it.

use kirin_core::data::DataLayout;
use zgui::prelude::*;
use zgui::reactive::UnsyncCallback;
use zgui_ui::overlay::OverlayState;
use zgui_ui::prelude::*;

use super::rows::CompletionRowsProps;
use super::{TypeCompletion, TypeSource, Vocabulary, accept, offer};

/// A text field for a type. It offers the program's type names for the word at the caret.
///
/// While suggestions are showing:
///
/// - Up and Down choose one.
/// - Enter inserts the chosen suggestion.
/// - Escape closes the list.
///
/// Otherwise, Down opens the list, Enter calls `on_submit`, and Escape reaches whatever contains
/// the field. A table cell turns off `open_on_down`, so that Down moves to the next row.
// The arguments of a component are its props, which is why there are this many.
#[allow(clippy::too_many_arguments)]
#[component]
pub fn TypeInput(
    /// Text of the field. It is updated on every keystroke and when a row is inserted.
    value: RwSignal<String, LocalStorage>,
    /// Source of the types that the field offers. It is read each time the user types.
    types: TypeSource,
    /// Pointer size and byte order of the program. The rows use them for sizes.
    layout: DataLayout,
    /// Vocabulary that the field completes: C types for fields and signatures, or data definitions
    /// for Define data.
    #[prop(default = Vocabulary::C)]
    vocabulary: Vocabulary,
    /// Completion state that a caller passes in to learn whether rows are showing.
    #[prop(optional)]
    completion: Option<TypeCompletion>,
    /// Callback called on Enter when no row is chosen.
    #[prop(optional)]
    on_submit: Option<UnsyncCallback<()>>,
    /// If true, Down opens the rows when they are closed.
    #[prop(default = true)]
    open_on_down: bool,
    #[prop(into, optional)] placeholder: Option<String>,
    #[prop(into, default = Signal::stored_local(false))] disabled: Signal<bool, LocalStorage>,
    /// Accessible name of the field.
    #[prop(into, optional)]
    label: Option<String>,
    /// Node that the caller uses to focus the field or select its text.
    #[prop(optional)]
    node_ref: Option<NodeRef>,
    #[prop(into, optional)] class: Classes,
) -> impl IntoView {
    let field = node_ref.unwrap_or_default();
    let state = completion.unwrap_or_default();
    // Text that the last inserted row wrote. The write counts as an edit, which the search skips.
    let inserted = StoredValue::new_local(None::<String>);

    let search = {
        let types = types.clone();
        move |text: &str| {
            let caret = field
                .selection()
                .map_or(text.len(), |range| range.end)
                .min(text.len());
            let table = types();
            state.show(offer(vocabulary, text, caret, &table, layout));
        }
    };

    let insert = move |index: usize| {
        let Some(completion) = state.completion() else {
            return;
        };
        let Some(candidate) = completion.items.get(index) else {
            return;
        };
        let text = value.get_untracked();
        let Some((text, caret)) = accept(&text, &completion, candidate) else {
            state.close();
            return;
        };
        inserted.set_value(Some(text.clone()));
        field.set_value(&text);
        value.set(text);
        field.set_selection(caret..caret);
        state.close();
    };

    let on_change = {
        let search = search.clone();
        UnsyncCallback::new(move |text: String| {
            if inserted.with_value(|i| i.as_deref() == Some(text.as_str())) {
                inserted.set_value(None);
                return;
            }
            inserted.set_value(None);
            search(&text);
        })
    };

    let on_key = move |ev: &mut EventCx<'_, events::KeyDown>| {
        let modifiers = ev.modifiers;
        if modifiers.control() || modifiers.alt() || modifiers.meta() {
            return;
        }
        let showing = state.showing_untracked();
        let handled = match &ev.key {
            Key::Named(NamedKey::ArrowDown) if showing => {
                state.step(1);
                true
            }
            Key::Named(NamedKey::ArrowUp) if showing => {
                state.step(-1);
                true
            }
            Key::Named(NamedKey::ArrowDown) if open_on_down && !modifiers.shift() => {
                search(&value.get_untracked());
                state.showing_untracked()
            }
            Key::Named(NamedKey::Enter) if showing && state.chosen.get_untracked().is_some() => {
                if let Some(index) = state.chosen.get_untracked() {
                    insert(index);
                }
                true
            }
            Key::Named(NamedKey::Escape) if showing => {
                state.close();
                true
            }
            Key::Named(NamedKey::Enter) => match on_submit {
                Some(submit) if !ev.repeat => {
                    state.close();
                    submit.run(());
                    true
                }
                _ => {
                    state.close();
                    false
                }
            },
            Key::Named(NamedKey::Tab) => {
                state.close();
                false
            }
            _ => false,
        };
        if handled {
            ev.prevent_default();
            ev.stop_propagation();
        }
    };

    // The rows are an overlay of their own, anchored under the field. A press outside them closes
    // them, as Escape does.
    let surface = OverlayState::new(
        Binding::controlled(
            Signal::derive_local(move || state.showing()),
            move |open: bool| {
                if !open {
                    state.close();
                }
            },
        ),
        false,
        None,
    )
    .anchored_to(field);

    view! {
        Input(
            value = value,
            on_change = on_change,
            placeholder = placeholder,
            disabled = disabled,
            label = label,
            node_ref = field,
            on:key_down = on_key,
            on:focus_out = move |_| state.close(),
            class = class
        )
        CompletionRows(state = state, surface = surface, on_pick = UnsyncCallback::new(insert))
    }
}
