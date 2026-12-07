//! The Rename…, Edit comment… and Edit function comment… forms.
//!
//! Each form edits one annotation of one item. Annotations are saved as project assertions and do
//! not affect the engine's analysis.

use std::sync::Arc;

use crate::state::App;
use kirin_app::context::ProgramContext;
use kirin_app::knowledge::{Knowledge, Property};
use zgui::prelude::*;
use zgui_ui::prelude::*;

use crate::forms::field::{self, Part};
use crate::forms::frame::{self, *};
use crate::forms::knowledge;
use crate::forms::style::*;
use crate::widgets::controls::ErrorLineProps;

/// Opens the rename form for the item at the context's cursor.
pub fn rename(app: App, context: ProgramContext) {
    edit(app, context, Property::Name);
}

/// Opens the comment form for the item at the context's cursor.
pub fn comment(app: App, context: ProgramContext) {
    edit(app, context, Property::Comment);
}

/// Opens the comment form for the function holding the context's cursor.
pub fn function_comment(app: App, context: ProgramContext) {
    let Some(start) = context
        .program
        .function_at(context.address())
        .map(|function| function.start)
    else {
        return;
    };
    let mut context = context;
    context.selection = kirin_core::Selection::Object(context.program.location(start));
    edit(app, context, Property::FunctionComment);
}

/// Opens the editor for `property` of the item at the context's cursor.
///
/// Inside an item with a user type, names and comments belong to the field, so the field form opens
/// instead.
pub fn edit(app: App, context: ProgramContext, property: Property) {
    let Some(document) = crate::forms::function::document(app, &context, None) else {
        return;
    };
    if matches!(property, Property::Name | Property::Comment)
        && let Some(target) = kirin_app::types::field_at(
            &context.program,
            &document.types(&context.program),
            context.address(),
        )
    {
        let part = if property == Property::Name {
            Part::Name
        } else {
            Part::Comment
        };
        field::edit(context, target, part);
        return;
    }
    let title = title(&context, &document, property);
    frame::popover(None, 500.0, move || {
        view! {
            AnnotationForm(
                context = context.clone(),
                document = Arc::clone(&document),
                property = property,
                title = title.clone()
            )
        }
    });
}

/// Returns the form title, such as "Edit name: main", naming the item by its symbol or address.
fn title(context: &ProgramContext, document: &Knowledge, property: Property) -> String {
    let address = context.address();
    let item = kirin_app::symbols::name(&context.program, Some(document), address)
        .map_or_else(|| format!("0x{address:x}"), str::to_owned);
    format!("Edit {}: {item}", property.label())
}

#[component]
fn AnnotationForm(
    context: ProgramContext,
    document: Arc<Knowledge>,
    property: Property,
    title: String,
) -> impl IntoView {
    let window = frame::use_close();
    let location = context.program.location(context.address());
    let initial = document.value(&location, property).unwrap_or("").to_owned();
    let value = RwSignal::new_local(initial);
    let busy = RwSignal::new_local(false);
    let error = RwSignal::new_local(None::<String>);
    let input = NodeRef::new();
    autofocus(input);

    let save = {
        let context = context.clone();
        let window = window.clone();
        move || {
            if busy.get_untracked() {
                return;
            }
            let image = context.program.image.clone();
            if !crate::project::knowledge::ready_now(&image) {
                error.set(Some(
                    "Project is busy or unavailable; reload annotations and reopen this form."
                        .into(),
                ));
                return;
            }
            let current = crate::project::knowledge::snapshot(&image);
            if current.is_none_or(|current| current.revision() != document.revision()) {
                error.set(Some(
                    "Project changed; reopen the form before saving.".into(),
                ));
                return;
            }
            let (document, program) = (Arc::clone(&document), Arc::clone(&context.program));
            let location = location.clone();
            let text = value.get_untracked();
            busy.set(true);
            error.set(None);
            let window = window.clone();
            knowledge::commit(
                image,
                move || document.edit(document.revision(), &program, location, property, text),
                move |failed| {
                    busy.try_set(false);
                    match failed {
                        None => window.close(),
                        Some(failed) => {
                            error.try_set(Some(failed));
                        }
                    }
                },
            );
        }
    };
    let on_key = {
        let save = save.clone();
        move |ev: &mut EventCx<'_, events::KeyDown>| {
            if is_enter(ev) {
                ev.prevent_default();
                ev.stop_propagation();
                save();
            }
        }
    };
    let name = property == Property::Name;
    let subject = format!("{} at 0x{:x}", context.program.name, context.address());
    let tooltip = if name {
        "Save (Enter)"
    } else {
        "Save (Enter). New line (Shift+Enter)"
    };
    view! {
        FormFrame(title = title, busy = busy) {
            FormBody {
                text(class = "kirin-subject") {{subject}}
                Hint(text = "User annotation only. Engine analysis is unchanged. Clear the field to remove the annotation.".to_owned())
                column(on:key_down = on_key) {
                    if move || name {
                        Input(
                            value = value,
                            node_ref = input,
                            disabled = busy,
                            label = "Name"
                        )
                    } else {
                        Textarea(
                            value = value,
                            node_ref = input,
                            disabled = busy,
                            label = "Comment",
                            class = "kirin-comment-box"
                        )
                    }
                }
                ErrorLine(error = error)
            }
            FormFooter {
                Button(
                    variant = ButtonVariant::Ghost,
                    size = ButtonSize::Sm,
                    disabled = busy,
                    on:click = move |_| window.close()
                ) {"Cancel"}
                Tooltip {
                    TooltipTrigger {
                        Button(
                            size = ButtonSize::Sm,
                            disabled = busy,
                            on:click = move |_| save()
                        ) {{move || if busy.get() { "Saving…" } else { "Save" }}}
                    }
                    TooltipContent {{tooltip}}
                }
            }
        }
    }
}
