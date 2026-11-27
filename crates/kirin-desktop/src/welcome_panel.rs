use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    component::{
        ActiveTheme, Icon, IconName, Sizable,
        button::{Button, ButtonVariants},
        dock::{BasePanel, Panel, PanelEvent, PanelInfo, PanelState},
    },
    *,
};
use std::path::PathBuf;

#[derive(Action, Clone, PartialEq, serde::Deserialize)]
#[action(namespace = kirin, no_json)]
pub struct OpenRecent {
    pub path: PathBuf,
}
#[derive(Action, Clone, PartialEq, serde::Deserialize)]
#[action(namespace = kirin)]
pub struct ClearRecent;

pub struct WelcomePanel {
    id: u64,
    focus: FocusHandle,
    recent: kirin_application::recent::RecentFiles,
}
impl WelcomePanel {
    pub fn new(id: Option<u64>, cx: &mut Context<Self>) -> Self {
        Self {
            id: kirin_application::identity::restore(id),
            focus: cx.focus_handle(),
            recent: Default::default(),
        }
    }
    pub fn set_recent(
        &mut self,
        recent: &kirin_application::recent::RecentFiles,
        cx: &mut Context<Self>,
    ) {
        self.recent = recent.clone();
        cx.notify();
    }
}
impl Focusable for WelcomePanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}
impl EventEmitter<PanelEvent> for WelcomePanel {}
impl BasePanel for WelcomePanel {
    fn closable(&self, _: &App) -> bool {
        false
    }
    fn panel_name(&self) -> &'static str {
        "kirin.welcome"
    }
    fn dump(&self, _: &App) -> PanelState {
        let mut state = PanelState::new("kirin.welcome");
        state.info = PanelInfo::panel(serde_json::json!({"version":1,"id":self.id}));
        state
    }
}
impl Panel for WelcomePanel {
    fn title(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::dock_skin::panel_title("Welcome", "", cx)
    }
}
impl Render for WelcomePanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let narrow = window.viewport_size().width < px(720.);
        let mut recent = div().flex().flex_col().gap_1().min_w_0().flex_1().child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .mb_2()
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
                        .child("Recent files"),
                )
                .when(!self.recent.files().is_empty(), |row| {
                    row.child(
                        Button::new("clear-recent")
                            .ghost()
                            .small()
                            .label("Clear")
                            .tooltip("Clear recent files; your files and annotations are kept")
                            .on_click(|_, window, cx| {
                                window.dispatch_action(Box::new(ClearRecent), cx)
                            }),
                    )
                }),
        );
        if self.recent.files().is_empty() {
            recent = recent.child(div().rounded_md().border_1().border_color(cx.theme().border)
                .p_4().flex().flex_col().gap_2()
                .child(div().text_sm().child("Your work starts here"))
                .child(div().text_sm().text_color(cx.theme().muted_foreground)
                    .child("Open a binary to explore its code. Files you open will appear here for quick access.")));
        } else {
            for (index, path) in self.recent.files().iter().enumerate() {
                let path = path.clone();
                let filename = path
                    .file_name()
                    .unwrap_or(path.as_os_str())
                    .to_string_lossy()
                    .into_owned();
                let directory = path
                    .parent()
                    .map(|parent| parent.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let (filename, directory) = self
                    .recent
                    .label(&path)
                    .cloned()
                    .unwrap_or((filename, directory));
                recent = recent.child(
                    Button::new(("recent-file", index))
                        .ghost()
                        .w_full()
                        .h(px(56.))
                        .justify_start()
                        .tooltip(path.to_string_lossy().into_owned())
                        .accessibility_label(format!("Open {}", path.display()))
                        .child(
                            Icon::new(IconName::File)
                                .small()
                                .text_color(cx.theme().muted_foreground),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .items_start()
                                .min_w_0()
                                .flex_1()
                                .gap_1()
                                .child(div().w_full().text_sm().text_ellipsis().child(filename))
                                .child(
                                    div()
                                        .w_full()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .text_ellipsis()
                                        .child(directory),
                                ),
                        )
                        .on_click(move |_, window, cx| {
                            window.dispatch_action(Box::new(OpenRecent { path: path.clone() }), cx)
                        }),
                );
            }
        }
        let tips = div().flex().flex_col().gap_4().min_w_0().when(!narrow, |this| this.w(px(250.)))
            .child(div().text_sm().font_weight(FontWeight::MEDIUM).child("Getting around"))
            .children([
                ("Find your way", "Use the Explorer to find functions and data. Press G to jump to an address or symbol."),
                ("Follow the code", "Ctrl-click a reference to follow it. Alt+Left takes you back."),
                ("Make it yours", "Rename symbols and add comments as you work. Your annotations are saved automatically."),
            ].into_iter().map(|(title, body)| div().flex().flex_col().gap_1()
                .child(div().text_sm().child(title))
                .child(div().text_sm().text_color(cx.theme().muted_foreground).child(body))))
            .child(Button::new("welcome-preferences").ghost().small().justify_start().label("Preferences")
                .on_click(|_, window, cx| window.dispatch_action(Box::new(crate::OpenPreferences), cx)));
        div().id("welcome-screen").size_full().overflow_y_scroll().track_focus(&self.focus)
            .child(div().w_full().max_w(px(940.)).mx_auto().px(if narrow { px(24.) } else { px(56.) }).py(px(56.))
                .child(div().flex().flex_col().gap_3().mb(px(40.))
                    .child(div().text_xl().font_weight(FontWeight::MEDIUM).child("Welcome to Kirin"))
                    .child(div().text_sm().text_color(cx.theme().muted_foreground)
                        .child("Explore binaries, understand code, and keep track of what you find."))
                    .child(div().flex().items_center().gap_3().mt_2()
                        .child(Button::new("welcome-open").primary().icon(IconName::FolderOpen).label("Open binary…")
                            .on_click(|_, window, cx| window.dispatch_action(Box::new(crate::OpenBinary), cx)))
                        .child(div().text_xs().text_color(cx.theme().muted_foreground).child("Ctrl+O"))
                        .child(Button::new("welcome-import-raw").ghost().label("Import raw binary…")
                            .on_click(|_, window, cx| window.dispatch_action(Box::new(crate::commands::InvokeCommand { id: "kirin.import-raw".into() }), cx)))))
                .child(div().flex().gap(px(40.)).when(narrow, |this| this.flex_col())
                    .child(recent).child(tips)))
    }
}
