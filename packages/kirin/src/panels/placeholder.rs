//! Panels that stand in for one the layout cannot show: `UnavailablePanel`
//! where a saved panel kind is not available, `WorkingPanel` (a title and a
//! message) where a program view could not be restored. Both keep the
//! saved state they replace.
use gpui_kit::{
    component::{
        IconName,
        dock::{BasePanel, Panel, PanelEvent, PanelInfo, PanelState},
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
        crate::workspace::tabs::take_search(cx.entity_id(), cx)
    }
    fn title(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::workspace::dock_skin::tab_title(
            cx.entity_id(),
            crate::workspace::dock_skin::panel_title(
                self.state.panel_name.clone(),
                " (unavailable)",
                cx,
            ),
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
            .child(crate::widgets::panel_state::empty(
                IconName::CircleAlert,
                crate::widgets::panel_state::Tone::Warning,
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

pub(crate) struct WorkingPanel {
    pub(super) id: u64,
    pub(super) saved: Option<PanelState>,
    title: String,
    content: String,
    focus: FocusHandle,
}
impl WorkingPanel {
    pub(super) fn new(title: String, content: String, cx: &mut Context<Self>) -> Self {
        Self {
            id: kirin_application::identity::allocate(),
            saved: None,
            title,
            content,
            focus: cx.focus_handle(),
        }
    }
}
impl Focusable for WorkingPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}
impl EventEmitter<PanelEvent> for WorkingPanel {}
impl BasePanel for WorkingPanel {
    fn panel_name(&self) -> &'static str {
        "kirin.working-panel"
    }
    fn dump(&self, _: &App) -> PanelState {
        if let Some(state) = &self.saved {
            return state.clone();
        }
        let mut state = PanelState::new("kirin.working-panel");
        state.info = PanelInfo::panel(
            serde_json::json!({"version":1,"id":self.id,"title":self.title,"content":self.content}),
        );
        state
    }
}
impl Panel for WorkingPanel {
    fn title_suffix(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        crate::workspace::tabs::take_search(cx.entity_id(), cx)
    }
    fn title(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.title.clone()
    }
}
impl Render for WorkingPanel {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("working-content")
            .track_focus(&self.focus)
            .size_full()
            .p_3()
            .child(self.content.clone())
    }
}
