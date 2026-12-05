//! Change a local's type, edit a function's signature and override one
//! call's signature: small forms over the decompiler, saved as project knowledge the
//! next decompile applies.
use crate::{panel_hub, project::knowledge};
use gpui_kit::{
    component::{
        ActiveTheme, Disableable,
        button::{Button, ButtonVariants},
        input::{Input, InputEvent, InputState},
        list::ListState,
    },
    prelude::FluentBuilder,
    *,
};
use kirin_application::{context::ProgramContext, knowledge::Knowledge, types::c};
use kirin_model::{
    decompiler::{DecompilerOutput, Variable},
    types::{Provenance, Signature, Spelling, TypeExpr, TypeKind},
};
use std::sync::Arc;

enum Target {
    Local {
        baseline: Box<DecompilerOutput>,
        variable: Variable,
        selector: String,
    },
    Signature {
        function: u64,
    },
    /// One call of `function`, at `address`.
    Call {
        function: u64,
        address: u64,
    },
}

struct Form {
    context: ProgramContext,
    document: Arc<Knowledge>,
    target: Target,
    input: Entity<InputState>,
    busy: bool,
    error: Option<String>,
    saved: bool,
    /// The project's types, which the text is checked and completed against.
    types: Entity<ListState<crate::widgets::type_completion::TypeList>>,
}

/// Retype the local the decompiler printed as `selector`.
pub fn retype(
    context: ProgramContext,
    baseline: DecompilerOutput,
    variable: Variable,
    selector: String,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(document) = knowledge::snapshot(&context.program.image, cx) else {
        return;
    };
    let types = document.types(&context.program);
    let saved = document
        .local_type(&baseline.function, &variable)
        .map(|record| types.declare(&record.ty, "", Spelling::Short));
    let initial = saved
        .clone()
        .or_else(|| variable.ty.clone())
        .unwrap_or_default();
    let title = format!("Change type of {selector}");
    open(
        title,
        context,
        document,
        Target::Local {
            baseline: Box::new(baseline),
            variable,
            selector,
        },
        initial,
        "Type, such as struct Node * or u32[4]",
        saved.is_some(),
        window,
        cx,
    );
}

/// Edit the signature of the function at `function`; `current` is the
/// prototype the decompiler printed.
pub fn edit_signature(
    context: ProgramContext,
    function: u64,
    name: String,
    current: Option<String>,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(document) = knowledge::snapshot(&context.program.image, cx) else {
        return;
    };
    let saved = document
        .signature(&context.program.location(function))
        .map(|signature| {
            document.types(&context.program).declare(
                &TypeExpr::Function(Box::new(signature)),
                &name,
                Spelling::C,
            )
        });
    let initial = saved.clone().or(current).unwrap_or_default();
    open(
        format!("Edit signature: {name}"),
        context,
        document,
        Target::Signature { function },
        initial,
        "long name(struct Node *list, int count)",
        saved.is_some(),
        window,
        cx,
    );
}

/// Edit the signature of the function starting at `function`, from outside
/// its decompile: the listing, the Inventory, a call in another function.
/// The form starts from the prototype last decompiled this session, else
/// `fallback` (a call's prototype).
pub fn edit_function(
    context: ProgramContext,
    function: u64,
    fallback: Option<String>,
    window: &mut Window,
    cx: &mut App,
) {
    let knowledge = knowledge::snapshot(&context.program.image, cx);
    let name = kirin_application::symbols::name(&context.program, knowledge.as_deref(), function)
        .map_or_else(|| format!("sub_{function:x}"), str::to_owned);
    let current = panel_hub::hub(cx)
        .read(cx)
        .signatures
        .get(&(context.program.image.clone(), function))
        .cloned()
        .or(fallback);
    edit_signature(context, function, name, current, window, cx);
}

/// Override the signature of one call of the function at `function`: the
/// prototype the decompiler reads that call with.
pub fn override_call_signature(
    context: ProgramContext,
    function: u64,
    call: kirin_model::decompiler::CallSite,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(document) = knowledge::snapshot(&context.program.image, cx) else {
        return;
    };
    // The name the decompiler gives the call (its callee's), kept in the text.
    let name = call
        .prototype
        .split('(')
        .next()
        .and_then(|head| head.rsplit([' ', '*']).next())
        .filter(|name| !name.is_empty())
        .unwrap_or("call")
        .to_owned();
    let saved = document
        .call_signature(&context.program.location(function), call.address)
        .map(|signature| {
            document.types(&context.program).declare(
                &TypeExpr::Function(Box::new(signature)),
                &name,
                Spelling::C,
            )
        });
    let initial = saved.clone().unwrap_or(call.prototype);
    open(
        format!("Override call signature at 0x{:x}", call.address),
        context,
        document,
        Target::Call {
            function,
            address: call.address,
        },
        initial,
        "int printf(const char *format, int count)",
        saved.is_some(),
        window,
        cx,
    );
}

#[allow(clippy::too_many_arguments)]
fn open(
    title: String,
    context: ProgramContext,
    document: Arc<Knowledge>,
    target: Target,
    initial: String,
    placeholder: &'static str,
    saved: bool,
    window: &mut Window,
    cx: &mut App,
) {
    let key = format!("signature:{}:{title}", context.program.image);
    crate::widgets::dialog_window::open(
        key,
        title,
        size(px(560.), px(460.)),
        window,
        cx,
        move |window, cx| {
            let input = cx.new(|cx| {
                InputState::new(window, cx)
                    .default_value(initial)
                    .placeholder(placeholder)
            });
            let table = document.types(&context.program);
            let layout = context.program.layout;
            let types = crate::widgets::type_completion::list(
                &input,
                Default::default(),
                layout,
                std::rc::Rc::new(move |_| table.clone()),
                window,
                cx,
            );
            let form = cx.new(|_| Form {
                context,
                document,
                target,
                input: input.clone(),
                busy: false,
                error: None,
                saved,
                types,
            });
            {
                let form = form.clone();
                window
                    .subscribe(&input, cx, move |_, event, window, cx| {
                        if matches!(event, InputEvent::PressEnter { .. }) {
                            form.update(cx, |form, cx| form.submit(false, window, cx));
                        }
                    })
                    .detach();
            }
            input.update(cx, |field, cx| field.focus(window, cx));
            let (footer, busy) = (form.clone(), form.clone());
            crate::widgets::dialog_window::Content::new(form)
                .busy(move |cx| busy.read(cx).busy)
                .footer(move |_, cx| footer.read(cx).buttons(&footer))
        },
    );
}

impl Form {
    fn submit(&mut self, clear: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let image = self.context.program.image.clone();
        if !knowledge::ready(&image, cx)
            || knowledge::snapshot(&image, cx)
                .is_none_or(|d| d.revision() != self.document.revision())
        {
            self.error = Some("The project changed or is busy; reopen this form.".into());
            cx.notify();
            return;
        }
        let text = self.input.read(cx).value().trim().to_owned();
        let program = self.context.program.clone();
        let types = self.document.types(&self.context.program);
        let layout = program.layout;
        let document = self.document.clone();
        let work: Box<dyn FnOnce() -> Result<Knowledge, String> + Send> = match &self.target {
            Target::Local {
                baseline,
                variable,
                selector,
            } => {
                let ty = if clear {
                    None
                } else {
                    match c::parse_type(&text, &types, layout) {
                        Ok(ty) => Some(ty),
                        Err(error) => return self.fail(error, cx),
                    }
                };
                let (baseline, variable, selector) =
                    ((**baseline).clone(), variable.clone(), selector.clone());
                Box::new(move || {
                    document.edit_local_type(
                        document.revision(),
                        &program,
                        &baseline,
                        &variable,
                        &selector,
                        ty.as_ref(),
                    )
                })
            }
            Target::Signature { function, .. } => {
                let signature = if clear {
                    None
                } else {
                    match parse_signature(&text, &types, layout) {
                        Ok(signature) => Some(signature),
                        Err(error) => return self.fail(error, cx),
                    }
                };
                let function = *function;
                Box::new(move || {
                    document.edit_signature(
                        document.revision(),
                        &program,
                        function,
                        signature.as_ref(),
                    )
                })
            }
            Target::Call { function, address } => {
                let signature = if clear {
                    None
                } else {
                    match parse_signature(&text, &types, layout) {
                        Ok(signature) => Some(signature),
                        Err(error) => return self.fail(error, cx),
                    }
                };
                let (function, address) = (*function, *address);
                Box::new(move || {
                    document.edit_call_signature(
                        document.revision(),
                        &program,
                        function,
                        address,
                        signature.as_ref(),
                    )
                })
            }
        };
        self.busy = true;
        self.error = None;
        panel_hub::hub(cx).update(cx, |hub, cx| {
            if let Some(state) = hub.knowledge.get_mut(&image) {
                state.busy = true;
            }
            cx.notify();
        });
        let task = cx.background_executor().spawn(async move { work() });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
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
    fn fail(&mut self, error: String, cx: &mut Context<Self>) {
        self.error = Some(error);
        cx.notify();
    }
}

/// A prototype such as `long walk(struct Node *list)`; the name is ignored.
fn parse_signature(
    text: &str,
    types: &kirin_model::types::TypeTable,
    layout: kirin_model::data::DataLayout,
) -> Result<Signature, String> {
    let text = text.trim().trim_end_matches(';');
    let parsed = c::parse(&format!("{text};"), types, layout, Provenance::User)
        .map_err(|error| error.message)?;
    parsed
        .types
        .into_iter()
        .find_map(|(_, def)| match def.kind {
            TypeKind::Function(signature) => Some(signature),
            _ => None,
        })
        .ok_or_else(|| "Write a prototype, such as long walk(struct Node *list)".into())
}

impl Form {
    fn buttons(&self, form: &Entity<Self>) -> AnyElement {
        let (save, clear) = (form.clone(), form.clone());
        div()
            .flex()
            .gap_2()
            .when(self.saved, |row| {
                row.child(
                    Button::new("signature-clear")
                        .ghost()
                        .label(match self.target {
                            Target::Local { .. } => "Use the decompiler's type",
                            Target::Signature { .. } => "Use the decompiler's signature",
                            Target::Call { .. } => "Remove override",
                        })
                        .disabled(self.busy)
                        .on_click(move |_, window, cx| {
                            clear.update(cx, |form, cx| form.submit(true, window, cx))
                        }),
                )
            })
            .child(
                Button::new("signature-save")
                    .primary()
                    .label(if self.busy { "Saving…" } else { "Save" })
                    .disabled(self.busy)
                    .on_click(move |_, window, cx| {
                        save.update(cx, |form, cx| form.submit(false, window, cx))
                    }),
            )
            .into_any_element()
    }
}

impl Render for Form {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let local = matches!(self.target, Target::Local { .. });
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(div().text_sm().child(if local { "Type" } else { "Prototype" }))
                    .child(
                        Input::new(&self.input)
                            .font_family(cx.theme().mono_font_family.clone())
                            .disabled(self.busy)
                            .list(&self.types),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(match self.target {
                                Target::Local { .. } => "Built-in names (u32, char *) or your types (struct Node *). The decompiler applies it on its next run.",
                                Target::Signature { .. } => "Parameter names and types replace the decompiler's. Your types can be used by name.",
                                Target::Call { .. } => "This call alone is read with these arguments and result, as for a call through a pointer or with variable arguments. The function's name is not used.",
                            }),
                    ),
            )
            .children(
                self.error
                    .clone()
                    .map(|error| div().text_sm().text_color(cx.theme().danger).child(error)),
            )
    }
}
