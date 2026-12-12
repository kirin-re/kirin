//! Questions that a window asks the user in a dialog.
//!
//! A window can ask the user a question in a dialog (e.g. whether to save changes).
//!
//! A window shows one question at a time. Questions are added with
//! [`Frame::ask`](crate::workspace::frame::Frame::ask).

use std::rc::Rc;

use zgui::prelude::*;
use zgui_ui::prelude::*;

use crate::forms::frame::autofocus;
use crate::workspace::frame::Frame;

/// Style of the button of a choice.
#[derive(Copy, Clone, PartialEq, Eq)]
pub enum Emphasis {
    /// Filled button, placed last in the footer.
    Primary,
    /// Outlined button.
    Secondary,
}

/// Answer that a prompt offers. It is shown as a button.
#[derive(Clone)]
pub struct Choice {
    pub label: String,
    pub emphasis: Emphasis,
    pub run: Rc<dyn Fn()>,
}

/// Question shown in a dialog over a window, with the answers that the user can pick.
#[derive(Clone)]
pub struct Prompt {
    pub title: String,
    pub description: String,
    pub choices: Vec<Choice>,
    /// Callback that runs when the dialog closes without an answer.
    pub dismiss: Option<Rc<dyn Fn()>>,
}

/// Answer to a question about unsaved changes.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum Decision {
    Save,
    Discard,
    Cancel,
}

impl Prompt {
    /// Returns a prompt that asks whether to save unsaved changes.
    ///
    /// The answers are Don't save, Cancel, and `save`, which is labelled with the given text. Each
    /// answer calls `then` with its `Decision`. Closing the dialog without an answer counts as
    /// Cancel.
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
                choice("Don't save", Emphasis::Secondary, Decision::Discard),
                choice("Cancel", Emphasis::Secondary, Decision::Cancel),
                choice(save, Emphasis::Primary, Decision::Save),
            ],
            dismiss: Some(Rc::new(move || cancel(Decision::Cancel))),
        }
    }
}

/// Shows the question that `frame` asks while `frame.prompt` is set.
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
            AlertDialogContent {
                {move || frame.prompt.get().map(|prompt| view! { PromptBody(frame = frame, prompt = prompt) }.into_view())}
            }
        }
    }
}

#[component]
fn PromptBody(frame: Frame, prompt: Prompt) -> impl IntoView {
    let button = move |choice: Choice| {
        let variant = match choice.emphasis {
            Emphasis::Primary => ButtonVariant::Default,
            Emphasis::Secondary => ButtonVariant::Outline,
        };
        let run = choice.run;
        // The primary choice gets focus so that Enter selects it.
        let node = NodeRef::new();
        if choice.emphasis == Emphasis::Primary {
            autofocus(node);
        }
        view! {
            Button(
                variant = variant,
                node_ref = node,
                on:click = move |_| {
                    // The prompt is cleared first so that closing the dialog does not run
                    // `dismiss`.
                    frame.prompt.set(None);
                    run();
                }
            ) {{choice.label}}
        }
        .into_view()
    };
    let buttons = prompt.choices.into_iter().map(button).collect::<Vec<_>>();
    view! {
        AlertDialogHeader {
            AlertDialogTitle {{prompt.title}}
            AlertDialogDescription {{prompt.description}}
        }
        AlertDialogFooter {{buttons}}
    }
}
