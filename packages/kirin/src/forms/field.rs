//! Renames or comments a field of a user type from the listing.
//!
//! The edit changes the type itself, so every item and decompilation that uses the type updates.

use crate::state::App;
use kirin_app::context::ProgramContext;
use kirin_app::knowledge::types::TypeEdit;
use kirin_app::types::FieldTarget;
use kirin_core::types::{Field as TypeField, TypeKind};
use zgui::prelude::*;
use zgui_ui::prelude::*;

use crate::forms::frame::{self, *};
use crate::forms::knowledge;
use crate::forms::style::*;
use crate::widgets::controls::ErrorLineProps;

/// Which part of the field the form edits.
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
        Part::Name => format!("Rename field {owner}.{}", field.name),
        Part::Comment => format!("Comment on {owner}.{}", field.name),
    }
}

/// Returns the edit to the owning type and its undo label, or why it cannot be made.
fn change(
    context: &ProgramContext,
    document: &kirin_app::knowledge::Knowledge,
    target: &FieldTarget,
    part: Part,
    text: String,
) -> Result<(String, TypeEdit), String> {
    let table = document.types(&context.program);
    let mut def = table
        .get(target.owner)
        .cloned()
        .ok_or("The type no longer exists.")?;
    let (TypeKind::Struct { fields, .. } | TypeKind::Union { fields, .. }) = &mut def.kind else {
        return Err("The type no longer exists.".into());
    };
    let field = fields
        .get_mut(target.index)
        .ok_or("The field no longer exists.")?;
    let label = match part {
        Part::Name => {
            let label = format!("Rename field {} to {text}", field.name);
            field.name = text;
            label
        }
        Part::Comment => {
            field.comment = text;
            format!("Comment on field {}", field.name)
        }
    };
    Ok((label, TypeEdit::Set(target.owner, def)))
}

#[component]
fn FieldForm(
    context: ProgramContext,
    target: FieldTarget,
    part: Part,
    initial: String,
    title: String,
) -> impl IntoView {
    let app = App::get();
    let window = frame::use_close();
    let value = RwSignal::new_local(initial);
    let busy = RwSignal::new_local(false);
    let error = RwSignal::new_local(None::<String>);
    let input = NodeRef::new();
    autofocus(input);

    let submit = {
        let window = window.clone();
        move || {
            if busy.get_untracked() {
                return;
            }
            let Some(document) = crate::project::knowledge::snapshot(&context.program.image) else {
                return;
            };
            let text = value.get_untracked().trim().to_owned();
            let (label, edit) = match change(&context, &document, &target, part, text) {
                Ok(change) => change,
                Err(failed) => {
                    error.set(Some(failed));
                    return;
                }
            };
            busy.set(true);
            error.set(None);
            let window = window.clone();
            knowledge::commit_types(app, &context, label, vec![edit], move |failed| {
                busy.try_set(false);
                match failed {
                    None => window.close(),
                    Some(failed) => {
                        error.try_set(Some(failed));
                    }
                }
            });
        }
    };
    let on_key = {
        let submit = submit.clone();
        move |ev: &mut EventCx<'_, events::KeyDown>| {
            if is_enter(ev) {
                ev.prevent_default();
                ev.stop_propagation();
                submit();
            }
        }
    };
    let placeholder = match part {
        Part::Name => "Field name",
        Part::Comment => "Comment",
    };
    view! {
        FormFrame(title = title, busy = busy) {
            FormBody {
                Input(
                    value = value,
                    node_ref = input,
                    disabled = busy,
                    placeholder = placeholder,
                    label = placeholder,
                    on:key_down = on_key
                )
                Hint(text = "Changes the type, so every item and function using it follows.".to_owned())
                ErrorLine(error = error)
            }
            FormFooter {
                Button(
                    variant = ButtonVariant::Ghost,
                    size = ButtonSize::Sm,
                    disabled = busy,
                    on:click = move |_| window.close()
                ) {"Cancel"}
                Button(size = ButtonSize::Sm, disabled = busy, on:click = move |_| submit()) {
                    {move || if busy.get() { "Saving…" } else { "Save" }}
                }
            }
        }
    }
}
