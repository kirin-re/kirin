//! Applies classification edits to the selection of a program view.
//!
//! An edit covers the selected ranges, or the item under the cursor when nothing is selected.
//! Each edit captures the program and project revision it started from, and can be undone.

use crate::{panel_hub, project::knowledge};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    component::{
        ActiveTheme, Disableable, WindowExt,
        button::{Button, ButtonVariants},
        input::{Input, InputEvent, InputState},
        list::ListState,
    },
    *,
};
use kirin_app::types::complete::Vocabulary;
use kirin_app::{
    context::ProgramContext,
    knowledge::{Classification, Knowledge},
};
use kirin_core::{data::DataType, program::Program};
use std::{ops::Range, sync::Arc};

/// Returns the ranges that an edit applies to.
///
/// These are the selected ranges, or the item at the cursor when nothing is selected. Data
/// placed at a cursor takes the size of its type, and strings extend to their terminator.
///
/// # Errors
///
/// Returns an error if data of the requested type cannot be placed at the cursor.
pub fn target_ranges(
    context: &ProgramContext,
    kind: Option<Classification>,
) -> Result<Vec<Range<u64>>, String> {
    if let Some(ranges) = context.selection.byte_ranges() {
        return Ok(ranges);
    }
    let address = context.address();

    match kind {
        Some(Classification::Data(data)) => {
            kirin_app::classification::item_range(&context.program, address, data)
                .map(|range| vec![range])
        }
        _ => Ok(vec![kirin_app::program_view::cursor::item_span(
            &context.program,
            address,
        )]),
    }
}

/// Returns `true` if any of `ranges` overlaps a manual classification.
///
/// Only then would restoring automatic analysis change something.
pub fn has_override(context: &ProgramContext, ranges: &[Range<u64>], cx: &App) -> bool {
    knowledge::snapshot(&context.program.image, cx)
        .and_then(|document| document.classifications(&context.program).ok())
        .is_some_and(|classified| {
            classified.iter().any(|item| {
                ranges
                    .iter()
                    .any(|range| item.range.start < range.end && range.start < item.range.end)
            })
        })
}

/// Applies `kind` to the selection immediately, or restores automatic analysis for `None`.
///
/// - Problems are reported as toasts. A successful edit shows in the listing and can be undone.
/// - Disassembling at an unclassified cursor decodes the code reachable from it.
/// - Defining data over instructions asks for confirmation first.
pub fn apply_to_selection(
    context: ProgramContext,
    kind: Option<Classification>,
    source: Option<std::path::PathBuf>,
    window: &mut Window,
    cx: &mut App,
) {
    let image = context.program.image.clone();
    let document = knowledge::snapshot(&image, cx).filter(|_| knowledge::ready(&image, cx));
    let Some(document) = document else {
        crate::widgets::alerts::toast(
            window,
            crate::widgets::alerts::Tone::Warning,
            "Project knowledge is busy or unavailable.",
            cx,
        );
        return;
    };
    let address = context.address();

    // Disassembling at a cursor on unclassified bytes adds a seed. Decoding follows the flow
    // from there, and automatic analysis grows from it. A selection is disassembled linearly,
    // exactly as selected.
    if kind == Some(Classification::Code)
        && !context.selection.is_range()
        && kirin_app::program_view::cursor::item_at(&context.program, address).is_none()
    {
        return seed(context, document, None, window, cx);
    }
    let ranges = match target_ranges(&context, kind) {
        Ok(ranges) => ranges,
        Err(error) => {
            crate::widgets::alerts::toast(window, crate::widgets::alerts::Tone::Error, error, cx);
            return;
        }
    };

    if kind.is_none() && !has_override(&context, &ranges, cx) {
        crate::widgets::alerts::toast(
            window,
            crate::widgets::alerts::Tone::Info,
            "These bytes already use automatic analysis.",
            cx,
        );
        return;
    }
    let replaced = match kind {
        Some(Classification::Data(_)) => ranges
            .iter()
            .map(|range| {
                let program = &context.program;
                let first = program.instructions.partition_point(|i| {
                    i.address.saturating_add(i.bytes.len() as u64) <= range.start
                });
                program.instructions[first..]
                    .iter()
                    .take_while(|i| i.address < range.end)
                    .count()
            })
            .sum(),
        _ => 0,
    };
    let edit = Edit {
        document,
        context,
        kind,
        source,
        ranges,
    };

    if replaced == 0 {
        return edit.commit(window, cx);
    }
    window.open_alert_dialog(cx, move |alert, _, _| {
        let edit = edit.clone();
        alert
            .title("Replace code with data?")
            .description(format!(
                "The selection covers {replaced} instruction{}. Defining data removes them; you can undo this.",
                if replaced == 1 { "" } else { "s" }
            ))
            .ok_text("Define data")
            .show_cancel(true)
            .on_ok(move |_, window, cx| {
                edit.clone().commit(window, cx);
                true
            })
    });
}

#[derive(Clone)]
struct Edit {
    document: Arc<Knowledge>,
    context: ProgramContext,
    kind: Option<Classification>,
    source: Option<std::path::PathBuf>,
    ranges: Vec<Range<u64>>,
}
impl Edit {
    fn commit(self, window: &mut Window, cx: &mut App) {
        let image = self.context.program.image.clone();
        panel_hub::hub(cx).update(cx, |hub, cx| {
            hub.knowledge.get_mut(&image).unwrap().busy = true;
            cx.notify();
        });
        let Edit {
            document,
            context,
            kind,
            source,
            ranges,
        } = self;
        let program = context.program.clone();
        let work = cx
            .background_executor()
            .spawn(async move { apply(&document, &program, source.as_deref(), &ranges, kind) });
        window
            .spawn(cx, async move |cx| {
                let result = work.await;
                let _ = cx.update(|window, cx| {
                    if let Some(error) = knowledge::finish(&image, result, false, cx) {
                        crate::widgets::alerts::toast(
                            window,
                            crate::widgets::alerts::Tone::Error,
                            error,
                            cx,
                        );
                    }
                });
            })
            .detach();
    }
}

/// Starts automatic analysis at the cursor.
///
/// `isa` is the instruction set the user chose on ARM images, if any. Analysis treats the
/// cursor like an entry point. It follows the flow, adds functions at calls and continues
/// from them.
pub fn seed(
    context: ProgramContext,
    document: Arc<Knowledge>,
    isa: Option<String>,
    window: &mut Window,
    cx: &mut App,
) {
    let image = context.program.image.clone();
    let address = context.address();
    panel_hub::hub(cx).update(cx, |hub, cx| {
        hub.knowledge.get_mut(&image).unwrap().busy = true;
        cx.notify();
    });
    let program = context.program;
    let work = cx
        .background_executor()
        .spawn(async move { document.add_seed(document.revision(), &program, address, isa) });
    window
        .spawn(cx, async move |cx| {
            let result = work.await;
            let _ = cx.update(|window, cx| {
                if let Some(error) = knowledge::finish(&image, result, false, cx) {
                    crate::widgets::alerts::toast(
                        window,
                        crate::widgets::alerts::Tone::Error,
                        error,
                        cx,
                    );
                }
            });
        })
        .detach();
}

/// Defines data of a preset type at the selection.
pub fn define(context: ProgramContext, kind: DataType, window: &mut Window, cx: &mut App) {
    apply_to_selection(context, Some(Classification::Data(kind)), None, window, cx);
}

fn apply(
    document: &Knowledge,
    program: &Program,
    source: Option<&std::path::Path>,
    ranges: &[Range<u64>],
    kind: Option<Classification>,
) -> Result<Knowledge, String> {
    for range in ranges {
        match kind {
            Some(Classification::Code) => {
                let source = source.ok_or("Disassembly requires the original binary")?;
                kirin_app::classification::validate_decode(source, program, range.clone())?;
            }
            Some(Classification::Undefined | Classification::Data(_)) => {
                kirin_app::classification::validate_undefine(program, range.clone())?;
            }
            None => {}
        }
    }
    document.classify_ranges(document.revision(), program, ranges, kind)
}

// Form behind "Change type…", the only classification that needs input.
// It asks only for the type, because the selection supplies the bytes.
struct TypeForm {
    context: ProgramContext,
    document: Arc<Knowledge>,
    data_type: Entity<InputState>,
    types: Entity<ListState<crate::widgets::type_completion::TypeList>>,
    busy: bool,
    error: Option<String>,
}

/// Opens the Change type form, filled with `initial` or the type at the cursor.
pub fn open_type(
    context: ProgramContext,
    initial: Option<String>,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(document) = knowledge::snapshot(&context.program.image, cx) else {
        return;
    };
    let address = context.address();
    let types = context.program.types.clone();
    let existing = context.program.data_at(address).map_or(
        DataType::Scalar(kirin_core::data::Scalar::Unsigned(4)),
        |d| d.kind,
    );
    let initial = initial.unwrap_or_else(|| existing.spelled(&types));
    let title = match context.selection.byte_ranges() {
        Some(ranges) if ranges.len() > 1 => format!("Change type: {} ranges", ranges.len()),
        Some(ranges) => format!(
            "Change type: 0x{:x}..0x{:x}",
            ranges[0].start, ranges[0].end
        ),
        None => format!("Change type: 0x{address:x}"),
    };
    let key = format!("define-data:{}", context.program.image);
    crate::widgets::dialog_window::open(
        key,
        title,
        size(px(540.), px(460.)),
        window,
        cx,
        move |window, cx| {
            let data_type = cx.new(|cx| {
                InputState::new(window, cx)
                    .default_value(initial)
                    .placeholder("u32, ptr, string, u8[16], or a type such as Node[4]")
            });
            let image = context.program.image.clone();
            let program = context.program.clone();
            let list = crate::widgets::type_completion::list(
                &data_type,
                Vocabulary::Data,
                program.layout,
                std::rc::Rc::new(move |cx| current_types(&image, &program, cx)),
                window,
                cx,
            );
            let form = cx.new(|_| TypeForm {
                context,
                document,
                data_type: data_type.clone(),
                types: list,
                busy: false,
                error: None,
            });
            {
                let form = form.clone();
                window
                    .subscribe(&data_type, cx, move |_, event, window, cx| match event {
                        InputEvent::PressEnter { .. } => {
                            form.update(cx, |form, cx| form.submit(window, cx))
                        }

                        // Rerender so the preview follows the text.
                        InputEvent::Change => form.update(cx, |_, cx| cx.notify()),
                        _ => {}
                    })
                    .detach();
            }
            data_type.update(cx, |field, cx| field.focus(window, cx));
            let (footer, busy) = (form.clone(), form.clone());
            crate::widgets::dialog_window::Content::new(form)
                .busy(move |cx| busy.read(cx).busy)
                .footer(move |_, cx| footer.read(cx).buttons(&footer))
        },
    );
}

// Returns the current project types, including types added since the program was composed.
fn current_types(image: &str, program: &Program, cx: &App) -> kirin_core::types::TypeTable {
    knowledge::snapshot(image, cx)
        .map(|d| d.types(program))
        .unwrap_or_else(|| (*program.types).clone())
}

impl TypeForm {
    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let image = self.context.program.image.clone();

        if !knowledge::ready(&image, cx)
            || knowledge::snapshot(&image, cx)
                .is_none_or(|d| d.revision() != self.document.revision())
        {
            self.error = Some("Project changed or is busy; reopen this dialog.".into());
            cx.notify();
            return;
        }
        let text = self.data_type.read(cx).value().to_string();
        let types = current_types(&image, &self.context.program, cx);
        let kind = match DataType::parse_with(&text, &types) {
            Ok(data) => Some(Classification::Data(data)),
            Err(error) => {
                self.error = Some(error);
                cx.notify();
                return;
            }
        };
        let ranges = match target_ranges(&self.context, kind) {
            Ok(ranges) => ranges,
            Err(error) => {
                self.error = Some(error);
                cx.notify();
                return;
            }
        };
        let document = self.document.clone();
        let program = self.context.program.clone();
        self.busy = true;
        self.error = None;
        panel_hub::hub(cx).update(cx, |hub, cx| {
            hub.knowledge.get_mut(&image).unwrap().busy = true;
            cx.notify();
        });
        let work = cx
            .background_executor()
            .spawn(async move { apply(&document, &program, None, &ranges, kind) });
        cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            let _ = cx.update(|window, cx| {
                let error = knowledge::finish(&image, result, false, cx);
                let _ = this.update(cx, |form, cx| {
                    form.busy = false;
                    form.error = error.clone();
                    cx.notify();
                });

                if error.is_none() {
                    window.remove_window();
                }
            });
        })
        .detach();
        cx.notify();
    }
}
impl TypeForm {
    // Returns the selection length if the selection is a single range a structure could cover.
    fn structure_length(&self) -> Option<u64> {
        match self.context.selection.byte_ranges() {
            Some(ranges) if ranges.len() == 1 && ranges[0].end > ranges[0].start + 1 => {
                Some(ranges[0].end - ranges[0].start)
            }
            _ => None,
        }
    }

    // Creates a structure named after the selection start, such as `struct_1000`, that covers
    // the selection. Then applies it and opens it in the Types window.
    fn new_structure(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(length), Some(ranges)) = (
            self.structure_length(),
            self.context.selection.byte_ranges(),
        ) else {
            return;
        };
        let range = ranges[0].clone();
        let types = &self.context.program.types;
        let name = (1..)
            .map(|n| {
                format!(
                    "struct_{:x}{}",
                    range.start,
                    if n == 1 {
                        String::new()
                    } else {
                        format!("_{n}")
                    }
                )
            })
            .find(|name| types.by_name(name).is_none())
            .unwrap();
        let id = types.next_id();
        let def = kirin_core::types::TypeDef {
            name: name.clone(),
            kind: kirin_core::types::TypeKind::Struct {
                size: length,
                fields: Vec::new(),
            },
            comment: String::new(),
            provenance: kirin_core::types::Provenance::User,
        };
        self.busy = true;
        self.error = None;
        let context = self.context.clone();
        let weak = cx.entity().downgrade();
        crate::windows::types::commit(
            context.clone(),
            format!("Create structure {name}"),
            vec![
                kirin_app::knowledge::types::TypeEdit::Set(id, def),
                kirin_app::knowledge::types::TypeEdit::Apply(
                    range,
                    DataType::Typed { id, count: 1 },
                ),
            ],
            window,
            cx,
            move |error, window, cx| {
                let _ = weak.update(cx, |form, cx| {
                    form.busy = false;
                    form.error = error.clone();
                    cx.notify();
                });

                if error.is_none() {
                    window.remove_window();
                    crate::windows::types::open(context, Some(id), cx);
                }
            },
        );
        cx.notify();
    }
}
impl TypeForm {
    // Describes what applying the typed text would define, or the parse error.
    fn preview(&self, cx: &App) -> Option<String> {
        let text = self.data_type.read(cx).value().trim().to_owned();

        if text.is_empty() {
            return None;
        }
        let program = &self.context.program;
        let types = current_types(&program.image, program, cx);
        let kind = match DataType::parse_with(&text, &types) {
            Ok(kind) => kind,
            Err(error) => return Some(error),
        };
        let spelled = kind.spelled(&types);
        let fields = match kind {
            DataType::Typed { id, .. } => match types.get(id).map(|d| &d.kind) {
                Some(
                    kirin_core::types::TypeKind::Struct { fields, .. }
                    | kirin_core::types::TypeKind::Union { fields, .. },
                ) => format!(" · {} fields", fields.len()),
                _ => String::new(),
            },
            _ => String::new(),
        };
        let Some(unit) = kind.unit(program.layout, &types) else {
            return Some(format!("{spelled}: extends through its terminator."));
        };
        let start = self.context.address();
        Some(
            match self
                .context
                .selection
                .byte_len()
                .filter(|_| self.context.selection.is_range())
            {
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
            },
        )
    }
}

impl TypeForm {
    fn buttons(&self, form: &Entity<Self>) -> AnyElement {
        let (apply, structure) = (form.clone(), form.clone());
        div()
            .flex()
            .gap_2()
            .when_some(self.structure_length(), |row, length| {
                row.child(
                    Button::new("new-structure-here")
                        .ghost()
                        .label(format!("New structure of 0x{length:x} bytes"))
                        .tooltip("Create an empty structure the size of the selection, type the selection with it and edit it")
                        .disabled(self.busy)
                        .on_click(move |_, window, cx| {
                            structure.update(cx, |this, cx| this.new_structure(window, cx))
                        }),
                )
            })
            .child(
                Button::new("apply-classification")
                    .primary()
                    .label(if self.busy { "Applying…" } else { "Apply" })
                    .disabled(self.busy)
                    .on_click(move |_, window, cx| {
                        apply.update(cx, |this, cx| this.submit(window, cx))
                    }),
            )
            .into_any_element()
    }
}

impl Render for TypeForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(div().text_sm().child("Type"))
                    .child(
                        Input::new(&self.data_type)
                            .font_family(cx.theme().mono_font_family.clone())
                            .disabled(self.busy)
                            .list(&self.types),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(self.preview(cx).unwrap_or_else(|| {
                                if self.context.selection.is_range() {
                                    "Items of this type fill the selection. A string fills it as one item."
                                } else {
                                    "Defines one item. A string extends through its terminator."
                                }
                                .into()
                            })),
                    ),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child("Changes can be undone. Source bytes are not modified."),
            )
            .children(
                self.error
                    .clone()
                    .map(|error| div().text_sm().text_color(cx.theme().danger).child(error)),
            )
    }
}
