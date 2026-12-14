//! Modal confirmation prompts shown over a window.
//!
//! A window shows one question at a time. Questions are added with
//! [`Frame::ask`](crate::workspace::frame::Frame::ask).

use std::rc::Rc;

use zgui::prelude::*;
use zgui_ui::prelude::*;

use crate::forms::frame::autofocus;
use crate::workspace::frame::Frame;

/// Button style for a prompt choice.
#[derive(Copy, Clone, PartialEq, Eq)]
pub enum Emphasis {
    /// Filled button, placed last in the footer.
    Primary,
    /// Outlined button.
    Secondary,
    /// Destructive filled button for irreversible actions.
    Destructive,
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
    /// Optional structured content rendered between the description and footer.
    pub body: Option<Rc<dyn Fn() -> AnyView>>,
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
        save: String,
        then: impl Fn(Decision) + 'static,
    ) -> Self {
        let then: Rc<dyn Fn(Decision)> = Rc::new(then);
        let choice = |label: String, emphasis, decision| {
            let then = Rc::clone(&then);
            Choice {
                label,
                emphasis,
                run: Rc::new(move || then(decision)),
            }
        };
        let cancel = Rc::clone(&then);
        Self {
            title,
            description,
            body: None,
            choices: vec![
                choice(tr!("dont-save"), Emphasis::Secondary, Decision::Discard),
                choice(tr!("cancel"), Emphasis::Secondary, Decision::Cancel),
                choice(save, Emphasis::Primary, Decision::Save),
            ],
            dismiss: Some(Rc::new(move || cancel(Decision::Cancel))),
        }
    }
}

/// Shows the active prompt of `frame` while `frame.prompt` is set.
#[component]
pub fn PromptDialog(frame: Frame) -> impl IntoView {
    view! { PromptOverlay(target = frame.prompt) }
}

/// Shows a modal prompt over the current window while `target` is set.
#[component]
pub fn PromptOverlay(target: RwSignal<Option<Prompt>, LocalStorage>) -> impl IntoView {
    let open = Binding::controlled(
        Signal::derive_local(move || target.with(Option::is_some)),
        move |open: bool| {
            if !open
                && let Some(prompt) = target.try_update(Option::take).flatten()
                && let Some(dismiss) = prompt.dismiss
            {
                dismiss();
            }
        },
    );
    view! {
        AlertDialog(open = open) {
            AlertDialogContent {
                {move || target.get().map(|prompt| view! { PromptBody(target = target, prompt = prompt) }.into_view())}
            }
        }
    }
}

#[component]
fn PromptBody(target: RwSignal<Option<Prompt>, LocalStorage>, prompt: Prompt) -> impl IntoView {
    let button = move |choice: Choice| {
        let variant = match choice.emphasis {
            Emphasis::Primary => ButtonVariant::Default,
            Emphasis::Secondary => ButtonVariant::Outline,
            Emphasis::Destructive => ButtonVariant::Destructive,
        };
        let run = choice.run;
        // Focus the primary choice so that Enter selects it.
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
                    target.set(None);
                    run();
                }
            ) {{choice.label}}
        }
        .into_view()
    };
    let buttons = prompt.choices.into_iter().map(button).collect::<Vec<_>>();
    let body = prompt.body.map(|render| render());
    view! {
        AlertDialogHeader {
            AlertDialogTitle {{prompt.title}}
            {(!prompt.description.is_empty()).then(|| view! {
                AlertDialogDescription {{prompt.description}}
            }.into_view())}
        }
        {body}
        AlertDialogFooter {{buttons}}
    }
}
