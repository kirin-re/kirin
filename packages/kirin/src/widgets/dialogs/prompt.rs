//! Modal confirmation prompts shared by Kirin and extensions.
//!
//! Prompts open through [`show_prompt`] over any window that mounts a [`ModalHost`]. Each choice
//! uses [`ButtonStyle`] so internal prompts and extension `dialogs::confirm` calls share one
//! visual and behavioral surface.

use std::cell::RefCell;
use std::rc::Rc;

pub use kirin_app::extensions::ButtonStyle;
use zgui::prelude::*;
use zgui_ui::prelude::*;

use crate::forms::frame::autofocus;
use crate::widgets::dialogs::{Modal, show_modal};

/// Answer that a prompt offers, rendered as a button in the footer.
#[derive(Clone)]
pub struct Choice {
    pub label: String,
    pub style: ButtonStyle,
    pub run: Rc<dyn Fn()>,
}

impl Choice {
    pub fn new(label: impl Into<String>, style: ButtonStyle, run: impl Fn() + 'static) -> Self {
        Self {
            label: label.into(),
            style,
            run: Rc::new(run),
        }
    }

    pub fn normal(label: impl Into<String>, run: impl Fn() + 'static) -> Self {
        Self::new(label, ButtonStyle::Normal, run)
    }

    pub fn primary(label: impl Into<String>, run: impl Fn() + 'static) -> Self {
        Self::new(label, ButtonStyle::Primary, run)
    }

    pub fn destructive(label: impl Into<String>, run: impl Fn() + 'static) -> Self {
        Self::new(label, ButtonStyle::Destructive, run)
    }
}

/// Question shown in a modal dialog over a window, with the choices the user can pick.
#[derive(Clone)]
pub struct Prompt {
    pub title: String,
    pub description: String,
    /// Optional attribution line shown above the title (for example, an extension name).
    pub attribution: Option<String>,
    /// Optional structured content rendered between the header and footer.
    pub body: Option<Rc<dyn Fn() -> AnyView>>,
    /// Optional action pinned to the left side of the footer (for example, Stop extension).
    pub leading_choice: Option<Choice>,
    pub choices: Vec<Choice>,
    /// Callback that runs when the dialog closes without clicking a choice.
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
    pub fn new(title: impl Into<String>, description: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            description: description.into(),
            attribution: None,
            body: None,
            leading_choice: None,
            choices: Vec::new(),
            dismiss: None,
        }
    }

    pub fn with_attribution(mut self, attribution: impl Into<String>) -> Self {
        self.attribution = Some(attribution.into());
        self
    }

    pub fn with_body(mut self, body: impl Fn() -> AnyView + 'static) -> Self {
        self.body = Some(Rc::new(body));
        self
    }

    pub fn with_leading_choice(mut self, choice: Choice) -> Self {
        self.leading_choice = Some(choice);
        self
    }

    pub fn with_choice(mut self, choice: Choice) -> Self {
        self.choices.push(choice);
        self
    }

    pub fn with_choices(mut self, choices: impl IntoIterator<Item = Choice>) -> Self {
        self.choices.extend(choices);
        self
    }

    pub fn on_dismiss(mut self, dismiss: impl Fn() + 'static) -> Self {
        self.dismiss = Some(Rc::new(dismiss));
        self
    }

    /// Returns a standard two-button confirmation prompt with Cancel and `action`.
    pub fn confirm(
        title: impl Into<String>,
        description: impl Into<String>,
        action: impl Into<String>,
        style: ButtonStyle,
        on_confirm: impl FnOnce() + 'static,
    ) -> Self {
        let on_confirm = RefCell::new(Some(on_confirm));
        Self::new(title, description)
            .with_choice(Choice::normal(tr!("cancel"), || {}))
            .with_choice(Choice::new(action, style, move || {
                if let Some(run) = on_confirm.borrow_mut().take() {
                    run();
                }
            }))
    }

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
        let choice = |label: String, style, decision| {
            let then = Rc::clone(&then);
            Choice::new(label, style, move || then(decision))
        };
        let cancel = Rc::clone(&then);
        Self::new(title, description)
            .with_choices([
                choice(tr!("dont-save"), ButtonStyle::Normal, Decision::Discard),
                choice(tr!("cancel"), ButtonStyle::Normal, Decision::Cancel),
                choice(save, ButtonStyle::Primary, Decision::Save),
            ])
            .on_dismiss(move || cancel(Decision::Cancel))
    }
}

fn button_variant(style: ButtonStyle) -> ButtonVariant {
    match style {
        ButtonStyle::Normal => ButtonVariant::Outline,
        ButtonStyle::Primary => ButtonVariant::Default,
        ButtonStyle::Destructive => ButtonVariant::Destructive,
    }
}

/// Shows `prompt` as a modal dialog over `window` (falling back to the last registered host).
pub fn show_prompt(window: Option<WindowId>, prompt: Prompt) -> Option<Modal> {
    install_stylesheet("kirin-prompt", include_str!("prompt.css"));
    show_modal(window, move |modal| {
        let dismiss = StoredValue::new_local(prompt.dismiss.clone());
        modal.on_close(move || {
            if let Some(on_dismiss) = dismiss.try_update_value(Option::take).flatten() {
                on_dismiss();
            }
        });
        let prompt = StoredValue::new_local(prompt);
        view! {
            AlertDialogContent {
                PromptBody(modal = modal, prompt = prompt, dismiss = dismiss)
            }
        }
    })
}

#[component]
fn PromptBody(
    modal: Modal,
    prompt: StoredValue<Prompt, LocalStorage>,
    dismiss: StoredValue<Option<Rc<dyn Fn()>>, LocalStorage>,
) -> impl IntoView {
    let prompt = prompt.get_value();
    let mut autofocused = false;
    let mut render_choice = |choice: Choice, size: Option<ButtonSize>, allow_autofocus: bool| {
        let variant = button_variant(choice.style);
        let run = choice.run;
        let node = NodeRef::new();
        if allow_autofocus && !autofocused && choice.style == ButtonStyle::Primary {
            autofocus(node);
            autofocused = true;
        }
        let on_click = move |_: &mut EventCx<'_, events::Click>| {
            let _ = dismiss.try_update_value(Option::take);
            modal.close();
            run();
        };
        match size {
            Some(size) => view! {
                Button(variant = variant, size = size, node_ref = node, on:click = on_click) {
                    {choice.label}
                }
            }
            .into_view(),
            None => view! {
                Button(variant = variant, node_ref = node, on:click = on_click) {
                    {choice.label}
                }
            }
            .into_view(),
        }
    };

    let leading = prompt
        .leading_choice
        .map(|c| render_choice(c, Some(ButtonSize::Sm), false));
    let buttons: Vec<_> = prompt
        .choices
        .into_iter()
        .map(|c| render_choice(c, None, true))
        .collect();
    let attribution = prompt.attribution;
    let title = prompt.title;
    let description = prompt.description;
    let body = prompt.body.map(|render| render());

    view! {
        AlertDialogHeader {
            {attribution.map(|text| view! {
                text(class = "kirin-prompt__attribution") {{text}}
            }.into_view())}
            AlertDialogTitle {{title}}
            {(!description.is_empty()).then(|| view! {
                AlertDialogDescription {{description}}
            }.into_view())}
        }
        {body}
        AlertDialogFooter {
            {match leading {
                Some(leading) => AnyView::new(view! {
                    row(class = "kirin-prompt__footer") {
                        {leading}
                        row(class = "kirin-prompt__actions") {{buttons}}
                    }
                }),
                None => AnyView::new(view! { {buttons} }),
            }}
        }
    }
}
