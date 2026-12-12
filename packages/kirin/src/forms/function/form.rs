//! Edit function… form for the name, signature, end, and does-not-return flag of a function.
//!
//! For a raw image with an instruction set, the form also chooses ARM or Thumb. The name field and
//! the name in the signature follow each other. Whichever was typed last is saved.

use std::path::PathBuf;
use std::sync::Arc;

use kirin_app::commands;
use kirin_app::context::ProgramContext;
use std::rc::Rc;

use crate::state::App;
use crate::widgets::alerts::Tone;
use crate::widgets::type_input::TypeInputProps;
use kirin_app::knowledge::{FunctionEdit, Prototype};
use kirin_app::types::c;
use kirin_core::data::DataLayout;
use kirin_core::program::Function;
use kirin_core::types::{Signature, Spelling, TypeExpr, TypeTable};
use zgui::prelude::*;
use zgui::reactive::{RenderEffect, UnsyncCallback};
use zgui_ui::prelude::*;

use crate::forms::frame::{self, *};
use crate::forms::style::*;
use crate::project::knowledge;
use crate::widgets::controls::ErrorLineProps;

/// Opens the form for the function at the cursor.
///
/// `source` is the file that the engine reads, which Fit to code needs. `at` is the window where
/// the form and its toasts appear.
///
/// The form starts from the saved signature if there is one. Otherwise, it starts from the
/// prototype last decompiled in this session. Failing that, it starts from `fallback`, the
/// prototype with which a call reads the function.
pub fn edit(
    context: ProgramContext,
    source: Option<PathBuf>,
    fallback: Option<String>,
    at: Option<WindowId>,
) {
    let app = App::get();
    let Some(function) = context.program.function_at(context.address()).cloned() else {
        let text = match app.keymap.label(&commands::CREATE_FUNCTION.id) {
            Some(key) => tr!("form-not-in-function-create-key", key = key),
            None => tr!("form-not-in-function-create"),
        };
        app.toasts.show(at, Tone::Info, text);
        return;
    };
    let Some(document) = super::document(&context, at) else {
        return;
    };
    let program = &context.program;
    let name = kirin_app::symbols::name(program, Some(&document), function.start)
        .unwrap_or(&function.name)
        .to_owned();
    let table = document.types(program);
    let saved = document
        .signature(&program.location(function.start))
        .map(|signature| {
            table.declare(&TypeExpr::Function(Box::new(signature)), &name, Spelling::C)
        });
    let decompiled = app.hub.signatures.with_untracked(|signatures| {
        signatures
            .get(&(program.image.clone(), function.start))
            .cloned()
    });
    let signature = saved
        .clone()
        .or(decompiled)
        .or(fallback)
        .map(|text| named(text, &name, &table, program.layout))
        .unwrap_or_default();
    let start = Start {
        name,
        signature,
        saved: saved.is_some(),
        table,
    };
    let title = tr!("form-function-title", name = start.name.as_str());
    frame::popover(at, 560.0, move || {
        view! {
            EditForm(context, source, function, start, title)
        }
    });
}

/// Values from which a function form starts.
struct Start {
    name: String,
    /// Signature as C with the function named `name`. It is empty if no signature is known.
    signature: String,
    /// If true, a signature is saved, and an empty field clears it.
    saved: bool,
    /// Types of the project when the form opened. The signature is read against them.
    table: Arc<TypeTable>,
}

/// Returns `text` with its function name replaced by `name`.
///
/// The decompiler may have printed the function under another name.
fn named(text: String, name: &str, table: &TypeTable, layout: DataLayout) -> String {
    if c::function_name_span(&text, name).is_some() {
        return text;
    }
    let printed = match c::parse_declaration(&text, table, layout) {
        Ok((printed, TypeExpr::Function(_))) => printed,
        _ => return text,
    };
    match c::function_name_span(&text, &printed) {
        Some(span) => {
            let mut text = text;
            text.replace_range(span, name);
            text
        }
        None => text,
    }
}

/// Returns `text` without the function name `name` and with its whitespace collapsed.
///
/// Comparing two such texts shows whether the signature changed.
fn without_name(text: &str, name: &str) -> String {
    let mut text = text.to_owned();
    if let Some(span) = c::function_name_span(&text, name) {
        text.replace_range(span, "");
    }
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Returns the change that `text` makes to the signature.
///
/// # Returns
///
/// - Returns `Ok(None)` if the signature is unchanged from `original`, or if `text` is empty and no
///   signature is saved.
/// - Returns `Ok(Some(None))` if `text` is empty and a signature is saved. This clears the saved
///   signature.
/// - Returns `Ok(Some(Some(signature)))` with the parsed signature otherwise.
///
/// # Errors
///
/// Returns an error if `text` does not parse as a prototype of `name`.
fn signature_edit(
    text: &str,
    name: &str,
    original: &str,
    saved: bool,
    table: &TypeTable,
    layout: DataLayout,
) -> Result<Option<Option<Signature>>, String> {
    let text = text.trim();
    if without_name(text, name) == original {
        return Ok(None);
    }
    if text.is_empty() {
        return Ok(saved.then_some(None));
    }
    c::parse_prototype(text, name, table, layout).map(|signature| Some(Some(signature)))
}

/// Parses an address in hexadecimal with or without `0x`.
pub(crate) fn parse_address(text: &str) -> Option<u64> {
    let text = text.trim();
    let digits = text
        .strip_prefix("0x")
        .or_else(|| text.strip_prefix("0X"))
        .unwrap_or(text);
    u64::from_str_radix(digits, 16).ok()
}

/// Returns the edit from `current`, the function as analysis has it now, to the values of the form.
///
/// The instruction set is compared only if `isa` is `Some((true, _))`.
///
/// # Errors
///
/// Returns an error if `end` is not a hexadecimal address or is not after `start`.
fn changes(
    current: Option<&Function>,
    mut edit: FunctionEdit,
    start: u64,
    end: &str,
    noreturn: bool,
    isa: Option<(bool, Option<String>)>,
) -> Result<FunctionEdit, String> {
    let end = parse_address(end).ok_or_else(|| tr!("form-function-end-invalid"))?;
    if end <= start {
        return Err(tr!("form-function-end-before-start"));
    }
    if current.is_none_or(|f| f.end != end) {
        edit.end = Some(end);
    }
    if current.is_none_or(|f| f.noreturn != noreturn) {
        edit.noreturn = Some(noreturn);
    }
    if let Some((true, isa)) = isa
        && current.is_none_or(|f| f.isa != isa)
    {
        edit.isa = isa;
    }
    Ok(edit)
}

#[component]
fn EditForm(
    context: ProgramContext,
    source: Option<PathBuf>,
    function: Function,
    start: Start,
    title: String,
) -> impl IntoView {
    let layout = context.program.layout;
    let Start {
        name,
        signature: signature_text,
        saved: signature_saved,
        table,
    } = start;
    let window = frame::use_close();
    let start = function.start;
    let arm = context
        .program
        .raw_image
        .as_ref()
        .is_some_and(|raw| raw.isa.is_some());
    let initial_isa = function.isa.clone().or_else(|| {
        context
            .program
            .raw_image
            .as_ref()
            .and_then(|raw| raw.isa.clone())
    });
    let original = without_name(&signature_text, &name);
    // Name that the signature contains. It follows the Name field.
    let declared = StoredValue::new_local(name.clone());
    let name_value = RwSignal::new_local(name);
    let signature = RwSignal::new_local(signature_text);
    // A name typed in the Name field is copied into the signature.
    let name_follows = RenderEffect::new(move |first: Option<()>| {
        let typed = name_value.get().trim().to_owned();
        if first.is_none() || typed.is_empty() || declared.get_value() == typed {
            return;
        }
        let mut text = signature.get_untracked();
        if let Some(span) = c::function_name_span(&text, &declared.get_value()) {
            text.replace_range(span, &typed);
            signature.set(text);
        }
        declared.set_value(typed);
    });
    on_cleanup_local(move || drop(name_follows));
    // A name typed in the signature is copied into the Name field.
    let signature_follows = {
        let table = Arc::clone(&table);
        RenderEffect::new(move |first: Option<()>| {
            let text = signature.get();
            if first.is_none() || c::function_name_span(&text, &declared.get_value()).is_some() {
                return;
            }
            if let Ok((name, TypeExpr::Function(_))) = c::parse_declaration(&text, &table, layout)
                && !name.is_empty()
            {
                declared.set_value(name.clone());
                name_value.set(name);
            }
        })
    };
    on_cleanup_local(move || drop(signature_follows));
    let end = RwSignal::new_local(format!("0x{:x}", function.end));
    let noreturn = RwSignal::new_local(if function.noreturn {
        Checked::Yes
    } else {
        Checked::No
    });
    let isa = RwSignal::new_local(initial_isa.iter().cloned().collect::<Vec<String>>());
    let submission = Submission::new();
    let (busy, error) = (submission.busy, submission.error);
    let first = NodeRef::new();
    autofocus(first);

    let save = {
        let context = context.clone();
        let initial_isa = initial_isa.clone();
        move || {
            if submission.busy() {
                return;
            }
            let image = context.program.image.clone();
            let Some(document) = knowledge::document(&image) else {
                submission.fail(tr!("project-busy"));
                return;
            };
            let program = Arc::clone(&context.program);
            let saved = document
                .function_edits(&program)
                .ok()
                .and_then(|edits| edits.get(&start).cloned())
                .unwrap_or_default();
            // In a segmented control, clicking the chosen option again leaves it chosen.
            let chosen = isa
                .get_untracked()
                .into_iter()
                .next()
                .or_else(|| initial_isa.clone());
            let edit = match changes(
                program.functions.starting_at(start),
                saved,
                start,
                &end.get_untracked(),
                noreturn.get_untracked() == Checked::Yes,
                Some((arm, chosen)),
            ) {
                Ok(edit) => edit,
                Err(failed) => {
                    submission.fail(failed);
                    return;
                }
            };
            let signature = match signature_edit(
                &signature.get_untracked(),
                &declared.get_value(),
                &original,
                signature_saved,
                &document.types(&program),
                layout,
            ) {
                Ok(signature) => signature,
                Err(failed) => {
                    submission.fail(failed);
                    return;
                }
            };
            let typed = name_value.get_untracked();
            let known =
                kirin_app::symbols::name(&program, Some(&document), start).map(str::to_owned);
            let renamed = (known.as_deref() != Some(typed.trim())).then_some(typed);
            let window = window.clone();
            let edit = knowledge::edit(&image, move || {
                let edit = (edit != FunctionEdit::default()).then_some(edit);
                let prototype = Prototype {
                    name: renamed,
                    signature,
                };
                document.edit_function(document.revision(), &program, start, edit, prototype, &[])
            });
            submission.run(edit, move || window.close());
        }
    };
    // Fit to code sets the end after the last instruction reachable from the start.
    let fit = {
        let program = Arc::clone(&context.program);
        move || {
            let Some(source) = source.clone() else {
                error.set(Some(tr!("binary-unavailable")));
                return;
            };
            let program = Arc::clone(&program);
            busy.set(true);
            zgui::reactive::spawn_detached(async move {
                let result = blocking(move || {
                    kirin_app::classification::reachable_code(&source, &program, start, true)
                })
                .await;
                busy.try_set(false);
                match result {
                    Ok(ranges) => {
                        if let Some(last) = ranges.iter().map(|r| r.end).max() {
                            end.try_set(format!("0x{last:x}"));
                        }
                        error.try_set(None);
                    }
                    Err(failed) => {
                        error.try_set(Some(failed));
                    }
                }
            });
        }
    };
    let types: crate::widgets::type_input::TypeSource = Rc::new(move || Arc::clone(&table));
    let on_submit = {
        let save = save.clone();
        UnsyncCallback::new(move |()| save())
    };
    let on_key = on_enter(save.clone());
    view! {
        FormFrame(title = title, busy = busy) {
            FormBody {
                column(class = "kirin-form-rows", on:key_down = on_key) {
                    FormRow(label = tr!("column-name")) {
                        Input(value = name_value, node_ref = first, disabled = busy, label = tr!("column-name"))
                    }
                    FormRow(label = tr!("field-signature")) {
                        TypeInput(
                            value = signature,
                            types = types,
                            layout = layout,
                            on_submit = on_submit,
                            placeholder = tr!("form-function-signature-placeholder"),
                            disabled = busy,
                            label = tr!("field-signature"),
                            class = "kirin-mono kirin-grow"
                        )
                    }
                    FormRow(label = tr!("field-start")) {
                        text(class = "kirin-mono") {{format!("0x{start:x}")}}
                    }
                    FormRow(label = tr!("field-end")) {
                        Input(
                            value = end,
                            disabled = busy,
                            placeholder = tr!("form-function-end-placeholder"),
                            label = tr!("field-end"),
                            class = "kirin-mono"
                        )
                        Tooltip {
                            TooltipTrigger {
                                Button(
                                    variant = ButtonVariant::Outline,
                                    size = ButtonSize::Sm,
                                    disabled = busy,
                                    on:click = move |_| fit()
                                ) {{tr!("form-function-fit")}}
                            }
                            TooltipContent {{tr!("form-function-fit-tooltip")}}
                        }
                    }
                    FormRow(label = "") {
                        label(class = "kirin-check") {
                            Checkbox(checked = noreturn, disabled = busy)
                            text {{tr!("form-function-noreturn")}}
                        }
                    }
                    if move || arm {
                        FormRow(label = tr!("field-instruction-set")) {
                            ToggleGroup(value = isa, variant = ToggleVariant::Outline, size = ToggleSize::Sm, disabled = busy, label = tr!("field-instruction-set")) {
                                ToggleGroupItem(value = "arm") {"ARM"}
                                ToggleGroupItem(value = "thumb") {"Thumb"}
                            }
                        }
                    }
                }
                ErrorLine(error = error)
            }
            FormFooter {
                CancelButton(submission = submission)
                Tooltip {
                    TooltipTrigger {
                        SaveButton(submission = submission, on_save = UnsyncCallback::new(move |()| save()))
                    }
                    // Enter is a fixed key of the form, not a command of the keymap.
                    TooltipContent {{tr!("label-with-shortcut", label = tr!("save"), shortcut = "Enter")}}
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_read_with_or_without_a_prefix() {
        assert_eq!(parse_address("0x401000"), Some(0x401000));
        assert_eq!(parse_address(" 0X10 "), Some(0x10));
        assert_eq!(parse_address("ff"), Some(0xff));
        assert_eq!(parse_address("0xg"), None);
    }

    #[test]
    fn only_changed_values_are_saved() {
        let function = Function {
            name: "f".into(),
            start: 0x1000,
            end: 0x1040,
            blocks: Vec::new(),
            isa: None,
            noreturn: false,
            name_source: Default::default(),
        };
        let unchanged = changes(
            Some(&function),
            FunctionEdit::default(),
            0x1000,
            "0x1040",
            false,
            None,
        );
        assert_eq!(unchanged, Ok(FunctionEdit::default()));
        let shorter = changes(
            Some(&function),
            FunctionEdit::default(),
            0x1000,
            "1020",
            true,
            None,
        )
        .unwrap();
        assert_eq!(shorter.end, Some(0x1020));
        assert_eq!(shorter.noreturn, Some(true));
        assert_eq!(
            changes(
                Some(&function),
                FunctionEdit::default(),
                0x1000,
                "1000",
                false,
                None
            ),
            Err("The end must be after the start.".into())
        );
        assert_eq!(
            changes(
                Some(&function),
                FunctionEdit::default(),
                0x1000,
                "end",
                false,
                None
            ),
            Err("The end must be a hexadecimal address.".into())
        );
        let thumb = changes(
            Some(&function),
            FunctionEdit::default(),
            0x1000,
            "0x1040",
            false,
            Some((true, Some("thumb".into()))),
        )
        .unwrap();
        assert_eq!(thumb.isa.as_deref(), Some("thumb"));
    }
}
