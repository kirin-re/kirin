//! Renames or comments a field of a user type from the listing.
//!
//! The edit changes the type itself, so every item and decompilation that uses the type
//! follows.

use crate::{
    project::knowledge,
    widgets::{alerts, form_popover},
    windows::types,
};
use gpui_kit::{
    component::{
        Disableable,
        button::{Button, ButtonVariants},
        input::{Input, InputEvent, InputState},
    },
    *,
};
use kirin_app::{context::ProgramContext, knowledge::types::TypeEdit, types::FieldTarget};
use kirin_core::types::TypeKind;

/// Part of a field that the form edits.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Name,
    Comment,
}

struct Form {
    context: ProgramContext,
    target: FieldTarget,
    part: Part,
    input: Entity<InputState>,
    busy: bool,
    error: Option<String>,
}

/// Opens the editor for `part` of the field that `target` names.
pub fn edit(
    context: ProgramContext,
    target: FieldTarget,
    part: Part,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(document) = knowledge::snapshot(&context.program.image, cx) else {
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
    let initial = match part {
        Part::Name => field.name.clone(),
        Part::Comment => field.comment.clone(),
    };
    let title = match part {
        Part::Name => format!("Rename field: {owner}.{}", field.name),
        Part::Comment => format!("Edit comment: {owner}.{}", field.name),
    };
    form_popover::open(title, px(480.), window, cx, move |window, cx| {
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(initial)
                .placeholder(match part {
                    Part::Name => "Field name",
                    Part::Comment => "Comment",
                })
        });
        let form = cx.new(|_| Form {
            context,
            target,
            part,
            input: input.clone(),
            busy: false,
            error: None,
        });
        {
            let form = form.clone();
            window
                .subscribe(&input, cx, move |_, event, window, cx| {
                    if matches!(event, InputEvent::PressEnter { .. }) {
                        form.update(cx, |form, cx| form.submit(window, cx));
                    }
                })
                .detach();
        }
        input.update(cx, |field, cx| field.focus(window, cx));
        let (busy, footer) = (form.clone(), form.clone());
        form_popover::Content::new(form)
            .busy(move |cx| busy.read(cx).busy)
            .footer(move |_, cx| {
                let busy = footer.read(cx).busy;
                let save = footer.clone();
                form_popover::buttons(
                    None,
                    Button::new("field-save")
                        .primary()
                        .tooltip("Save (Enter)")
                        .label(if busy { "Saving…" } else { "Save" })
                        .disabled(busy)
                        .on_click(move |_, window, cx| {
                            save.update(cx, |form, cx| form.submit(window, cx));
                        }),
                    busy,
                )
            })
    });
}

impl Form {
    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let image = self.context.program.image.clone();
        let Some(document) = knowledge::snapshot(&image, cx) else {
            return;
        };
        let table = document.types(&self.context.program);
        let Some(mut def) = table.get(self.target.owner).cloned() else {
            self.error = Some("The type no longer exists.".into());
            cx.notify();
            return;
        };
        let text = self.input.read(cx).value().trim().to_owned();
        let (TypeKind::Struct { fields, .. } | TypeKind::Union { fields, .. }) = &mut def.kind
        else {
            return;
        };
        let Some(field) = fields.get_mut(self.target.index) else {
            self.error = Some("The field no longer exists.".into());
            cx.notify();
            return;
        };
        let label = match self.part {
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
        self.busy = true;
        self.error = None;
        cx.notify();
        let this = cx.entity().downgrade();
        types::commit(
            self.context.clone(),
            label,
            vec![TypeEdit::Set(self.target.owner, def)],
            window,
            cx,
            move |error, window, cx| {
                let _ = this.update(cx, |form, cx| {
                    form.busy = false;
                    form.error = error.clone();
                    cx.notify();
                });

                if error.is_none() {
                    form_popover::close(window, cx);
                }
            },
        );
    }
}

impl Render for Form {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(form_popover::field(
                match self.part {
                    Part::Name => "Name",
                    Part::Comment => "Comment",
                },
                Input::new(&self.input).disabled(self.busy),
                Some("Changes the type, so every item and function using it follows.".into()),
                cx,
            ))
            .children(self.error.clone().map(|error| {
                alerts::strip(
                    alerts::Tone::Error,
                    None,
                    error,
                    alerts::Density::Compact,
                    cx,
                )
            }))
    }
}
