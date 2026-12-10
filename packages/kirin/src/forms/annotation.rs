//! The Rename…, Edit comment… and Edit function comment… forms.
//!
//! Each form edits one annotation of one item. Annotations are saved as project assertions and do
//! not affect the engine's analysis.

use std::sync::Arc;

use crate::state::App;
use kirin_app::context::ProgramContext;
use kirin_app::knowledge::{Knowledge, Property};
use zgui::prelude::*;
use zgui::reactive::UnsyncCallback;
use zgui_ui::prelude::*;

use crate::forms::field::{self, Part};
use crate::forms::frame::{self, *};
use crate::forms::style::*;
use crate::project::knowledge;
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
    let submission = Submission::new();
    let busy = submission.busy;
    let input = NodeRef::new();
    autofocus(input);

    let save = {
        let context = context.clone();
        move || {
            if submission.busy() {
                return;
            }
            let image = context.program.image.clone();
            if let Err(error) = knowledge::require_revision(&image, document.revision()) {
                submission.fail(error);
                return;
            }
            let (document, program) = (Arc::clone(&document), Arc::clone(&context.program));
            let location = location.clone();
            let text = value.get_untracked();
            let window = window.clone();
            submission.run(
                knowledge::edit(&image, move || {
                    document.edit(document.revision(), &program, location, property, text)
                }),
                move || window.close(),
            );
        }
    };
    let on_key = on_enter(save.clone());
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
                ErrorLine(error = submission.error)
            }
            FormFooter {
                CancelButton(submission = submission)
                Tooltip {
                    TooltipTrigger {
                        SaveButton(submission = submission, on_save = UnsyncCallback::new(move |()| save()))
                    }
                    TooltipContent {{tooltip}}
                }
            }
        }
    }
}
