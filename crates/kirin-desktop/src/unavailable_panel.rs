//! A readable stand-in that returns the provider's saved state verbatim.
use gpui_kit::{
    component::{
        dock::{BasePanel, Panel, PanelEvent, PanelState},
        empty::{Empty, EmptyDescription, EmptyHeader, EmptyTitle},
    },
    *,
};

pub struct UnavailablePanel {
    state: PanelState,
    focus: FocusHandle,
}
impl UnavailablePanel {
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
    fn title(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::dock_skin::panel_title(self.state.panel_name.clone(), " · unavailable", cx)
    }
}
impl Render for UnavailablePanel {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().flex().track_focus(&self.focus).child(
            Empty::new().header(
                EmptyHeader::new()
                    .title(EmptyTitle::new().child("Panel unavailable"))
                    .description(EmptyDescription::new().child(format!(
                        "This build cannot open {}. Its saved state is retained so it can be restored when the panel is available again.",
                        self.state.panel_name,
                    ))),
            ),
        )
    }
}
