//! Small forms over the decompiler that change a local's type or override the signature used at one
//! call.
//!
//! Both are saved as project knowledge, which the next decompile applies. A function's own
//! signature is edited with `crate::forms::function::edit`.

use std::rc::Rc;
use std::sync::Arc;

use crate::widgets::type_input::TypeInputProps;
use kirin_app::context::ProgramContext;
use kirin_app::knowledge::Knowledge;
use kirin_app::types::c;
use kirin_core::data::DataLayout;
use kirin_core::decompiler::{CallSite, DecompilerOutput, Variable};
use kirin_core::types::{Provenance, Signature, Spelling, TypeExpr, TypeKind, TypeTable};

use zgui::prelude::*;
use zgui::reactive::UnsyncCallback;
use zgui_ui::prelude::*;

use crate::forms::frame::{self, *};
use crate::forms::knowledge::{self, Edited};
use crate::forms::style::*;
use crate::widgets::controls::ErrorLineProps;

/// The item a signature form changes.
#[derive(Clone)]
enum Target {
    Local {
        baseline: Box<DecompilerOutput>,
        variable: Variable,
        selector: String,
    },
    /// One call of `function`, at `address`.
    Call { function: u64, address: u64 },
}

impl Target {
    fn local(&self) -> bool {
        matches!(self, Self::Local { .. })
    }

    /// Returns the label of the button that removes a saved value.
    fn clear_label(&self) -> &'static str {
        match self {
            Self::Local { .. } => "Use the decompiler's type",
            Self::Call { .. } => "Remove override",
        }
    }

    fn hint(&self) -> &'static str {
        match self {
            Self::Local { .. } => {
                "Built-in names (u32, char *) or your types (struct Node *). The decompiler applies it on its next run."
            }
            Self::Call { .. } => {
                "This call alone is read with these arguments and result, as for a call through a pointer or with variable arguments. The function's name is not used."
            }
        }
    }
}

/// Opens the form that retypes the local the decompiler printed as `selector`.
pub fn retype(
    context: ProgramContext,
    baseline: DecompilerOutput,
    variable: Variable,
    selector: String,
) {
    let Some(document) = crate::project::knowledge::snapshot(&context.program.image) else {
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
    let target = Target::Local {
        baseline: Box::new(baseline),
        variable,
        selector: selector.clone(),
    };
    let form = Form {
        title: format!("Change type of {selector}"),
        target,
        initial,
        placeholder: "Type, such as struct Node * or u32[4]",
        saved: saved.is_some(),
    };
    open(context, document, form);
}

/// Opens the form overriding the signature of one call of the function at `function`.
///
/// It starts from the prototype the decompiler reads that call with.
pub fn override_call_signature(context: ProgramContext, function: u64, call: CallSite) {
    let Some(document) = crate::project::knowledge::snapshot(&context.program.image) else {
        return;
    };
    let name = call_name(&call.prototype);
    let saved = document
        .call_signature(&context.program.location(function), call.address)
        .map(|signature| {
            document.types(&context.program).declare(
                &TypeExpr::Function(Box::new(signature)),
                &name,
                Spelling::C,
            )
        });
    let form = Form {
        title: format!("Override call signature at 0x{:x}", call.address),
        target: Target::Call {
            function,
            address: call.address,
        },
        initial: saved.clone().unwrap_or(call.prototype),
        placeholder: "int printf(const char *format, int count)",
        saved: saved.is_some(),
    };
    open(context, document, form);
}

/// Returns the callee's name the decompiler gives a call, kept in the text.
fn call_name(prototype: &str) -> String {
    prototype
        .split('(')
        .next()
        .and_then(|head| head.rsplit([' ', '*']).next())
        .filter(|name| !name.is_empty())
        .unwrap_or("call")
        .to_owned()
}

/// The values a signature form window opens with.
#[derive(Clone)]
struct Form {
    title: String,
    target: Target,
    initial: String,
    placeholder: &'static str,
    /// If true, the project holds a value that the clear button removes.
    saved: bool,
}

fn open(context: ProgramContext, document: Arc<Knowledge>, form: Form) {
    frame::popover(None, 560.0, move || {
        view! {
            SignatureForm(context = context.clone(), document = Arc::clone(&document), form = form.clone())
        }
    });
}

/// Parses a prototype such as `long walk(struct Node *list)`, ignoring its name.
fn parse_signature(text: &str, types: &TypeTable, layout: DataLayout) -> Result<Signature, String> {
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

/// Returns the edit `text` asks for, or with `clear` the removal of the saved value.
///
/// Runs on a worker. Returns an error when the text does not parse.
fn work(
    target: &Target,
    document: Arc<Knowledge>,
    program: Arc<kirin_core::program::Program>,
    text: &str,
    clear: bool,
) -> Result<Box<dyn FnOnce() -> Edited + Send>, String> {
    let types = document.types(&program);
    let layout = program.layout;
    Ok(match target {
        Target::Local {
            baseline,
            variable,
            selector,
        } => {
            let ty = if clear {
                None
            } else {
                Some(c::parse_type(text, &types, layout)?)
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
        Target::Call { function, address } => {
            let signature = if clear {
                None
            } else {
                Some(parse_signature(text, &types, layout)?)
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
    })
}

#[component]
fn SignatureForm(context: ProgramContext, document: Arc<Knowledge>, form: Form) -> impl IntoView {
    let window = frame::use_close();
    let value = RwSignal::new_local(form.initial.clone());
    let busy = RwSignal::new_local(false);
    let error = RwSignal::new_local(None::<String>);
    let input = NodeRef::new();
    autofocus(input);
    let target = Rc::new(form.target.clone());

    let submit = {
        let context = context.clone();
        let window = window.clone();
        let target = Rc::clone(&target);
        let document = Arc::clone(&document);
        Rc::new(move |clear: bool| {
            if busy.get_untracked() {
                return;
            }
            let image = context.program.image.clone();
            if !crate::project::knowledge::ready_now(&image)
                || crate::project::knowledge::snapshot(&image)
                    .is_none_or(|current| current.revision() != document.revision())
            {
                error.set(Some(
                    "The project changed or is busy; reopen this form.".into(),
                ));
                return;
            }
            let text = value.get_untracked().trim().to_owned();
            let edit = match work(
                &target,
                Arc::clone(&document),
                Arc::clone(&context.program),
                &text,
                clear,
            ) {
                Ok(edit) => edit,
                Err(failed) => {
                    error.set(Some(failed));
                    return;
                }
            };
            busy.set(true);
            error.set(None);
            let window = window.clone();
            knowledge::commit(image, edit, move |failed| {
                busy.try_set(false);
                match failed {
                    None => window.close(),
                    Some(failed) => {
                        error.try_set(Some(failed));
                    }
                }
            });
        })
    };
    // The project's types as they were when the form opened, which the text is parsed against.
    let types: crate::widgets::type_input::TypeSource = {
        let table = Arc::new(document.types(&context.program));
        Rc::new(move || Arc::clone(&table))
    };
    let on_submit = {
        let submit = Rc::clone(&submit);
        UnsyncCallback::new(move |()| submit(false))
    };
    let (save, clear) = (Rc::clone(&submit), submit);
    let local = target.local();
    let hint = target.hint();
    let clear_label = target.clear_label();
    let saved = form.saved;
    view! {
        FormFrame(title = form.title.clone(), busy = busy) {
            FormBody {
                Labelled(label = if local { "Type" } else { "Prototype" }) {
                    TypeInput(
                        value = value,
                        types = types,
                        layout = context.program.layout,
                        on_submit = on_submit,
                        placeholder = form.placeholder,
                        disabled = busy,
                        label = if local { "Type" } else { "Prototype" },
                        node_ref = input,
                        class = "kirin-mono"
                    )
                    Hint(text = hint.to_owned())
                }
                ErrorLine(error = error)
            }
            FormFooter {
                if move || saved {
                    Button(
                        variant = ButtonVariant::Ghost,
                        size = ButtonSize::Sm,
                        disabled = busy,
                        on:click = {
                            let clear = Rc::clone(&clear);
                            move |_| clear(true)
                        }
                    ) {{clear_label}}
                }
                Button(size = ButtonSize::Sm, disabled = busy, on:click = move |_| save(false)) {
                    {move || if busy.get() { "Saving…" } else { "Save" }}
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LP64: DataLayout = DataLayout {
        pointer_bytes: 8,
        big_endian: false,
    };

    #[test]
    fn a_call_keeps_its_callees_name() {
        assert_eq!(call_name("int printf(const char *format, ...)"), "printf");
        assert_eq!(call_name("char *strdup(const char *s)"), "strdup");
        assert_eq!(call_name("(int)"), "call");
    }

    #[test]
    fn prototypes_parse_with_or_without_a_semicolon() {
        let table = TypeTable::default();
        let signature = parse_signature("long walk(int count);", &table, LP64).unwrap();
        assert_eq!(signature.params.len(), 1);
        assert!(parse_signature("long walk(int count)", &table, LP64).is_ok());
        assert_eq!(
            parse_signature("int", &table, LP64),
            Err("Write a prototype, such as long walk(struct Node *list)".into())
        );
    }
}
