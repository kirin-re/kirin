//! The dock's panels, and how a saved layout builds each kind again.
pub(crate) mod companion;
pub(crate) mod decompiler;
pub(crate) mod placeholder;
pub(crate) mod program;
pub(crate) mod source_menu;
pub(crate) mod welcome;
use crate::workspace::{layout, workspaces};
use companion::CompanionPanel;
use gpui_kit::{
    component::dock::{PanelInfo, panel_handle, register_panel},
    *,
};
use placeholder::WorkingPanel;

/// Registers every panel kind a saved layout can name.
pub fn register(cx: &mut App) {
    register_panel(cx, "kirin.welcome", |build, _, cx| {
        if let Some(panel) = layout::reuse_panel(build.state(), cx) {
            return panel;
        }
        let id = match build.info() {
            PanelInfo::Panel(value) => value["id"].as_u64(),
            _ => None,
        };
        panel_handle(cx.new(|cx| welcome::WelcomePanel::new(id, cx)))
    });
    register_panel(cx, "kirin.decompiler", |build, window, cx| {
        if let Some(panel) = layout::reuse_panel(build.state(), cx) {
            return panel;
        }
        let value = match build.info() {
            PanelInfo::Panel(value) => value.clone(),
            _ => serde_json::Value::Null,
        };
        panel_handle(cx.new(|cx| decompiler::DecompilerPanel::restore(&value, window, cx)))
    });
    register_panel(cx, "kirin.companion", |build, window, cx| {
        if let Some(panel) = layout::reuse_panel(build.state(), cx) {
            return panel;
        }
        let value = match build.info() {
            PanelInfo::Panel(value) => value.clone(),
            _ => serde_json::Value::Null,
        };
        panel_handle(cx.new(|cx| CompanionPanel::restore(&value, window, cx)))
    });
    for name in ["kirin.sample-program", "kirin.program"] {
        register_panel(cx, name, |build, window, cx| {
            if let Some(panel) = layout::reuse_panel(build.state(), cx) {
                return panel;
            }
            let value = match build.info() {
                PanelInfo::Panel(value) => value.clone(),
                _ => serde_json::Value::Null,
            };
            let window = workspaces::id(window);
            match program::ProgramPanel::prepare_restore(&value, window, cx) {
                Ok((view, notes, source)) => panel_handle(
                    cx.new(|cx| program::ProgramPanel::restore(&value, view, notes, source, cx)),
                ),
                Err(error) => panel_handle(cx.new(|cx| {
                    let mut panel = WorkingPanel::new("Program unavailable".into(), error, cx);
                    panel.saved = Some(build.state().clone());
                    panel
                })),
            }
        });
    }
    register_panel(cx, "kirin.working-panel", |build, _, cx| {
        if let Some(panel) = layout::reuse_panel(build.state(), cx) {
            return panel;
        }
        let (title, content) = match build.info() {
            PanelInfo::Panel(value) => (
                value["title"]
                    .as_str()
                    .unwrap_or("Recovered panel")
                    .to_owned(),
                value["content"].as_str().unwrap_or("").to_owned(),
            ),
            _ => (
                "Recovered panel".into(),
                "Panel state could not be decoded".into(),
            ),
        };
        panel_handle(cx.new(|cx| {
            let mut panel = WorkingPanel::new(title, content, cx);
            if let PanelInfo::Panel(value) = build.info() {
                panel.id = kirin_application::identity::restore(value["id"].as_u64());
            }
            panel
        }))
    });
}
