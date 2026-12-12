//! Change type… form, which defines data with a type.
//!
//! This is the only classification edit that needs input. The form has a field for the type. The
//! selection sets which bytes it covers.

use kirin_app::knowledge::action::Action;
use std::rc::Rc;
use std::sync::Arc;

use crate::widgets::type_input::TypeInputProps;
use kirin_app::context::ProgramContext;
use kirin_app::knowledge::types::TypeEdit;
use kirin_app::knowledge::{Classification, Knowledge};
use kirin_app::types::complete::Vocabulary;
use kirin_app::types::problems::spelling_error_text;
use kirin_core::data::{DataType, Scalar};
use kirin_core::types::{Provenance, TypeDef, TypeKind, TypeTable};
use zgui::prelude::*;
use zgui::reactive::UnsyncCallback;
use zgui_ui::prelude::*;

use super::{apply, target_ranges};
use crate::forms::frame::{self, *};
use crate::forms::style::*;
use crate::project::knowledge;
use crate::widgets::controls::ErrorLineProps;

/// Opens the form and fills it with `initial` or the type at the cursor.
pub fn change_type(context: ProgramContext, initial: Option<String>) {
    let Some(document) = crate::project::knowledge::snapshot(&context.program.image) else {
        return;
    };
    let address = context.address();
    let existing = context
        .program
        .data_at(address)
        .map_or(DataType::Scalar(Scalar::Unsigned(4)), |d| d.kind);
    let initial = initial.unwrap_or_else(|| existing.spelled(&context.program.types));
    let title = title(&context);
    frame::popover(None, 540.0, move || {
        view! {
            TypeForm(
                context = context.clone(),
                document = Arc::clone(&document),
                initial = initial.clone(),
                title = title.clone()
            )
        }
    });
}

fn title(context: &ProgramContext) -> String {
    match context.selection.byte_ranges() {
        Some(ranges) if ranges.len() > 1 => {
            tr!("form-change-type-ranges-title", count = ranges.len())
        }
        Some(ranges) => tr!(
            "form-change-type-range-title",
            start = format!("0x{:x}", ranges[0].start),
            end = format!("0x{:x}", ranges[0].end),
        ),
        None => tr!(
            "form-change-type-address-title",
            address = format!("0x{:x}", context.address()),
        ),
    }
}

/// Returns the current types of the project. These include types added since the program was
/// composed.
fn current_types(context: &ProgramContext) -> Arc<TypeTable> {
    crate::project::knowledge::snapshot(&context.program.image).map_or_else(
        || context.program.types.clone(),
        |d| d.types(&context.program),
    )
}

/// Returns a description of what applying `text` would define, or the parse error.
///
/// Returns `None` if `text` is blank.
fn preview(text: &str, context: &ProgramContext, types: &TypeTable) -> Option<String> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let program = &context.program;
    let kind = match DataType::parse_with(text, types) {
        Ok(kind) => kind,
        Err(error) => return Some(spelling_error_text(&error)),
    };
    let spelled = kind.spelled(types);
    // The messages show the field count only for structures and unions, and 0 leaves it out.
    let fields = match kind {
        DataType::Typed { id, .. } => match types.get(id).map(|d| &d.kind) {
            Some(TypeKind::Struct { fields, .. } | TypeKind::Union { fields, .. }) => fields.len(),
            _ => 0,
        },
        _ => 0,
    };
    let Some(unit) = kind.unit(program.layout, types) else {
        return Some(tr!("form-type-preview-terminated", type = spelled));
    };
    let start = context.address();
    let selected = context
        .selection
        .byte_len()
        .filter(|_| context.selection.is_range());
    Some(match selected {
        Some(length) => {
            let (count, rest) = (length / unit, length % unit);
            let unit = format!("0x{unit:x}");
            if rest > 0 {
                tr!(
                    "form-type-preview-items-rest",
                    count = count,
                    type = spelled,
                    unit = unit,
                    fields = fields,
                    rest = format!("0x{rest:x}"),
                )
            } else {
                tr!(
                    "form-type-preview-items",
                    count = count,
                    type = spelled,
                    unit = unit,
                    fields = fields,
                )
            }
        }
        None => tr!(
            "form-type-preview-item",
            type = spelled,
            unit = format!("0x{unit:x}"),
            start = format!("0x{start:x}"),
            end = format!("0x{:x}", start.saturating_add(unit)),
            fields = fields,
        ),
    })
}

/// Returns the length of the selection if it is one range longer than one byte.
fn structure_length(context: &ProgramContext) -> Option<u64> {
    match context.selection.byte_ranges() {
        Some(ranges) if ranges.len() == 1 && ranges[0].end > ranges[0].start + 1 => {
            Some(ranges[0].end - ranges[0].start)
        }
        _ => None,
    }
}

#[component]
fn TypeForm(
    context: ProgramContext,
    document: Arc<Knowledge>,
    initial: String,
    title: String,
) -> impl IntoView {
    let window = frame::use_close();
    let value = RwSignal::new_local(initial);
    let submission = Submission::new();
    let busy = submission.busy;
    let input = NodeRef::new();
    autofocus(input);

    let submit = {
        let context = context.clone();
        let window = window.clone();
        Rc::new(move || {
            if submission.busy() {
                return;
            }
            let image = context.program.image.clone();
            if let Err(error) = knowledge::require_revision(&image, document.revision()) {
                submission.fail(error);
                return;
            }
            let types = current_types(&context);
            let kind = match DataType::parse_with(&value.get_untracked(), &types) {
                Ok(data) => Some(Classification::Data(data)),
                Err(error) => {
                    submission.fail(spelling_error_text(&error));
                    return;
                }
            };
            let ranges = match target_ranges(&context, kind) {
                Ok(ranges) => ranges,
                Err(failed) => {
                    submission.fail(failed);
                    return;
                }
            };
            let (document, program) = (Arc::clone(&document), Arc::clone(&context.program));
            let window = window.clone();
            submission.run(
                knowledge::edit(&image, move || {
                    apply(&document, &program, None, &ranges, kind)
                }),
                move || window.close(),
            );
        })
    };
    // The structure is named after the start of the selection. `unused_name` makes the name unique
    // among the types of the program.
    let new_structure = {
        let context = context.clone();
        move || {
            let (Some(length), Some(ranges)) =
                (structure_length(&context), context.selection.byte_ranges())
            else {
                return;
            };
            let range = ranges[0].clone();
            let types = &context.program.types;
            let name = types.unused_name(&format!("struct_{:x}", range.start));
            let id = types.next_id();
            let def = TypeDef {
                name: name.clone(),
                kind: TypeKind::Struct {
                    size: length,
                    fields: Vec::new(),
                },
                comment: String::new(),
                provenance: Provenance::User,
            };
            let edits = vec![
                TypeEdit::Set(id, def),
                TypeEdit::Apply(range, DataType::Typed { id, count: 1 }),
            ];
            let program = crate::windows::types::program_untracked(&context.program);
            let window = window.clone();
            let opened = context.clone();
            submission.run(
                crate::windows::types::commit(
                    program,
                    Action::CreateType { name: name.clone() },
                    edits,
                ),
                move || {
                    window.close();
                    crate::windows::types::open(opened, Some(id));
                },
            );
        }
    };
    let types: crate::widgets::type_input::TypeSource = {
        let context = context.clone();
        Rc::new(move || current_types(&context))
    };
    let on_submit = {
        let submit = Rc::clone(&submit);
        UnsyncCallback::new(move |()| submit())
    };
    let hint = {
        let context = context.clone();
        move || {
            preview(&value.get(), &context, &current_types(&context)).unwrap_or_else(|| {
                if context.selection.is_range() {
                    tr!("form-type-range-hint")
                } else {
                    tr!("form-type-item-hint")
                }
            })
        }
    };
    let structure = structure_length(&context);
    view! {
        FormFrame(title = title, busy = busy) {
            FormBody {
                Labelled(label = tr!("column-type")) {
                    TypeInput(
                        value = value,
                        types = types,
                        layout = context.program.layout,
                        vocabulary = Vocabulary::Data,
                        on_submit = on_submit,
                        placeholder = tr!("form-type-placeholder"),
                        disabled = busy,
                        label = tr!("column-type"),
                        node_ref = input,
                        class = "kirin-mono"
                    )
                    Hint(text = Signal::derive_local(hint))
                }
                Hint(text = tr!("form-type-undo-hint"))
                ErrorLine(error = submission.error)
            }
            FormFooter(start = move || {
                let new_structure = new_structure.clone();
                let Some(length) = structure else {
                    return AnyView::new(());
                };
                AnyView::new(view! {
                    Tooltip {
                        TooltipTrigger {
                            Button(
                                variant = ButtonVariant::Ghost,
                                size = ButtonSize::Sm,
                                disabled = busy,
                                on:click = move |_| new_structure()
                            ) {{tr!("form-new-structure", size = format!("0x{length:x}"))}}
                        }
                        TooltipContent {{tr!("form-new-structure-tooltip")}}
                    }
                })
            }) {
                CancelButton(submission = submission)
                SaveButton(
                    submission = submission,
                    on_save = UnsyncCallback::new(move |()| submit()),
                    label = tr!("apply"),
                    running = tr!("applying")
                )
            }
        }
    }
}
