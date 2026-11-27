//! UI coordination for application-owned durable annotations.
use crate::panel_hub;
use gpui_kit::{
    component::{
        Disableable, WindowExt,
        button::{Button, ButtonVariants},
        input::{Input, InputState, Textarea, TextareaState},
    },
    *,
};
use kirin_application::{
    context::ProgramContext,
    knowledge::{Knowledge, Property},
};
use kirin_domain::program::Program;
use std::{path::PathBuf, sync::Arc};
#[derive(Default)]
pub struct State {
    pub document: Option<Arc<Knowledge>>,
    pub busy: bool,
    pub error: Option<String>,
}
pub fn snapshot(image: &str, cx: &App) -> Option<Arc<Knowledge>> {
    panel_hub::hub(cx)
        .read(cx)
        .knowledge
        .get(image)
        .and_then(|s| s.document.clone())
}
pub fn ensure(program: Arc<Program>, source: Option<PathBuf>, reload: bool, cx: &mut App) {
    let hub = panel_hub::hub(cx);
    if let Some(state) = hub.read(cx).knowledge.get(&program.image)
        && (!reload || state.busy)
    {
        return;
    }
    let image = program.image.clone();
    hub.update(cx, |hub, cx| {
        let state = hub.knowledge.entry(image.clone()).or_default();
        state.busy = true;
        state.error = None;
        let work = cx
            .background_executor()
            .spawn(async move { Knowledge::load(&program, source.as_deref()) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |hub, cx| {
                let state = hub.knowledge.entry(image).or_default();
                state.busy = false;
                match result {
                    Ok(document) => state.document = Some(Arc::new(document)),
                    Err(error) => state.error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    });
}
pub fn ready(image: &str, cx: &App) -> bool {
    panel_hub::hub(cx)
        .read(cx)
        .knowledge
        .get(image)
        .is_some_and(|s| s.document.is_some() && !s.busy && s.error.is_none())
}
pub(super) fn finish(
    image: &str,
    result: Result<Knowledge, String>,
    report_error: bool,
    cx: &mut App,
) -> Option<String> {
    let error = result.as_ref().err().cloned();
    panel_hub::hub(cx).update(cx, |hub, cx| {
        let state = hub.knowledge.entry(image.into()).or_default();
        state.busy = false;
        match result {
            Ok(document) => {
                state.document = Some(Arc::new(document));
                state.error = None;
            }
            Err(error) => state.error = report_error.then_some(error),
        }
        cx.notify();
    });
    error
}
pub fn undo(context: ProgramContext, cx: &mut App) {
    change_history(context, Knowledge::undo, cx);
}
pub fn redo(context: ProgramContext, cx: &mut App) {
    change_history(context, Knowledge::redo, cx);
}
fn change_history(
    context: ProgramContext,
    operation: fn(&Knowledge, u64) -> Result<Knowledge, String>,
    cx: &mut App,
) {
    if !ready(&context.program.image, cx) {
        return;
    }
    let Some(document) = snapshot(&context.program.image, cx) else {
        return;
    };
    let image = context.program.image.clone();
    panel_hub::hub(cx).update(cx, |hub, cx| {
        hub.knowledge.get_mut(&image).unwrap().busy = true;
        let work = cx
            .background_executor()
            .spawn(async move { operation(&document, document.revision()) });
        cx.spawn(async move |_, cx| {
            let result = work.await;
            cx.update(|cx| {
                finish(&image, result, true, cx);
            });
        })
        .detach();
        cx.notify();
    });
}
enum Field {
    Name(Entity<InputState>),
    Comment(Entity<TextareaState>),
}
impl Field {
    fn value(&self, cx: &App) -> String {
        match self {
            Self::Name(s) => s.read(cx).value().to_string(),
            Self::Comment(s) => s.read(cx).value().to_string(),
        }
    }
    fn focus(&self, window: &mut Window, cx: &mut App) {
        let focus = match self {
            Self::Name(s) => s.focus_handle(cx),
            Self::Comment(s) => s.focus_handle(cx),
        };
        window.focus(&focus, cx);
    }
}
struct EditForm {
    context: ProgramContext,
    document: Arc<Knowledge>,
    property: Property,
    field: Field,
    busy: bool,
    error: Option<String>,
}
pub fn open_editor(context: ProgramContext, property: Property, window: &mut Window, cx: &mut App) {
    if !ready(&context.program.image, cx) {
        return;
    }
    let Some(document) = snapshot(&context.program.image, cx) else {
        return;
    };
    let location = context.program.location(context.address());
    let value = document.value(&location, property).unwrap_or("").to_owned();
    let field = if property == Property::Name {
        Field::Name(cx.new(|cx| InputState::new(window, cx).default_value(value)))
    } else {
        Field::Comment(cx.new(|cx| TextareaState::new(window, cx).default_value(value)))
    };
    let form = cx.new(|cx| {
        if let Field::Name(state) = &field {
            cx.subscribe_in(
                state,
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
            document,
            property,
            field,
            busy: false,
            error: None,
        }
    });
    let initial_focus = std::cell::Cell::new(true);
    window.open_dialog(cx, move |dialog, window, cx| {
        if initial_focus.replace(false) {
            form.update(cx, |form, cx| form.field.focus(window, cx));
        }
        let busy = form.read(cx).busy;
        let save_form = form.clone();
        let button_form = form.clone();
        dialog
            .title(format!("Edit {}", property.label()))
            .on_ok(move |_, window, cx| {
                save_form.update(cx, |form, cx| form.save(window, cx));
                false
            })
            .overlay_closable(false)
            .keyboard(!busy)
            .close_button(!busy)
            .child(form.clone())
            .footer(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        Button::new("save-annotation")
                            .tooltip(if property == Property::Name {
                                "Save · Enter"
                            } else {
                                "Save · Enter; new line · Shift+Enter"
                            })
                            .label(if busy { "Saving…" } else { "Save" })
                            .disabled(busy)
                            .on_click(move |_, window, cx| {
                                button_form.update(cx, |form, cx| form.save(window, cx));
                            }),
                    )
                    .child(
                        Button::new("cancel-annotation")
                            .ghost()
                            .label("Cancel")
                            .disabled(busy)
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    ),
            )
    });
}
impl EditForm {
    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let image = self.context.program.image.clone();
        if !ready(&image, cx) {
            self.error = Some(
                "Project is busy or unavailable; reload annotations and reopen this form.".into(),
            );
            cx.notify();
            return;
        }
        let current = snapshot(&image, cx).unwrap();
        if current.revision() != self.document.revision() {
            self.error = Some("Project changed; reopen the form before saving.".into());
            cx.notify();
            return;
        }
        let document = self.document.clone();
        let program = self.context.program.clone();
        let property = self.property;
        let location = program.location(self.context.address());
        let value = self.field.value(cx);
        self.busy = true;
        self.error = None;
        panel_hub::hub(cx).update(cx, |hub, cx| {
            hub.knowledge.get_mut(&image).unwrap().busy = true;
            cx.notify();
        });
        let work = cx.background_executor().spawn(async move {
            document.edit(document.revision(), &program, location, property, value)
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            let _ = cx.update(|window, cx| {
                let error = finish(&image, result, false, cx);
                let _ = this.update(cx, |this, cx| {
                    this.busy = false;
                    this.error = error;
                    if this.error.is_none() {
                        window.close_dialog(cx);
                    } else {
                        cx.notify();
                    }
                });
            });
        })
        .detach();
        cx.notify();
    }
}
impl Render for EditForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let field = match &self.field {
            Field::Name(state) => Input::new(state).disabled(self.busy).into_any_element(),
            Field::Comment(state) => Textarea::new(state)
                .h(px(130.))
                .disabled(self.busy)
                .into_any_element(),
        };
        let mut body=div().flex().flex_col().gap_3().child(format!("{} · 0x{:x}",self.context.program.name,self.context.address()))
            .child("User annotation only. Engine analysis is unchanged. Clear the field to remove the annotation.")
            .child(field);
        if let Some(error) = &self.error {
            body = body.child(error.clone());
        }
        body.capture_action(cx.listener(
            |this, action: &gpui_kit::component::input::Enter, window, cx| {
                if let Field::Comment(state) = &this.field
                    && state.focus_handle(cx).is_focused(window)
                    && !action.shift
                {
                    this.save(window, cx);
                    cx.stop_propagation();
                } else {
                    cx.propagate();
                }
            },
        ))
    }
}
