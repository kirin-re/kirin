//! The user can rename an Inventory entry in place.
//!
//! The new name is saved as a knowledge edit, in the same way as in the annotation form. Enter or
//! leaving the field saves the name. Escape cancels the rename, and clearing the field restores the
//! name from analysis.

use crate::state::App;
use crate::widgets::alerts::Tone;
use kirin_app::inventory::Category;
use kirin_app::knowledge::Property;
use zgui::prelude::*;
use zgui::reactive::RenderEffect;
use zgui_ui::prelude::*;

use super::model::Renaming;
use super::view::Context;

/// Starts renaming the entry at `address` of `category`.
pub fn start(context: Context, category: Category, address: u64) {
    let Some(program) = context.companion.bound.context() else {
        return;
    };
    let image = program.program.image.clone();
    if !crate::project::knowledge::ready_untracked(&image) {
        toast(
            context,
            Tone::Warning,
            "Project knowledge is busy or unavailable.",
        );
        return;
    }
    let knowledge = crate::project::knowledge::snapshot(&image);
    let original = kirin_app::symbols::name(&program.program, knowledge.as_deref(), address)
        .unwrap_or_default()
        .to_owned();
    context.inventory.draft.set(original.clone());
    context.inventory.renaming.set(Some(Renaming {
        category,
        address,
        original,
        busy: false,
        focused: false,
    }));
}

/// Cancels the rename, unless the name is being saved.
fn cancel(context: Context) {
    let renaming = context.inventory.renaming;
    if renaming.with_untracked(|r| r.as_ref().is_some_and(|r| !r.busy)) {
        renaming.set(None);
        refocus(context);
    }
}

/// Saves the typed name. Focus returns to the list if `refocus_after` is true. That is the case
/// after Enter, but not after the field loses focus.
fn commit(context: Context, refocus_after: bool) {
    let inventory = context.inventory;
    let Some(rename) = inventory.renaming.get_untracked() else {
        return;
    };
    if rename.busy {
        return;
    }
    let value = inventory.draft.get_untracked().trim().to_owned();
    if value == rename.original {
        inventory.renaming.set(None);
        if refocus_after {
            refocus(context);
        }
        return;
    }
    let Some(program) = context.companion.bound.context() else {
        inventory.renaming.set(None);
        return;
    };
    let image = program.program.image.clone();
    let Some(document) = crate::project::knowledge::document(&image) else {
        toast(
            context,
            Tone::Warning,
            "Project knowledge is busy; the name was not saved.",
        );
        return;
    };
    let address = rename.address;
    inventory.renaming.update(|r| {
        if let Some(r) = r {
            r.busy = true;
        }
    });
    let program = program.program.clone();
    let saved = crate::project::knowledge::edit(&image, move || {
        document.edit(
            document.revision(),
            &program,
            program.location(address),
            Property::Name,
            value,
        )
    });
    spawn_local(async move {
        let result = saved.await;
        let current = inventory
            .renaming
            .try_with_untracked(|r| r.as_ref().is_some_and(|r| r.address == address && r.busy))
            .unwrap_or(false);
        match result {
            Ok(()) => {
                if current {
                    inventory.renaming.set(None);
                }
                if refocus_after {
                    refocus(context);
                }
            }
            Err(error) => {
                // The draft is kept so that it can be corrected.
                if current {
                    inventory.renaming.update(|r| {
                        if let Some(r) = r {
                            r.busy = false;
                            r.focused = false;
                        }
                    });
                }
                toast(context, Tone::Error, error);
            }
        }
    });
}

/// Returns focus to the list of the entry.
fn refocus(context: Context) {
    let rename = context.inventory.renaming.get_untracked();
    let index = match rename.map(|r| r.category) {
        Some(Category::Annotations) => 1,
        Some(Category::Types) => 2,
        Some(Category::Regions) => 3,
        _ => 0,
    };
    context.inventory.ports[index].focus();
}

fn toast(context: Context, tone: Tone, message: impl Into<String>) {
    let window = context.here().map(|h| h.id());
    App::get().toasts.show(window, tone, message);
}

/// Creates the field that replaces the label of the entry. `trailing` is the address, shown after
/// the field.
#[component]
pub fn RenameField(context: Context, #[prop(into)] trailing: String) -> impl IntoView {
    let inventory = context.inventory;
    let field = NodeRef::new();
    let busy = Signal::derive_local(move || {
        inventory
            .renaming
            .with(|r| r.as_ref().is_some_and(|r| r.busy))
    });
    // The name is focused and selected once the field exists, and again after a failed save.
    let focus = RenderEffect::new(move |_| {
        let wanted = inventory
            .renaming
            .with(|r| r.as_ref().is_some_and(|r| !r.busy && !r.focused));
        // Reading `field` tracks it, so this runs again once the field is bound.
        if wanted && field.get().is_some() {
            field.focus();
            field.select_all();
        }
    });
    on_cleanup_local(move || drop(focus));
    // A press outside the field saves the name. A press on a gap or in another panel need not move
    // focus, so focus loss alone would leave the editor open.
    let area = NodeRef::new();
    let guard = StoredValue::new_local(None::<zgui::view::ListenerGuard>);
    let outside = RenderEffect::new(move |_| {
        if area.get().is_none() || guard.with_value(Option::is_some) {
            return;
        }
        let listening = area.window_root().and_then(|root| {
            root.listen(
                events::POINTER_DOWN,
                zgui::view::ListenerOptions::CAPTURE,
                move |ev| {
                    let leave = inventory
                        .renaming
                        .try_with_untracked(|r| r.as_ref().is_some_and(|r| !r.busy))
                        == Some(true);
                    if leave && !area.contains(ev.target) {
                        commit(context, false);
                    }
                },
            )
        });
        guard.set_value(listening);
    });
    on_cleanup_local(move || {
        drop(outside);
        guard.try_set_value(None);
    });
    view! {
        row(node_ref = area, class = "kirin-inventory__rename") {
            Input(
                node_ref = field,
                value = inventory.draft,
                read_only = busy,
                label = "Name",
                on:key_down = move |ev| {
                    if !ev.modifiers.is_empty() {
                        return;
                    }
                    match ev.key {
                        Key::Named(NamedKey::Enter) => commit(context, true),
                        Key::Named(NamedKey::Escape) => cancel(context),
                        _ => return,
                    }
                    ev.prevent_default();
                    ev.stop_propagation();
                },
                on:focus_in = move |_| inventory.renaming.update(|r| {
                    if let Some(r) = r {
                        r.focused = true;
                    }
                }),
                on:focus_out = move |_| {
                    let leave = inventory
                        .renaming
                        .with_untracked(|r| r.as_ref().is_some_and(|r| r.focused && !r.busy));
                    if leave {
                        commit(context, false);
                    }
                }
            )
            text(class = "kirin-sidebar-row-trailing kirin-mono kirin-ellipsis") {{trailing}}
        }
    }
}
