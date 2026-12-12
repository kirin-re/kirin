//! Renaming or commenting a field of a user type from the listing.
//!
//! The edit changes the type itself. Every item and decompilation that uses the type then shows the
//! new name or comment.

use kirin_app::context::ProgramContext;
use kirin_app::knowledge::action::Action;
use kirin_app::knowledge::types::TypeEdit;
use kirin_app::types::FieldTarget;
use kirin_core::types::{Field as TypeField, TypeKind};
use zgui::prelude::*;
use zgui::reactive::UnsyncCallback;
use zgui_ui::prelude::*;

use crate::forms::frame::{self, *};
use crate::forms::style::*;
use crate::widgets::controls::ErrorLineProps;

/// Part of the field that the form edits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Name,
    Comment,
}

/// Opens the editor for one part of the field `target`.
pub fn edit(context: ProgramContext, target: FieldTarget, part: Part) {
    let image = context.program.image.clone();
    let Some(document) = crate::project::knowledge::snapshot(&image) else {
        return;
    };
    let table = document.types(&context.program);
    let Some((owner, field)) = table.get(target.owner).and_then(|def| match &def.kind {
        TypeKind::Struct { fields, .. } | TypeKind::Union { fields, .. } => fields
            .get(target.index)
            .map(|f| (def.name.clone(), f.clone())),
        _ => None,
    }) else {
        return;
    };
    let title = title(&owner, &field, part);
    frame::popover(None, 480.0, move || {
        let initial = match part {
            Part::Name => field.name.clone(),
            Part::Comment => field.comment.clone(),
        };
        view! {
            FieldForm(
                context = context.clone(),
                target = target.clone(),
                part = part,
                initial = initial,
                title = title.clone()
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
    target: &FieldTarget,
    part: Part,
    text: String,
) -> Result<(Action, TypeEdit), String> {
    let table = document.types(&context.program);
    let mut def = table
        .get(target.owner)
        .cloned()
        .ok_or_else(|| tr!("type-deleted"))?;
    let (TypeKind::Struct { fields, .. } | TypeKind::Union { fields, .. }) = &mut def.kind else {
        return Err(tr!("type-deleted"));
    };
    let field = fields
        .get_mut(target.index)
        .ok_or_else(|| tr!("field-deleted"))?;
    let action = match part {
        Part::Name => {
            let from = std::mem::replace(&mut field.name, text);
            Action::RenameField {
                from,
                to: field.name.clone(),
            }
        }
        Part::Comment => {
            field.comment = text;
            Action::CommentField {
                name: field.name.clone(),
            }
        }
    };
    Ok((action, TypeEdit::Set(target.owner, def)))
}

#[component]
fn FieldForm(
    context: ProgramContext,
    target: FieldTarget,
    part: Part,
    initial: String,
    title: String,
) -> impl IntoView {
    let window = frame::use_close();
    let value = RwSignal::new_local(initial);
    let submission = Submission::new();
    let busy = submission.busy;
    let input = NodeRef::new();
    autofocus(input);

    let submit = move || {
        if submission.busy() {
            return;
        }
        let Some(document) = crate::project::knowledge::snapshot(&context.program.image) else {
            return;
        };
        let text = value.get_untracked().trim().to_owned();
        let (action, edit) = match change(&context, &document, &target, part, text) {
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
    let on_key = on_enter(submit.clone());
    let placeholder = match part {
        Part::Name => tr!("form-field-name"),
        Part::Comment => tr!("column-comment"),
    };
    view! {
        FormFrame(title = title, busy = busy) {
            FormBody {
                Input(
                    value = value,
                    node_ref = input,
                    disabled = busy,
                    placeholder = placeholder.clone(),
                    label = placeholder,
                    on:key_down = on_key
                )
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
