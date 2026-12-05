//! Dock panel shown when no program is open, with recent files and import actions.

mod art;

use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    component::{
        ActiveTheme, Icon, IconName, Sizable,
        button::{Button, ButtonVariants},
        dock::{BasePanel, Panel, PanelEvent, PanelInfo, PanelState},
        kbd::Kbd,
        menu::{ContextMenuExt, PopupMenu, PopupMenuItem},
    },
    *,
};
use std::path::PathBuf;

#[derive(Action, Clone, PartialEq, serde::Deserialize)]
#[action(namespace = kirin, no_json)]
/// Opens the recent project at `path`.
pub struct OpenRecent {
    /// Path of the project to open.
    pub path: PathBuf,
}
#[derive(Action, Clone, PartialEq, serde::Deserialize)]
#[action(namespace = kirin)]
/// Clears the list of recent projects.
pub struct ClearRecent;

/// Panel shown when no program is open, with recent projects and import actions.
pub struct WelcomePanel {
    id: u64,
    focus: FocusHandle,
    recent: kirin_app::recent::RecentFiles,
    sky: art::Sky,
}
impl WelcomePanel {
    /// Creates the panel with an optional saved id.
    pub fn new(id: Option<u64>, cx: &mut Context<Self>) -> Self {
        Self {
            id: kirin_app::identity::restore(id),
            focus: cx.focus_handle(),
            recent: Default::default(),
            sky: art::Sky::new(),
        }
    }

    /// Replaces the recent projects shown.
    pub fn set_recent(&mut self, recent: &kirin_app::recent::RecentFiles, cx: &mut Context<Self>) {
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
    fn title_suffix(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        crate::workspace::tabs::take_search(cx.entity_id(), cx)
    }

    fn title(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::workspace::dock_skin::tab_title(
            cx.entity_id(),
            crate::workspace::dock_skin::panel_title("Welcome", "", cx),
            None,
            false,
            cx,
        )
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
                        .child("Recent projects"),
                )
                .when(!self.recent.files().is_empty(), |row| {
                    row.child(
                        Button::new("clear-recent")
                            .ghost()
                            .small()
                            .label("Clear")
                            .tooltip("Clear this list; the project files are kept")
                            .on_click(|_, window, cx| {
                                window.dispatch_action(Box::new(ClearRecent), cx)
                            }),
                    )
                }),
        );

        if self.recent.files().is_empty() {
            recent = recent.child(
                div()
                    .rounded(cx.theme().radius_lg)
                    .border_1()
                    .border_dashed()
                    .border_color(cx.theme().border)
                    .py_8()
                    .px_4()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_2()
                    .child(
                        Icon::new(IconName::Inbox)
                            .size_6()
                            .text_color(cx.theme().muted_foreground),
                    )
                    .child(div().text_sm().child("No recent projects"))
                    .child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child("Projects you save or open appear here."),
                    ),
            );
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
                    div()
                        .id(("recent-row", index))
                        .context_menu({
                            let path = path.clone();
                            move |menu, _, _| recent_menu(menu, &path)
                        })
                        .child(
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
                                        .child(
                                            div()
                                                .w_full()
                                                .text_sm()
                                                .text_ellipsis()
                                                .child(filename),
                                        )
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
                                    window.dispatch_action(
                                        Box::new(OpenRecent { path: path.clone() }),
                                        cx,
                                    )
                                }),
                        ),
                );
            }
        }
        let keys = |stroke: Keystroke| {
            div()
                .w(px(100.))
                .flex()
                .flex_shrink_0()
                .child(Kbd::new(stroke))
        };
        let tips = div()
            .flex()
            .flex_col()
            .gap_3()
            .min_w_0()
            .when(!narrow, |this| this.w(px(330.)).flex_shrink_0())
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .child("Shortcuts"),
                    )
                    .child(
                        Button::new("all-shortcuts")
                            .ghost()
                            .small()
                            .label("All shortcuts")
                            .tooltip("Show and edit every keyboard shortcut")
                            .on_click(|_, window, cx| {
                                window.dispatch_action(
                                    crate::keybindings::command_action("kirin.shortcuts"),
                                    cx,
                                )
                            }),
                    ),
            )
            .children(
                [
                    ("kirin.find", "Go to or find in program"),
                    ("kirin.follow-target", "Follow the selected reference"),
                    ("kirin.back", "Go back"),
                    ("kirin.references", "Show references"),
                    ("kirin.commands", "Run a command"),
                ]
                .into_iter()
                // Shows the effective keybindings. A command without a keybinding is left out.
                .filter_map(|(command, action)| {
                    Some((crate::keybindings::first_keystroke(command, cx)?, action))
                })
                .map(|(shortcut, action)| {
                    div()
                        .flex()
                        .items_center()
                        .gap_3()
                        .child(keys(shortcut))
                        .child(
                            div()
                                .text_sm()
                                .text_color(cx.theme().muted_foreground)
                                .child(action),
                        )
                }),
            );
        let action = |id: &'static str,
                      icon: IconName,
                      title: &'static str,
                      body: &'static str,
                      shortcut: Option<String>,
                      cx: &App| {
            div()
                .id(id)
                .flex_1()
                .min_w_0()
                .p_4()
                .flex()
                .gap_3()
                .rounded(cx.theme().radius_lg)
                .border_1()
                .border_color(cx.theme().border)
                .cursor_pointer()
                .hover(|card| card.bg(cx.theme().secondary))
                .child(
                    Icon::new(icon)
                        .size_5()
                        .flex_shrink_0()
                        .text_color(cx.theme().muted_foreground),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .min_w_0()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(title))
                                .when_some(shortcut, |row, shortcut| {
                                    row.child(
                                        div()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(shortcut),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .text_sm()
                                .text_color(cx.theme().muted_foreground)
                                .child(body),
                        ),
                )
        };
        let actions = div()
            .flex()
            .gap_3()
            .when(narrow, |this| this.flex_col())
            .child(
                action(
                    "welcome-open",
                    IconName::FolderOpen,
                    "Import binary…",
                    "Import executables, object files, and raw binaries for analysis.",
                    crate::keybindings::first_text("kirin.import", cx),
                    cx,
                )
                .on_click(|_, window, cx| {
                    window.dispatch_action(crate::keybindings::command_action("kirin.import"), cx)
                }),
            )
            .child(
                action(
                    "welcome-open-project",
                    IconName::File,
                    "Open project…",
                    "Continue working on a previously saved Kirin project.",
                    crate::keybindings::first_text("kirin.open-project", cx),
                    cx,
                )
                .on_click(|_, window, cx| {
                    window.dispatch_action(
                        crate::keybindings::command_action("kirin.open-project"),
                        cx,
                    )
                }),
            );
        let header = div()
            .flex()
            .items_start()
            .justify_between()
            .gap_4()
            .mb_6()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    // Shrinks so the tagline wraps instead of pushing the Preferences button
                    // out of the window.
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .text_xl()
                            .font_weight(FontWeight::MEDIUM)
                            .child("Welcome to Kirin"),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child("Import a binary or open a project to get started."),
                    ),
            )
            .child(
                Button::new("welcome-preferences")
                    .ghost()
                    .small()
                    .flex_shrink_0()
                    .icon(IconName::Settings)
                    .label("Preferences")
                    .tooltip(
                        match crate::keybindings::first_text("kirin.preferences", cx) {
                            Some(key) => format!("Preferences ({key})"),
                            None => "Preferences".into(),
                        },
                    )
                    .on_click(|_, window, cx| {
                        window.dispatch_action(
                            crate::keybindings::command_action("kirin.preferences"),
                            cx,
                        )
                    }),
            );
        let content = div()
            .id("welcome-screen")
            .size_full()
            .overflow_y_scroll()
            .track_focus(&self.focus)
            .child(
                div()
                    .w_full()
                    .max_w(px(940.))
                    .mx_auto()
                    .px(if narrow { px(24.) } else { px(56.) })
                    .py(px(56.))
                    .child(
                        // The sky keeps its moon and planets clear of this area.
                        div()
                            .relative()
                            .child(self.sky.measure())
                            .child(header)
                            .child(actions)
                            .child(
                                div()
                                    .flex()
                                    .gap(px(40.))
                                    .mt(px(40.))
                                    .when(narrow, |this| this.flex_col())
                                    .child(recent)
                                    .child(tips),
                            ),
                    ),
            );
        // The sky stays put while the content scrolls over it.
        div()
            .relative()
            .size_full()
            .child(self.sky.render(cx))
            .child(content)
    }
}

/// Menu label for revealing a file, using the file manager name of the current platform.
const SHOW_IN_FOLDER: &str = if cfg!(target_os = "macos") {
    "Show in Finder"
} else if cfg!(target_os = "windows") {
    "Show in File Explorer"
} else {
    "Show in file manager"
};

/// Builds the context menu for a recent project.
fn recent_menu(menu: PopupMenu, path: &std::path::Path) -> PopupMenu {
    let open = path.to_path_buf();
    let new_window = path.to_path_buf();
    let show = path.to_path_buf();
    let copy = path.to_path_buf();
    let remove = path.to_path_buf();
    menu.item(PopupMenuItem::new("Open").on_click(move |_, window, cx| {
        window.dispatch_action(Box::new(OpenRecent { path: open.clone() }), cx)
    }))
    .item(
        PopupMenuItem::new("Open in new window").on_click(move |_, _, cx| {
            let path = new_window.clone();
            crate::workspace::workspaces::open_then(cx, move |workspace, window, cx| {
                workspace.open_project(path, window, cx)
            });
        }),
    )
    .separator()
    .item(PopupMenuItem::new(SHOW_IN_FOLDER).on_click(move |_, _, cx| cx.reveal_path(&show)))
    .item(PopupMenuItem::new("Copy path").on_click(move |_, _, cx| {
        cx.write_to_clipboard(ClipboardItem::new_string(
            copy.to_string_lossy().into_owned(),
        ))
    }))
    .separator()
    .item(
        PopupMenuItem::new("Remove from recent projects").on_click(move |_, _, cx| {
            let path = remove.clone();
            crate::workspace::workspaces::update_recent(cx, move |recent| recent.remove(&path));
        }),
    )
}
