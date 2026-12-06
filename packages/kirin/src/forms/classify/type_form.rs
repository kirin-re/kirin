//! The Change type… form, which defines data with a type.
//!
//! It is the only classification that needs input. It asks for the type, and the selection decides
//! which bytes it covers.

use std::rc::Rc;
use std::sync::Arc;

use crate::state::App;
use crate::widgets::type_input::TypeInputProps;
use kirin_app::context::ProgramContext;
use kirin_app::knowledge::types::TypeEdit;
use kirin_app::knowledge::{Classification, Knowledge};
use kirin_app::types::complete::Vocabulary;
use kirin_core::data::{DataType, Scalar};
use kirin_core::types::{Provenance, TypeDef, TypeKind, TypeTable};
use zgui::prelude::*;
use zgui::reactive::UnsyncCallback;
use zgui_ui::prelude::*;

use super::{apply, target_ranges};
use crate::forms::frame::{self, *};
use crate::forms::knowledge;
use crate::forms::style::*;
use crate::widgets::controls::ErrorLineProps;

/// Opens the form, filled with `initial` or the type at the cursor.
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
        Some(ranges) if ranges.len() > 1 => format!("Change type: {} ranges", ranges.len()),
        Some(ranges) => format!(
            "Change type: 0x{:x}..0x{:x}",
            ranges[0].start, ranges[0].end
        ),
        None => format!("Change type: 0x{:x}", context.address()),
    }
}

/// Returns the project's types as they stand, including ones added since the program was composed.
fn current_types(context: &ProgramContext) -> TypeTable {
    crate::project::knowledge::snapshot(&context.program.image)
        .map(|d| d.types(&context.program))
        .unwrap_or_else(|| (*context.program.types).clone())
}

/// Returns what applying `text` would define, or its error while it does not parse.
fn preview(text: &str, context: &ProgramContext, types: &TypeTable) -> Option<String> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let program = &context.program;
    let kind = match DataType::parse_with(text, types) {
        Ok(kind) => kind,
        Err(error) => return Some(error),
    };
    let spelled = kind.spelled(types);
    let fields = match kind {
        DataType::Typed { id, .. } => match types.get(id).map(|d| &d.kind) {
            Some(TypeKind::Struct { fields, .. } | TypeKind::Union { fields, .. }) => {
                format!(" · {} fields", fields.len())
            }
            _ => String::new(),
        },
        _ => String::new(),
    };
    let Some(unit) = kind.unit(program.layout, types) else {
        return Some(format!("{spelled}: extends through its terminator."));
    };
    let start = context.address();
    let selected = context
        .selection
        .byte_len()
        .filter(|_| context.selection.is_range());
    Some(match selected {
        Some(length) => {
            let count = length / unit;
            let rest = length % unit;
            let mut text = format!("{count} × {spelled} (0x{unit:x} bytes each){fields}");
            if rest > 0 {
                text.push_str(&format!("; the last 0x{rest:x} bytes stay undefined"));
            }
            text
        }
        None => format!(
            "{spelled}: 0x{unit:x} bytes, 0x{start:x}–0x{:x}{fields}",
            start.saturating_add(unit)
        ),
    })
}

/// Returns the selection's length when it is one range a structure could cover.
fn structure_length(context: &ProgramContext) -> Option<u64> {
    match context.selection.byte_ranges() {
        Some(ranges) if ranges.len() == 1 && ranges[0].end > ranges[0].start + 1 => {
            Some(ranges[0].end - ranges[0].start)
        }
        _ => None,
    }
}

/// Returns `struct_<start>`, numbered past the names `types` uses.
fn structure_name(types: &TypeTable, start: u64) -> String {
    (1..)
        .map(|n| {
            if n == 1 {
                format!("struct_{start:x}")
            } else {
                format!("struct_{start:x}_{n}")
            }
        })
        .find(|name| types.by_name(name).is_none())
        .expect("an unused name")
}

#[component]
fn TypeForm(
    context: ProgramContext,
    document: Arc<Knowledge>,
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

    let finished = {
        let window = window.clone();
        move |failed: Option<String>| {
            busy.try_set(false);
            match failed {
                None => window.close(),
                Some(failed) => {
                    error.try_set(Some(failed));
                }
            }
        }
    };
    let submit = {
        let context = context.clone();
        let finished = finished.clone();
        Rc::new(move || {
            if busy.get_untracked() {
                return;
            }
            let image = context.program.image.clone();
            if !crate::project::knowledge::ready_now(&image)
                || crate::project::knowledge::snapshot(&image)
                    .is_none_or(|current| current.revision() != document.revision())
            {
                error.set(Some(
                    "Project changed or is busy; reopen this dialog.".into(),
                ));
                return;
            }
            let types = current_types(&context);
            let kind = match DataType::parse_with(&value.get_untracked(), &types) {
                Ok(data) => Some(Classification::Data(data)),
                Err(failed) => {
                    error.set(Some(failed));
                    return;
                }
            };
            let ranges = match target_ranges(&context, kind) {
                Ok(ranges) => ranges,
                Err(failed) => {
                    error.set(Some(failed));
                    return;
                }
            };
            let (document, program) = (Arc::clone(&document), Arc::clone(&context.program));
            busy.set(true);
            error.set(None);
            let finished = finished.clone();
            knowledge::commit(
                image,
                move || apply(&document, &program, None, &ranges, kind),
                finished,
            );
        })
    };
    // Create `struct_<start>` covering the selection, apply it, and open it in the Types window.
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
            let name = structure_name(types, range.start);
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
            busy.set(true);
            error.set(None);
            let edits = vec![
                TypeEdit::Set(id, def),
                TypeEdit::Apply(range, DataType::Typed { id, count: 1 }),
            ];
            let finished = finished.clone();
            let opened = context.clone();
            knowledge::commit_types(
                app,
                &context,
                format!("Create structure {name}"),
                edits,
                move |failed| {
                    let created = failed.is_none();
                    finished(failed);
                    if created {
                        crate::windows::types::open(app, opened, Some(id));
                    }
                },
            );
        }
    };
    let types: crate::widgets::type_input::TypeSource = {
        let context = context.clone();
        Rc::new(move || Arc::new(current_types(&context)))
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
                    "Items of this type fill the selection. A string fills it as one item."
                } else {
                    "Defines one item. A string extends through its terminator."
                }
                .into()
            })
        }
    };
    let structure = structure_length(&context);
    view! {
        FormFrame(title = title, busy = busy) {
            FormBody {
                Labelled(label = "Type") {
                    TypeInput(
                        value = value,
                        types = types,
                        layout = context.program.layout,
                        vocabulary = Vocabulary::Data,
                        on_submit = on_submit,
                        placeholder = "u32, ptr, string, u8[16], or a type such as Node[4]",
                        disabled = busy,
                        label = "Type",
                        node_ref = input,
                        class = "kirin-mono"
                    )
                    Hint(text = Signal::derive_local(hint))
                }
                Hint(text = "Changes can be undone. Source bytes are not modified.".to_owned())
                ErrorLine(error = error)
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
                            ) {{format!("New structure of 0x{length:x} bytes")}}
                        }
                        TooltipContent {
                            "Create an empty structure the size of the selection, type the selection with it and edit it"
                        }
                    }
                })
            }) {
                Button(
                    variant = ButtonVariant::Ghost,
                    size = ButtonSize::Sm,
                    disabled = busy,
                    on:click = move |_| window.close()
                ) {"Cancel"}
                Button(size = ButtonSize::Sm, disabled = busy, on:click = move |_| submit()) {
                    {move || if busy.get() { "Applying…" } else { "Apply" }}
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn structures_are_named_after_their_start() {
        let mut types = TypeTable::default();
        assert_eq!(structure_name(&types, 0x4010), "struct_4010");
        types.insert(
            kirin_core::types::TypeId(1),
            TypeDef {
                name: "struct_4010".into(),
                kind: TypeKind::Struct {
                    size: 8,
                    fields: Vec::new(),
                },
                comment: String::new(),
                provenance: Provenance::User,
            },
        );
        assert_eq!(structure_name(&types, 0x4010), "struct_4010_2");
    }
}
