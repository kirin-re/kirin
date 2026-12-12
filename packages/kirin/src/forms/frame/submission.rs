//! Save tracking of a form with [`Submission`].
//!
//! The Cancel and Save buttons act on it.
//!
//! A form saves through [`Submission::run`], which disables the form while the save runs and shows
//! its error under the fields. The frame keeps the form open until the save finishes.

use std::future::Future;

use zgui::prelude::*;
use zgui::reactive::UnsyncCallback;
use zgui_ui::prelude::*;

/// Save state of a form. Its fields and buttons read it to disable themselves during a save.
#[derive(Clone, Copy)]
pub struct Submission {
    /// If true, a save is running, so the form is disabled.
    pub busy: RwSignal<bool, LocalStorage>,
    /// Error shown under the fields. A failed save or the input check sets it.
    pub error: RwSignal<Option<String>, LocalStorage>,
}

impl Submission {
    /// Creates the save state of a form. The form starts idle and without an error.
    pub fn new() -> Self {
        Self {
            busy: RwSignal::new_local(false),
            error: RwSignal::new_local(None),
        }
    }

    /// Returns `true` while a save is running.
    pub fn busy(self) -> bool {
        self.busy.get_untracked()
    }

    /// Shows `error` under the fields.
    pub fn fail(self, error: String) {
        self.error.set(Some(error));
    }

    /// Runs `save` with the form disabled, and then calls `saved` or shows the error.
    ///
    /// `saved` usually closes the form. If the form has closed in the meantime, neither `saved` nor
    /// the error runs.
    pub fn run(
        self,
        save: impl Future<Output = Result<(), String>> + 'static,
        saved: impl FnOnce() + 'static,
    ) {
        self.busy.set(true);
        self.error.set(None);
        zgui::reactive::spawn_detached(async move {
            let result = save.await;
            if self.busy.try_set(false).is_some() {
                return;
            }
            match result {
                Ok(()) => saved(),
                Err(error) => self.fail(error),
            }
        });
    }
}

/// Shows the Cancel button of a form. The button closes the form and is disabled while a save runs.
#[component]
pub fn CancelButton(submission: Submission) -> impl IntoView {
    let close = super::use_close();
    view! {
        Button(
            variant = ButtonVariant::Ghost,
            size = ButtonSize::Sm,
            disabled = submission.busy,
            on:click = move |_| close.close()
        ) {{tr!("cancel")}}
    }
}

/// Shows the button that saves a form. Its label is `label`, or `running` while the save runs.
#[component]
pub fn SaveButton(
    submission: Submission,
    on_save: UnsyncCallback<()>,
    #[prop(into, default = tr!("save"))] label: String,
    #[prop(into, default = tr!("saving"))] running: String,
) -> impl IntoView {
    let busy = submission.busy;
    view! {
        Button(size = ButtonSize::Sm, disabled = busy, on:click = move |_| on_save.run(())) {
            {move || if busy.get() { running.clone() } else { label.clone() }}
        }
    }
}
