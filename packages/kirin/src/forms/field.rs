//! Renaming, retyping, or commenting a field of a user type from the listing or the decompiler.
//!
//! The edit changes the type itself. Every item and decompilation that uses the type then shows the
//! new name, type, or comment.

use std::rc::Rc;
use std::sync::Arc;

use kirin_app::context::ProgramContext;
use kirin_app::knowledge::action::Action;
use kirin_app::knowledge::types::TypeEdit;
use kirin_app::types::c;
use kirin_app::types::problems::size_error_text;
use kirin_core::types::{Field as TypeField, Spelling, TypeId, TypeKind, TypeTable};
use zgui::prelude::*;
use zgui::reactive::UnsyncCallback;
use zgui_ui::prelude::*;

use crate::forms::frame::{self, *};
use crate::forms::style::*;
use crate::widgets::controls::ErrorLineProps;
use crate::widgets::type_input::{TypeInputProps, TypeSource};

/// Part of the field that the form edits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Name,
    Type,
    Comment,
}

/// Opens the editor for one part of a field.
///
/// The field is the member at position `index` of the structure or union `owner`.
pub fn edit(context: ProgramContext, owner: TypeId, index: usize, part: Part) {
    let image = context.program.image.clone();
    let Some(document) = crate::project::knowledge::snapshot(&image) else {
        return;
    };
    let table = document.types(&context.program);
    let Some((owner_name, field)) = table.get(owner).and_then(|def| match &def.kind {
        TypeKind::Struct { fields, .. } | TypeKind::Union { fields, .. } => {
            fields.get(index).map(|f| (def.name.clone(), f.clone()))
        }
        _ => None,
    }) else {
        return;
    };
    let title = title(&owner_name, &field, part);
    let initial = match part {
        Part::Name => field.name.clone(),
        Part::Type => table.declare(&field.ty, "", Spelling::Short),
        Part::Comment => field.comment.clone(),
    };
    frame::popover(None, 480.0, move || {
        let initial = initial.clone();
        view! {
            FieldForm(
                context = context.clone(),
                owner = owner,
                index = index,
                part = part,
                initial = initial,
                title = title.clone(),
                types = Arc::clone(&table)
            )
        }
    });
}

fn title(owner: &str, field: &TypeField, part: Part) -> String {
    match part {
        Part::Name => tr!(
            "form-field-rename-title",
            owner = owner,
            field = field.name.as_str()
        ),
        Part::Type => tr!(
            "form-field-type-title",
            owner = owner,
            field = field.name.as_str()
        ),
        Part::Comment => tr!(
            "form-field-comment-title",
            owner = owner,
            field = field.name.as_str()
        ),
    }
}

/// Returns the edit that replaces the owning type and its undo label.
///
/// Returns an error with the reason if the type or the field no longer exists.
fn change(
    context: &ProgramContext,
    document: &kirin_app::knowledge::Knowledge,
    owner: TypeId,
    index: usize,
    part: Part,
    text: String,
) -> Result<(Action, TypeEdit), String> {
    let layout = context.program.layout;
    let table = document.types(&context.program);
    let mut def = table
        .get(owner)
        .cloned()
        .ok_or_else(|| tr!("type-deleted"))?;
    let (TypeKind::Struct { fields, size } | TypeKind::Union { fields, size }) = &mut def.kind
    else {
        return Err(tr!("type-deleted"));
    };
    let field = fields.get_mut(index).ok_or_else(|| tr!("field-deleted"))?;
    let action = match part {
        Part::Name => {
            let from = std::mem::replace(&mut field.name, text);
            Action::RenameField {
                from,
                to: field.name.clone(),
            }
        }
        Part::Type => {
            if text.is_empty() {
                return Err(tr!("types-field-needs-type"));
            }
            field.ty = c::parse_type(&text, &table, layout)?;
            let length = table
                .size_of(&field.ty, layout)
                .map_err(|error| size_error_text(&error))?;
            // The record grows to fit a wider field, as it does in the Types window.
            *size = (*size).max(field.offset.saturating_add(length));
            Action::RetypeField {
                name: field.name.clone(),
            }
        }
        Part::Comment => {
            field.comment = text;
            Action::CommentField {
                name: field.name.clone(),
            }
        }
    };
    Ok((action, TypeEdit::Set(owner, def)))
}

#[component]
fn FieldForm(
    context: ProgramContext,
    owner: TypeId,
    index: usize,
    part: Part,
    initial: String,
    title: String,
    /// Types that the type field suggests. They are the types of the project when the form opened.
    types: Arc<TypeTable>,
) -> impl IntoView {
    let window = frame::use_close();
    let value = RwSignal::new_local(initial);
    let submission = Submission::new();
    let busy = submission.busy;
    let input = NodeRef::new();
    autofocus(input);

    let layout = context.program.layout;
    let submit = move || {
        if submission.busy() {
            return;
        }
        let Some(document) = crate::project::knowledge::snapshot(&context.program.image) else {
            return;
        };
        let text = value.get_untracked().trim().to_owned();
        let (action, edit) = match change(&context, &document, owner, index, part, text) {
            Ok(change) => change,
            Err(failed) => {
                submission.fail(failed);
                return;
            }
        };
        let program = crate::windows::types::program_untracked(&context.program);
        let window = window.clone();
        submission.run(
            crate::windows::types::commit(program, action, vec![edit]),
            move || window.close(),
        );
    };
    let label = match part {
        Part::Name => tr!("form-field-name"),
        Part::Type => tr!("column-type"),
        Part::Comment => tr!("column-comment"),
    };
    let field = if part == Part::Type {
        let types: TypeSource = Rc::new(move || Arc::clone(&types));
        let submit = submit.clone();
        AnyView::new(view! {
            TypeInput(
                value = value,
                types = types,
                layout = layout,
                on_submit = UnsyncCallback::new(move |()| submit()),
                disabled = busy,
                label = label,
                node_ref = input,
                class = "kirin-mono"
            )
        })
    } else {
        AnyView::new(view! {
            Input(
                value = value,
                node_ref = input,
                disabled = busy,
                placeholder = label.clone(),
                label = label,
                on:key_down = on_enter(submit.clone())
            )
        })
    };
    view! {
        FormFrame(title = title, busy = busy) {
            FormBody {
                {field}
                Hint(text = tr!("form-field-hint"))
                ErrorLine(error = submission.error)
            }
            FormFooter {
                CancelButton(submission = submission)
                SaveButton(submission = submission, on_save = UnsyncCallback::new(move |()| submit()))
            }
        }
    }
}
