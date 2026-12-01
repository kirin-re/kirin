//! Placeholder panel shown when a saved panel type isn't currently available.
use gpui_kit::{
    component::{
        IconName,
        dock::{BasePanel, Panel, PanelEvent, PanelState},
    },
    *,
};

pub struct UnavailablePanel {
    state: PanelState,
    focus: FocusHandle,
}
impl UnavailablePanel {
    pub fn tab_label(&self) -> String {
        format!("{} (unavailable)", self.state.panel_name)
    }
    pub fn new(state: PanelState, cx: &mut Context<Self>) -> Self {
        Self {
            state,
            focus: cx.focus_handle(),
        }
    }
}
impl Focusable for UnavailablePanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}
impl EventEmitter<PanelEvent> for UnavailablePanel {}
impl BasePanel for UnavailablePanel {
    fn panel_name(&self) -> &'static str {
        "kirin.unavailable"
    }
    fn dump(&self, _: &App) -> PanelState {
        self.state.clone()
    }
}
impl Panel for UnavailablePanel {
    fn title_suffix(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        crate::tabs::take_search(cx.entity_id(), cx)
    }
    fn title(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::dock_skin::tab_title(
            cx.entity_id(),
            crate::dock_skin::panel_title(self.state.panel_name.clone(), " (unavailable)", cx),
            None,
            false,
            cx,
        )
    }
}
impl Render for UnavailablePanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .track_focus(&self.focus)
            .child(crate::panel_state::empty(
                IconName::CircleAlert,
                crate::panel_state::Tone::Warning,
                "Panel unavailable",
                Some(
                    format!(
                        "This build cannot open {}. Its saved state is kept.",
                        self.state.panel_name
                    )
                    .into(),
                ),
                cx,
            ))
    }
}
