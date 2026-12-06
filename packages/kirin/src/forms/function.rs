//! Creates and deletes functions and provides the Edit function form.
//!
//! The form edits the name and signature of a function together with its bounds, so a name
//! typed in either field is the one that is saved.
//!
//! Each edit is a single project assertion that can be undone and that applies over the
//! analysis results.

use crate::{
    panel_hub,
    project::knowledge,
    widgets::{alerts, form_popover},
};
use gpui_kit::{
    component::{
        ActiveTheme, Disableable,
        button::{Button, ButtonVariants},
        checkbox::Checkbox,
        input::{Input, InputEvent, InputState},
        list::ListState,
        tab::{Tab, TabBar},
    },
    prelude::FluentBuilder,
    *,
};
use kirin_app::{
    context::ProgramContext,
    knowledge::{FunctionEdit, Prototype},
    types::c,
};
use kirin_core::types::{Signature, Spelling, TypeExpr, TypeTable};
use std::{path::PathBuf, sync::Arc};

fn document(
    context: &ProgramContext,
    window: &mut Window,
    cx: &mut App,
) -> Option<Arc<kirin_app::knowledge::Knowledge>> {
    let image = &context.program.image;
    let document = knowledge::snapshot(image, cx).filter(|_| knowledge::ready(image, cx));
    if document.is_none() {
        crate::widgets::alerts::toast(
            window,
            crate::widgets::alerts::Tone::Warning,
            "Project knowledge is busy or unavailable.",
            cx,
        );
    }
    document
}

// Runs `work` on a background thread to commit an edit and reports any error as a toast.
fn commit(
    image: String,
    window: &mut Window,
    cx: &mut App,
    work: impl FnOnce() -> Result<kirin_app::knowledge::Knowledge, String> + Send + 'static,
) {
    panel_hub::hub(cx).update(cx, |hub, cx| {
        if let Some(state) = hub.knowledge.get_mut(&image) {
            state.busy = true;
        }
        cx.notify();
    });
    let work = cx.background_executor().spawn(async move { work() });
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

/// Creates a function at the cursor.
///
/// Undecoded bytes are disassembled along the flow from the cursor in the same step. The
/// function ends at the last reachable instruction before the next function.
pub fn create(context: ProgramContext, source: Option<PathBuf>, window: &mut Window, cx: &mut App) {
    let program = context.program.clone();
    let start = kirin_app::program_view::cursor::item_span(&program, context.address()).start;

    if program.functions.starting_at(start).is_some() {
        crate::widgets::alerts::toast(
            window,
            crate::widgets::alerts::Tone::Info,
            format!("A function already starts at 0x{start:x}."),
            cx,
        );
        return;
    }
    if program.data.iter().any(|d| d.address == start) {
        crate::widgets::alerts::toast(
            window,
            crate::widgets::alerts::Tone::Error,
            "A function cannot start on data. Undefine it first (U).",
            cx,
        );
        return;
    }
    let Some(document) = document(&context, window, cx) else {
        return;
    };
    let Some(source) = source else {
        crate::widgets::alerts::toast(
            window,
            crate::widgets::alerts::Tone::Error,
            "Creating a function requires the original binary.",
            cx,
        );
        return;
    };

    // Inherit the ISA mode of the surrounding function on images where functions have a mode.
    let isa = program.function_at(start).and_then(|f| f.isa.clone());
    let decoded = program
        .instructions
        .binary_search_by_key(&start, |i| i.address)
        .is_ok();
    commit(program.image.clone(), window, cx, move || {
        let reach = kirin_app::classification::reachable_code(&source, &program, start, decoded)?;
        let end = reach.iter().map(|r| r.end).max().unwrap_or(start + 1);
        let code = if decoded { vec![] } else { reach };

        for range in &code {
            kirin_app::classification::validate_decode(&source, &program, range.clone())?;
        }
        document.edit_function(
            document.revision(),
            &program,
            start,
            Some(FunctionEdit {
                end: Some(end),
                isa,
                ..Default::default()
            }),
            Default::default(),
            &code,
        )
    });
}

/// Deletes the function containing the cursor.
///
/// The code of the function is kept.
pub fn delete(context: ProgramContext, window: &mut Window, cx: &mut App) {
    let program = context.program.clone();
    let Some(start) = program.function_at(context.address()).map(|f| f.start) else {
        crate::widgets::alerts::toast(
            window,
            crate::widgets::alerts::Tone::Info,
            "The cursor is not in a function.",
            cx,
        );
        return;
    };
    let Some(document) = document(&context, window, cx) else {
        return;
    };
    commit(program.image.clone(), window, cx, move || {
        document.edit_function(
            document.revision(),
            &program,
            start,
            Some(FunctionEdit {
                deleted: true,
                ..Default::default()
            }),
            Default::default(),
            &[],
        )
    });
}

struct EditForm {
    context: ProgramContext,
    source: Option<PathBuf>,
    start: u64,
    name: Entity<InputState>,
    signature: Entity<InputState>,

    /// Function name as it appears in the signature, which follows the Name field.
    declared: String,

    /// Signature text without the function name when the form opened, to detect a change.
    original: String,

    /// If true, a signature is saved, so an empty signature field clears it.
    saved: bool,

    /// Project types when the form opened, which the signature is completed against.
    table: TypeTable,
    types: Entity<ListState<crate::widgets::type_completion::TypeList>>,
    end: Entity<InputState>,
    noreturn: bool,

    /// Instruction set chosen on ARM raw images, either "arm" or "thumb".
    isa: Option<String>,
    arm: bool,
    busy: bool,
    error: Option<String>,
}

/// Opens the Edit function form for the function at the cursor of `context`.
///
/// The form edits the name, the signature, the end, the does-not-return flag and, on ARM raw
/// images, the instruction set.
///
/// The signature starts from the saved one. Otherwise it starts from the prototype last
/// decompiled this session, or from `fallback`, such as the prototype of a call.
pub fn open_edit(
    context: ProgramContext,
    source: Option<PathBuf>,
    fallback: Option<String>,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(function) = context.program.function_at(context.address()).cloned() else {
        crate::widgets::alerts::toast(
            window,
            crate::widgets::alerts::Tone::Info,
            "The cursor is not in a function. Create one with P.",
            cx,
        );
        return;
    };
    let Some(document) = document(&context, window, cx) else {
        return;
    };
    let program = &context.program;
    let display_name = kirin_app::symbols::name(program, Some(&document), function.start)
        .unwrap_or(&function.name)
        .to_owned();
    let table = document.types(program);
    let saved = document
        .signature(&program.location(function.start))
        .map(|signature| {
            table.declare(
                &TypeExpr::Function(Box::new(signature)),
                &display_name,
                Spelling::C,
            )
        });
    let text = saved
        .clone()
        .or_else(|| {
            let image = program.image.clone();
            let decompiled = panel_hub::hub(cx)
                .read(cx)
                .signatures
                .get(&(image, function.start));
            decompiled.cloned()
        })
        .or(fallback)
        .map(|text| named(text, &display_name, &table, program.layout))
        .unwrap_or_default();
    let title = format!("Edit function: {display_name}");
    form_popover::open(title, px(560.), window, cx, move |window, cx| {
        let name = cx.new(|cx| InputState::new(window, cx).default_value(display_name.clone()));
        let signature = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(text.clone())
                .placeholder("Decided by the decompiler")
        });
        let end = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(format!("0x{:x}", function.end))
                .placeholder("Exclusive end address")
        });
        let types = {
            let table = table.clone();
            crate::widgets::type_completion::list(
                &signature,
                Default::default(),
                context.program.layout,
                std::rc::Rc::new(move |_| table.clone()),
                window,
                cx,
            )
        };
        let arm = context
            .program
            .raw_image
            .as_ref()
            .is_some_and(|raw| raw.isa.is_some());
        let isa = function.isa.clone().or_else(|| {
            context
                .program
                .raw_image
                .as_ref()
                .and_then(|raw| raw.isa.clone())
        });
        let form = cx.new(|cx| {
            for input in [&name, &signature, &end] {
                cx.subscribe_in(
                    input,
                    window,
                    |this: &mut EditForm, input, event, window, cx| match event {
                        InputEvent::PressEnter { .. } => this.save(window, cx),
                        InputEvent::Change if *input == this.name => this.name_changed(window, cx),
                        InputEvent::Change if *input == this.signature => {
                            this.signature_changed(window, cx)
                        }
                        _ => {}
                    },
                )
                .detach();
            }
            EditForm {
                original: without_name(&text, &display_name),
                declared: display_name,
                context,
                source,
                start: function.start,
                name,
                signature,
                saved: saved.is_some(),
                table,
                types,
                end,
                noreturn: function.noreturn,
                isa,
                arm,
                busy: false,
                error: None,
            }
        });
        let field = form.read(cx).name.clone();
        field.update(cx, |name, cx| name.focus(window, cx));
        let (footer, busy) = (form.clone(), form.clone());
        form_popover::Content::new(form)
            .busy(move |cx| busy.read(cx).busy)
            .footer(move |_, cx| {
                let busy = footer.read(cx).busy;
                let save = footer.clone();
                form_popover::buttons(
                    None,
                    Button::new("save-function")
                        .primary()
                        .tooltip("Save (Enter)")
                        .label(if busy { "Saving…" } else { "Save" })
                        .disabled(busy)
                        .on_click(move |_, window, cx| {
                            save.update(cx, |form, cx| form.save(window, cx));
                        }),
                    busy,
                )
            })
    });
}

// Returns `text` with its function name replaced by `name`.
//
// The decompiler may print a function under an older name, and the form shows the name that
// is current.
fn named(
    text: String,
    name: &str,
    table: &TypeTable,
    layout: kirin_core::data::DataLayout,
) -> String {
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

// Returns `text` without the function name `name` and with whitespace collapsed.
fn without_name(text: &str, name: &str) -> String {
    let mut text = text.to_owned();

    if let Some(span) = c::function_name_span(&text, name) {
        text.replace_range(span, "");
    }
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn parse_address(text: &str) -> Option<u64> {
    let text = text.trim();
    let digits = text
        .strip_prefix("0x")
        .or_else(|| text.strip_prefix("0X"))
        .unwrap_or(text);
    u64::from_str_radix(digits, 16).ok()
}

impl EditForm {
    // Writes the name typed in the Name field into the signature.
    fn name_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.name.read(cx).value().trim().to_owned();

        if name.is_empty() || name == self.declared {
            return;
        }
        let mut text = self.signature.read(cx).value().to_string();

        if let Some(span) = c::function_name_span(&text, &self.declared) {
            text.replace_range(span, &name);
            self.signature
                .update(cx, |input, cx| input.set_value(text, window, cx));
        }
        self.declared = name;
    }

    // Takes a name typed in the signature into the Name field.
    fn signature_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.signature.read(cx).value().to_string();

        if c::function_name_span(&text, &self.declared).is_some() {
            return;
        }
        let name = match c::parse_declaration(&text, &self.table, self.context.program.layout) {
            Ok((name, TypeExpr::Function(_))) if !name.is_empty() => name,
            _ => return,
        };
        self.declared = name.clone();
        self.name
            .update(cx, |input, cx| input.set_value(name, window, cx));
    }

    // Returns the signature change to save, or an error if the signature does not parse.
    fn signature_edit(
        &self,
        table: &TypeTable,
        cx: &App,
    ) -> Result<Option<Option<Signature>>, String> {
        let text = self.signature.read(cx).value().trim().to_owned();

        if without_name(&text, &self.declared) == self.original {
            return Ok(None);
        }
        if text.is_empty() {
            return Ok(self.saved.then_some(None));
        }
        c::parse_prototype(&text, &self.declared, table, self.context.program.layout)
            .map(|signature| Some(Some(signature)))
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(end) = parse_address(&self.end.read(cx).value()) else {
            self.error = Some("The end must be a hexadecimal address.".into());
            cx.notify();
            return;
        };

        if end <= self.start {
            self.error = Some("The end must be after the start.".into());
            cx.notify();
            return;
        }
        let image = self.context.program.image.clone();
        let Some(document) =
            knowledge::snapshot(&image, cx).filter(|_| knowledge::ready(&image, cx))
        else {
            self.error = Some("Project knowledge is busy or unavailable.".into());
            cx.notify();
            return;
        };
        let program = self.context.program.clone();
        let signature = match self.signature_edit(&document.types(&program), cx) {
            Ok(signature) => signature,
            Err(error) => {
                self.error = Some(error);
                cx.notify();
                return;
            }
        };
        let start = self.start;
        let mut edit = document
            .function_edits(&program)
            .ok()
            .and_then(|edits| edits.get(&start).cloned())
            .unwrap_or_default();
        let current = program.functions.starting_at(start);

        if current.is_none_or(|f| f.end != end) {
            edit.end = Some(end);
        }
        if current.is_none_or(|f| f.noreturn != self.noreturn) {
            edit.noreturn = Some(self.noreturn);
        }
        if self.arm && current.is_none_or(|f| f.isa != self.isa) {
            edit.isa = self.isa.clone();
        }
        let name = self.name.read(cx).value().to_string();
        let known = kirin_app::symbols::name(&program, Some(&document), start).map(str::to_owned);
        let name = (known.as_deref() != Some(name.trim())).then_some(name);
        self.busy = true;
        self.error = None;
        panel_hub::hub(cx).update(cx, |hub, cx| {
            if let Some(state) = hub.knowledge.get_mut(&image) {
                state.busy = true;
            }
            cx.notify();
        });
        let work = cx.background_executor().spawn(async move {
            let edit = (edit != FunctionEdit::default()).then_some(edit);
            let prototype = Prototype { name, signature };
            document.edit_function(document.revision(), &program, start, edit, prototype, &[])
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            let _ = cx.update(|window, cx| {
                let error = knowledge::finish(&image, result, false, cx);
                let _ = this.update(cx, |this, cx| {
                    this.busy = false;
                    this.error = error;

                    if this.error.is_none() {
                        form_popover::close(window, cx);
                    } else {
                        cx.notify();
                    }
                });
            });
        })
        .detach();
        cx.notify();
    }

    /// Sets the end field to the last instruction reachable from the start.
    fn fit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(source) = self.source.clone() else {
            self.error = Some("Fitting the end requires the original binary.".into());
            cx.notify();
            return;
        };
        let program = self.context.program.clone();
        let start = self.start;
        let work = cx.background_executor().spawn(async move {
            kirin_app::classification::reachable_code(&source, &program, start, true)
        });
        self.busy = true;
        cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = false;

                match result {
                    Ok(ranges) => {
                        if let Some(end) = ranges.iter().map(|r| r.end).max() {
                            this.end.update(cx, |input, cx| {
                                input.set_value(format!("0x{end:x}"), window, cx)
                            });
                        }
                        this.error = None;
                    }
                    Err(error) => this.error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

impl Render for EditForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let label = |text: &'static str| {
            div()
                .w(px(112.))
                .flex_shrink_0()
                .text_sm()
                .font_weight(FontWeight::MEDIUM)
                .child(text)
        };
        let mono = cx.theme().mono_font_family.clone();
        let row = || div().flex().items_center().gap_2();
        let mut body = div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                row()
                    .child(label("Name"))
                    .child(Input::new(&self.name).disabled(self.busy)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .child(
                        row()
                            .child(label("Signature"))
                            .child(
                                Input::new(&self.signature)
                                    .font_family(mono.clone())
                                    .disabled(self.busy)
                                    .list(&self.types),
                            )
                            .when(self.saved, |row| {
                                row.child(
                                    Button::new("reset-signature")
                                        .outline()
                                        .label("Reset")
                                        .tooltip("Use the decompiler's signature")
                                        .disabled(self.busy)
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.signature.update(cx, |input, cx| {
                                                input.set_value("", window, cx)
                                            });
                                        })),
                                )
                            }),
                    )
                    .child(
                        div()
                            .pl(px(112. + 8.))
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(
                                "Parameter names and types replace the decompiler's. \
                                 Leave empty to let the decompiler decide.",
                            ),
                    ),
            )
            .child(
                row().child(label("Start")).child(
                    div()
                        .text_sm()
                        .font_family(mono.clone())
                        .child(format!("0x{:x}", self.start)),
                ),
            )
            .child(
                row()
                    .child(label("End"))
                    .child(Input::new(&self.end).font_family(mono).disabled(self.busy))
                    .child(
                        Button::new("fit-function")
                            .outline()
                            .label("Fit to code")
                            .tooltip("End after the last instruction reachable from the start")
                            .disabled(self.busy)
                            .on_click(cx.listener(|this, _, window, cx| this.fit(window, cx))),
                    ),
            )
            .child(
                row().child(label("")).child(
                    Checkbox::new("function-noreturn")
                        .label("Does not return")
                        .checked(self.noreturn)
                        .disabled(self.busy)
                        .on_click(cx.listener(|this, checked: &bool, _, cx| {
                            this.noreturn = *checked;
                            cx.notify();
                        })),
                ),
            );
        if self.arm {
            let selected = usize::from(self.isa.as_deref() == Some("thumb"));
            body = body.child(
                row().child(label("Instruction set")).child(
                    TabBar::new("function-isa")
                        .segmented()
                        .selected_index(selected)
                        .child(Tab::new().label("ARM"))
                        .child(Tab::new().label("Thumb"))
                        .on_click(cx.listener(|this, index: &usize, _, cx| {
                            this.isa = Some(if *index == 1 { "thumb" } else { "arm" }.into());
                            cx.notify();
                        })),
                ),
            );
        }
        body.children(self.error.clone().map(|error| {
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
