//! Inline renaming of Inventory entries. Saves through project history like the
//! annotation form, without a modal: Enter or leaving the field saves, Escape
//! cancels, and clearing the field restores the analysis name.
use super::CompanionPanel;
use crate::{panel_hub, project::knowledge};
use gpui_kit::{
    component::input::{InputEvent, InputState},
    *,
};
use kirin_application::{inventory::Category, knowledge::Property};

pub(super) struct InlineRename {
    pub category: Category,
    pub address: u64,
    pub input: Entity<InputState>,
    pub busy: bool,
    original: String,
    /// Blur only saves after the field has actually received focus; a menu
    /// closing can otherwise move focus before the field is shown.
    focused: bool,
    _subscription: Subscription,
}

impl CompanionPanel {
    pub(super) fn start_rename(
        &mut self,
        category: Category,
        address: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(context) = self.state.retained.clone() else {
            return;
        };
        let image = context.program.image.clone();
        if !knowledge::ready(&image, cx) {
            crate::widgets::alerts::toast(
                window,
                crate::widgets::alerts::Tone::Warning,
                "Project knowledge is busy or unavailable.",
                cx,
            );
            return;
        }
        let knowledge = knowledge::snapshot(&image, cx);
        let original =
            kirin_application::symbols::name(&context.program, knowledge.as_deref(), address)
                .unwrap_or_default()
                .to_owned();
        let input = cx.new(|cx| InputState::new(window, cx).default_value(original.clone()));
        let subscription = cx.subscribe_in(
            &input,
            window,
            |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { .. } => this.commit_rename(true, window, cx),
                InputEvent::Focus => {
                    if let Some(rename) = &mut this.renaming {
                        rename.focused = true;
                    }
                }
                InputEvent::Blur
                    if this.renaming.as_ref().is_some_and(|r| r.focused && !r.busy) =>
                {
                    this.commit_rename(false, window, cx);
                }
                _ => {}
            },
        );
        self.renaming = Some(InlineRename {
            category,
            address,
            input: input.clone(),
            busy: false,
            original,
            focused: false,
            _subscription: subscription,
        });
        Self::focus_field(input, window, cx);
        cx.notify();
    }

    /// Deferred so a closing context menu cannot restore focus afterward.
    fn focus_field(input: Entity<InputState>, window: &mut Window, cx: &mut Context<Self>) {
        cx.defer_in(window, move |_, window, cx| {
            input.update(cx, |state, cx| {
                state.focus(window, cx);
                state.select_all(window, cx);
            });
        });
    }

    pub(super) fn cancel_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.renaming.as_ref().is_some_and(|r| !r.busy) {
            self.renaming = None;
            window.focus(&self.focus, cx);
            cx.notify();
        }
    }

    pub(super) fn commit_rename(
        &mut self,
        refocus: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(rename) = &self.renaming else {
            return;
        };
        if rename.busy {
            return;
        }
        let value = rename.input.read(cx).value().trim().to_owned();
        if value == rename.original {
            self.renaming = None;
            if refocus {
                window.focus(&self.focus, cx);
            }
            cx.notify();
            return;
        }
        let address = rename.address;
        let Some(context) = self.state.retained.clone() else {
            self.renaming = None;
            cx.notify();
            return;
        };
        let image = context.program.image.clone();
        let document = knowledge::snapshot(&image, cx);
        let Some(document) = document.filter(|_| knowledge::ready(&image, cx)) else {
            crate::widgets::alerts::toast(
                window,
                crate::widgets::alerts::Tone::Warning,
                "Project knowledge is busy; the name was not saved.",
                cx,
            );
            return;
        };
        if let Some(rename) = &mut self.renaming {
            rename.busy = true;
        }
        panel_hub::hub(cx).update(cx, |hub, cx| {
            if let Some(state) = hub.knowledge.get_mut(&image) {
                state.busy = true;
            }
            cx.notify();
        });
        let program = context.program.clone();
        let work = cx.background_executor().spawn(async move {
            document.edit(
                document.revision(),
                &program,
                program.location(address),
                Property::Name,
                value,
            )
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            let _ = cx.update(|window, cx| {
                let error = knowledge::finish(&image, result, false, cx);
                let _ = this.update(cx, |this, cx| {
                    let current = this
                        .renaming
                        .as_ref()
                        .is_some_and(|r| r.address == address && r.busy);
                    match error {
                        None => {
                            if current {
                                this.renaming = None;
                            }
                            if refocus {
                                window.focus(&this.focus, cx);
                            }
                        }
                        Some(error) => {
                            // Keep the draft so the user can correct it.
                            if current && let Some(rename) = &mut this.renaming {
                                rename.busy = false;
                                rename.focused = false;
                                Self::focus_field(rename.input.clone(), window, cx);
                            }
                            crate::widgets::alerts::toast(
                                window,
                                crate::widgets::alerts::Tone::Error,
                                error,
                                cx,
                            );
                        }
                    }
                    cx.notify();
                });
            });
        })
        .detach();
        cx.notify();
    }
}
