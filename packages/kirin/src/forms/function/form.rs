//! The Edit function… form.
//!
//! It edits the function's name, signature, end and does-not-return flag, and on ARM raw images its
//! instruction set. The name field and the name in the signature stay in step, so whichever the
//! user typed in last is saved.

use std::path::PathBuf;
use std::sync::Arc;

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
use crate::forms::knowledge;
use crate::forms::style::*;
use crate::widgets::controls::ErrorLineProps;

/// Opens the form for the function that holds the cursor.
///
/// `source` is the file the engine reads, which Fit to code needs. `at` is the window that the form
/// and its toasts appear in.
///
/// The signature starts from the saved one if there is one. Otherwise it starts from the prototype
/// last decompiled this session, and failing that from `fallback`, the prototype a call reads the
/// function with.
pub fn edit(
    app: App,
    context: ProgramContext,
    source: Option<PathBuf>,
    fallback: Option<String>,
    at: Option<WindowId>,
) {
    let Some(function) = context.program.function_at(context.address()).cloned() else {
        app.toasts.show(
            at,
            Tone::Info,
            "The cursor is not in a function. Create one with P.",
        );
        return;
    };
    let Some(document) = super::document(app, &context, at) else {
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
        table: Arc::new(table),
    };
    let title = format!("Edit function: {}", start.name);
    frame::popover(at, 560.0, move || {
        view! {
            EditForm(context, source, function, start, title)
        }
    });
}

/// The values a function form starts from.
struct Start {
    name: String,
    /// The signature as C, with the function named `name`. Empty when no signature is known.
    signature: String,
    /// If true, a signature is saved, so an empty field clears it.
    saved: bool,
    /// The project's types when the form opened, which the signature is read against.
    table: Arc<TypeTable>,
}

/// Returns `text` with its function name replaced by `name`.
///
/// The decompiler may have printed the function under an older name.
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

/// Returns `text` without the function name `name`, with its whitespace collapsed.
///
/// Comparing two such texts shows whether the signature changed.
fn without_name(text: &str, name: &str) -> String {
    let mut text = text.to_owned();
    if let Some(span) = c::function_name_span(&text, name) {
        text.replace_range(span, "");
    }
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Returns the signature change `text` asks for.
///
/// Returns `None` when it is unchanged from `original`, and `Some(None)` to clear a saved one.
/// Returns an error when the text does not parse.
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

/// Parses an address in hexadecimal, with or without `0x`.
pub(crate) fn parse_address(text: &str) -> Option<u64> {
    let text = text.trim();
    let digits = text
        .strip_prefix("0x")
        .or_else(|| text.strip_prefix("0X"))
        .unwrap_or(text);
    u64::from_str_radix(digits, 16).ok()
}

/// Returns what the form's values change, given the function as analysis has it now.
///
/// Returns an error saying why they cannot be saved.
fn changes(
    current: Option<&Function>,
    mut edit: FunctionEdit,
    start: u64,
    end: &str,
    noreturn: bool,
    isa: Option<(bool, Option<String>)>,
) -> Result<FunctionEdit, String> {
    let end = parse_address(end).ok_or("The end must be a hexadecimal address.")?;
    if end <= start {
        return Err("The end must be after the start.".into());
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
    // The function name as the signature spells it, which follows the Name field.
    let declared = StoredValue::new_local(name.clone());
    let name_value = RwSignal::new_local(name);
    let signature = RwSignal::new_local(signature_text);
    // A name typed in the Name field goes into the signature.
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
    // A name typed in the signature goes into the Name field.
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
    let busy = RwSignal::new_local(false);
    let error = RwSignal::new_local(None::<String>);
    let first = NodeRef::new();
    autofocus(first);

    let save = {
        let context = context.clone();
        let window = window.clone();
        let initial_isa = initial_isa.clone();
        move || {
            if busy.get_untracked() {
                return;
            }
            let image = context.program.image.clone();
            let Some(document) = crate::project::knowledge::document(&image) else {
                error.set(Some("Project knowledge is busy or unavailable.".into()));
                return;
            };
            let program = Arc::clone(&context.program);
            let saved = document
                .function_edits(&program)
                .ok()
                .and_then(|edits| edits.get(&start).cloned())
                .unwrap_or_default();
            // A segmented choice: clicking the chosen one again leaves it chosen.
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
                    error.set(Some(failed));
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
                    error.set(Some(failed));
                    return;
                }
            };
            let typed = name_value.get_untracked();
            let known =
                kirin_app::symbols::name(&program, Some(&document), start).map(str::to_owned);
            let renamed = (known.as_deref() != Some(typed.trim())).then_some(typed);
            busy.set(true);
            error.set(None);
            let window = window.clone();
            knowledge::commit(
                image,
                move || {
                    let edit = (edit != FunctionEdit::default()).then_some(edit);
                    let prototype = Prototype {
                        name: renamed,
                        signature,
                    };
                    document.edit_function(
                        document.revision(),
                        &program,
                        start,
                        edit,
                        prototype,
                        &[],
                    )
                },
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
    // Fit to code: the end after the last instruction reachable from the start.
    let fit = {
        let program = Arc::clone(&context.program);
        move || {
            let Some(source) = source.clone() else {
                error.set(Some("Fitting the end requires the original binary.".into()));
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
    view! {
        FormFrame(title = title, busy = busy) {
            FormBody {
                column(class = "kirin-form-rows", on:key_down = on_key) {
                    FormRow(label = "Name") {
                        Input(value = name_value, node_ref = first, disabled = busy, label = "Name")
                    }
                    FormRow(label = "Signature") {
                        TypeInput(
                            value = signature,
                            types = types,
                            layout = layout,
                            on_submit = on_submit,
                            placeholder = "Decided by the decompiler",
                            disabled = busy,
                            label = "Signature",
                            class = "kirin-mono kirin-grow"
                        )
                    }
                    FormRow(label = "Start") {
                        text(class = "kirin-mono") {{format!("0x{start:x}")}}
                    }
                    FormRow(label = "End") {
                        Input(
                            value = end,
                            disabled = busy,
                            placeholder = "Exclusive end address",
                            label = "End",
                            class = "kirin-mono"
                        )
                        Tooltip {
                            TooltipTrigger {
                                Button(
                                    variant = ButtonVariant::Outline,
                                    size = ButtonSize::Sm,
                                    disabled = busy,
                                    on:click = move |_| fit()
                                ) {"Fit to code"}
                            }
                            TooltipContent {"End after the last instruction reachable from the start"}
                        }
                    }
                    FormRow(label = "") {
                        label(class = "kirin-check") {
                            Checkbox(checked = noreturn, disabled = busy)
                            text {"Does not return"}
                        }
                    }
                    if move || arm {
                        FormRow(label = "Instruction set") {
                            ToggleGroup(value = isa, variant = ToggleVariant::Outline, size = ToggleSize::Sm, disabled = busy, label = "Instruction set") {
                                ToggleGroupItem(value = "arm") {"ARM"}
                                ToggleGroupItem(value = "thumb") {"Thumb"}
                            }
                        }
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
                        Button(size = ButtonSize::Sm, disabled = busy, on:click = move |_| save()) {
                            {move || if busy.get() { "Saving…" } else { "Save" }}
                        }
                    }
                    TooltipContent {"Save (Enter)"}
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
