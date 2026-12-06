//! Questions a window asks in a dialog over itself, such as whether to save changes and where an
//! import should go.
//!
//! A window asks only one question at a time, through
//! [`Frame::ask`](crate::workspace::frame::Frame::ask).

use std::rc::Rc;

use zgui::prelude::*;
use zgui_ui::prelude::*;

use crate::workspace::frame::Frame;

/// The look of a choice's button.
#[derive(Copy, Clone, PartialEq, Eq)]
pub enum Emphasis {
    Primary,
    Quiet,
}

#[derive(Clone)]
pub struct Choice {
    pub label: String,
    pub emphasis: Emphasis,
    pub run: Rc<dyn Fn()>,
}

/// A question: a title, a sentence, and the answers. Escape answers `dismiss`.
#[derive(Clone)]
pub struct Prompt {
    pub title: String,
    pub description: String,
    pub choices: Vec<Choice>,
    pub dismiss: Option<Rc<dyn Fn()>>,
}

/// The choice made for unsaved changes.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum Decision {
    Save,
    Discard,
    Cancel,
}

impl Prompt {
    /// Asks whether to save, with Save labelled `save`, Don't save and Cancel. Dismissing the
    /// dialog counts as Cancel.
    pub fn unsaved(
        title: String,
        description: String,
        save: &str,
        then: impl Fn(Decision) + 'static,
    ) -> Self {
        let then: Rc<dyn Fn(Decision)> = Rc::new(then);
        let choice = |label: &str, emphasis, decision| {
            let then = Rc::clone(&then);
            Choice {
                label: label.into(),
                emphasis,
                run: Rc::new(move || then(decision)),
            }
        };
        let cancel = Rc::clone(&then);
        Self {
            title,
            description,
            choices: vec![
                choice(save, Emphasis::Primary, Decision::Save),
                choice("Don't save", Emphasis::Quiet, Decision::Discard),
                choice("Cancel", Emphasis::Quiet, Decision::Cancel),
            ],
            dismiss: Some(Rc::new(move || cancel(Decision::Cancel))),
        }
    }
}

/// Shows the dialog with the question `frame` asks, while it asks a question.
#[component]
pub fn PromptDialog(frame: Frame) -> impl IntoView {
    let open = Binding::controlled(
        Signal::derive_local(move || frame.prompt.with(Option::is_some)),
        move |open: bool| {
            if !open
                && let Some(prompt) = frame.prompt.try_update(Option::take).flatten()
                && let Some(dismiss) = prompt.dismiss
            {
                dismiss();
            }
        },
    );
    view! {
        AlertDialog(open = open) {
            AlertDialogContent(class = "kirin-prompt") {
                {move || frame.prompt.get().map(|prompt| view! { PromptBody(frame = frame, prompt = prompt) }.into_view())}
            }
        }
    }
}

#[component]
fn PromptBody(frame: Frame, prompt: Prompt) -> impl IntoView {
    let buttons = prompt
        .choices
        .into_iter()
        .map(|choice| {
            let variant = match choice.emphasis {
                Emphasis::Primary => ButtonVariant::Default,
                Emphasis::Quiet => ButtonVariant::Ghost,
            };
            let run = choice.run;
            view! {
                Button(
                    variant = variant,
                    size = ButtonSize::Sm,
                    on:click = move |_| {
                        // Answered: the dialog closes without counting as a dismissal.
                        frame.prompt.set(None);
                        run();
                    }
                ) {{choice.label}}
            }
            .into_view()
        })
        .collect::<Vec<_>>();
    view! {
        AlertDialogHeader {
            AlertDialogTitle {{prompt.title}}
            AlertDialogDescription {{prompt.description}}
        }
        AlertDialogFooter {{buttons}}
    }
}
