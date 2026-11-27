use crate::program_panel::ProgramPanel;
use gpui_kit::{
    component::{
        Sizable, WindowExt,
        button::Button,
        input::{Input, InputEvent, InputState},
    },
    *,
};
use kirin_application::context::ProgramContext;

struct GoTo {
    view: WeakEntity<ProgramPanel>,
    context: ProgramContext,
    field: Entity<InputState>,
    error: Option<String>,
}

pub fn open(
    view: WeakEntity<ProgramPanel>,
    context: ProgramContext,
    window: &mut Window,
    cx: &mut App,
) {
    let field = cx.new(|cx| InputState::new(window, cx).placeholder("Address or symbol"));
    let form = cx.new(|cx| {
        cx.subscribe_in(
            &field,
            window,
            |this: &mut GoTo, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.submit(window, cx);
                }
            },
        )
        .detach();
        GoTo {
            view,
            context,
            field,
            error: None,
        }
    });
    let first = std::cell::Cell::new(true);
    window.open_dialog(cx, move |dialog, window, cx| {
        if first.replace(false) {
            form.read(cx)
                .field
                .clone()
                .update(cx, |field, cx| field.focus(window, cx));
        }
        dialog
            .title("Go to address or symbol")
            .on_ok(|_, _, _| false)
            .child(form.clone())
    });
}
impl GoTo {
    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let knowledge = crate::knowledge_ui::snapshot(&self.context.program.image, cx);
        match kirin_application::goto::resolve(
            &self.context.program,
            knowledge.as_deref(),
            self.context.address(),
            self.field.read(cx).value().as_ref(),
        ) {
            Ok(address) => {
                let result = self.view.update(cx, |panel, cx| {
                    window.close_dialog(cx);
                    panel.navigate(address, cx);
                    window.focus(&panel.focus, cx);
                });
                if result.is_err() {
                    self.error = Some("The originating program view is closed".into());
                }
            }
            Err(error) => self.error = Some(error),
        }
        cx.notify();
    }
}
impl Render for GoTo {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut body = div().flex().flex_col().gap_3()
            .child(Input::new(&self.field))
            .child(div().text_xs().child(format!("Hex addresses and offsets. Exact symbol names. Examples: 0x1000, name+10, +20. Relative to 0x{:x}.", self.context.address())));
        if let Some(error) = &self.error {
            body = body.child(error.clone());
        }
        body.child(
            Button::new("go-to-submit")
                .small()
                .label("Go")
                .on_click(cx.listener(|this, _, window, cx| this.submit(window, cx))),
        )
    }
}
