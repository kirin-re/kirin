//! Creates and deletes functions and provides the Edit function form.
//!
//! Each edit is a single project assertion that can be undone and that applies over the
//! analysis results.

use crate::{panel_hub, project::knowledge};
use gpui_kit::{
    component::{
        Disableable,
        button::{Button, ButtonVariants},
        checkbox::Checkbox,
        input::{Input, InputState},
        tab::{Tab, TabBar},
    },
    *,
};
use kirin_app::{context::ProgramContext, knowledge::FunctionEdit};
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
            None,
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
            None,
            &[],
        )
    });
}

struct EditForm {
    context: ProgramContext,
    source: Option<PathBuf>,
    start: u64,
    name: Entity<InputState>,
    end: Entity<InputState>,
    noreturn: bool,

    /// Instruction set chosen on ARM raw images, either "arm" or "thumb".
    isa: Option<String>,
    arm: bool,
    busy: bool,
    error: Option<String>,
}

/// Opens the Edit function form for the function at the cursor.
///
/// The form edits the name, the end, the does-not-return flag and, on ARM raw images, the
/// instruction set.
pub fn open_edit(
    context: ProgramContext,
    source: Option<PathBuf>,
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

    if document(&context, window, cx).is_none() {
        return;
    }
    let knowledge = knowledge::snapshot(&context.program.image, cx);
    let display_name =
        kirin_app::symbols::name(&context.program, knowledge.as_deref(), function.start)
            .unwrap_or(&function.name)
            .to_owned();
    let title = format!("Edit function: {display_name}");
    let key = format!("function:{}:{:x}", context.program.image, function.start);
    crate::widgets::dialog_window::open(
        key,
        title,
        size(px(460.), px(330.)),
        window,
        cx,
        move |window, cx| {
            let name = cx.new(|cx| InputState::new(window, cx).default_value(display_name.clone()));
            let end = cx.new(|cx| {
                InputState::new(window, cx)
                    .default_value(format!("0x{:x}", function.end))
                    .placeholder("Exclusive end address")
            });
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
                for input in [&name, &end] {
                    cx.subscribe_in(
                        input,
                        window,
                        |this: &mut EditForm,
                         _,
                         event: &gpui_kit::component::input::InputEvent,
                         window,
                         cx| {
                            if matches!(
                                event,
                                gpui_kit::component::input::InputEvent::PressEnter { .. }
                            ) {
                                this.save(window, cx);
                            }
                        },
                    )
                    .detach();
                }
                EditForm {
                    context,
                    source,
                    start: function.start,
                    name,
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
            crate::widgets::dialog_window::Content::new(form)
                .busy(move |cx| busy.read(cx).busy)
                .footer(move |_, cx| {
                    let busy = footer.read(cx).busy;
                    let save = footer.clone();
                    div()
                        .flex()
                        .gap_2()
                        .child(
                            Button::new("cancel-function")
                                .ghost()
                                .label("Cancel")
                                .disabled(busy)
                                .on_click(|_, window, _| window.remove_window()),
                        )
                        .child(
                            Button::new("save-function")
                                .primary()
                                .tooltip("Save (Enter)")
                                .label(if busy { "Saving…" } else { "Save" })
                                .disabled(busy)
                                .on_click(move |_, window, cx| {
                                    save.update(cx, |form, cx| form.save(window, cx));
                                }),
                        )
                        .into_any_element()
                })
        },
    );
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
            document.edit_function(document.revision(), &program, start, edit, name, &[])
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            let _ = cx.update(|window, cx| {
                let error = knowledge::finish(&image, result, false, cx);
                let _ = this.update(cx, |this, cx| {
                    this.busy = false;
                    this.error = error;

                    if this.error.is_none() {
                        window.remove_window();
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
        let label = |text: &'static str| div().w(px(90.)).flex_shrink_0().text_sm().child(text);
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
                row()
                    .child(label("Start"))
                    .child(div().text_sm().child(format!("0x{:x}", self.start))),
            )
            .child(
                row()
                    .child(label("End"))
                    .child(Input::new(&self.end).disabled(self.busy))
                    .child(
                        Button::new("fit-function")
                            .ghost()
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
        if let Some(error) = &self.error {
            body = body.child(div().text_sm().child(error.clone()));
        }
        body
    }
}
