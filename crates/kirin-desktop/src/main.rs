mod about_ui;
mod alerts;
mod archive_import_ui;
mod assembly_style;
mod assets;
mod classification_form;
mod classification_ui;
mod commands;
mod companion_panel;
mod decode_ui;
mod dialog_window;
mod dock_skin;
mod field_ui;
mod function_ui;
mod graph_view;
mod keybindings;
mod knowledge_ui;
mod layout;
mod linear_layout;
mod linear_minimap;
mod listing_selection;
mod memory_ui;
mod menubar_style;
mod panel_hub;
mod panel_movement;
mod panel_state;
mod pinch;
mod preferences_ui;
mod pseudocode_panel;
mod raw_import_ui;
mod reference_ui;
mod region_editor;
mod search_popover;
mod shortcuts_ui;
mod sidebar_row;
mod signature_ui;
mod source_menu;
mod status_activity;
mod status_segments;
mod strings_ui;
mod tab_search;
mod tabs;
mod themes_ui;
mod type_complete;
mod types_ui;
mod unavailable_panel;
mod welcome_panel;
use companion_panel::{Companion, CompanionPanel};
mod location_menu;
mod program_menu;
mod program_panel;
mod project_ui;
use gpui_kit::component::{
    ActiveTheme, Disableable, Sizable, TitleBar,
    button::{Button, ButtonVariants},
    dock::{
        BasePanel, DockArea, DockAreaState, DockEvent, DockLayout, DockPlacement, DockSkin, Panel,
        PanelEvent, PanelInfo, PanelState, panel_handle, register_panel,
    },
    menu::AppMenuBar,
    status_bar::StatusBar,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use kirin_application::open::{OpenRequest, PreparedProgram};
use std::{path::PathBuf, rc::Rc};
actions!(
    kirin,
    [
        ImportBinary,
        OpenProject,
        CancelAnalysis,
        RunCommand,
        FindProgram,
        OpenPreferences,
        QuitKirin
    ]
);

struct WorkingPanel {
    id: u64,
    saved: Option<PanelState>,
    title: String,
    content: String,
    focus: FocusHandle,
}
impl WorkingPanel {
    fn new(title: String, content: String, cx: &mut Context<Self>) -> Self {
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
        crate::tabs::take_search(cx.entity_id(), cx)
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

/// A workspace problem shown as a strip until resolved or dismissed. One banner
/// per `key`, so a repeated failure replaces rather than stacks.
struct Banner {
    key: &'static str,
    tone: alerts::Tone,
    title: Option<String>,
    message: String,
    /// Import that can be retried from the banner.
    retry: Option<(PathBuf, Option<kirin_domain::raw_image::RawImage>)>,
}

struct Workspace {
    /// The window title last set: the active program's project.
    window_title: String,
    menu_bar: Entity<AppMenuBar>,
    menu_signature: Vec<(String, bool)>,
    focus: FocusHandle,
    palette: Option<commands::Palette>,
    /// Commands run from the palette this session, most recent first.
    recent_commands: Vec<String>,
    registry: kirin_application::registry::Registry,
    dock: Entity<DockArea>,
    welcome: Entity<welcome_panel::WelcomePanel>,
    recent: kirin_application::recent::RecentFiles,
    recent_writer: std::sync::Arc<kirin_application::session::Writer>,
    recent_writable: bool,
    showing_welcome: bool,
    _skin: Rc<DockSkin>,
    previous: Option<DockAreaState>,
    compact_level: u8,
    auto_collapsed: [bool; 2],
    banners: Vec<Banner>,
    session_path: PathBuf,
    session_writable: bool,
    pending: Option<OpenRequest>,
    opening_name: Option<String>,
    generation: u64,
    session_writer: std::sync::Arc<kirin_application::session::Writer>,
    pending_save: Option<Task<()>>,
}
impl Workspace {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        themes_ui::apply(Some(window), cx);
        cx.observe_window_appearance(window, |_, window, cx| {
            themes_ui::apply(Some(window), cx);
            cx.notify();
        })
        .detach();
        let (dock, skin) = dock_skin::dock_area(window, cx);
        let session_path = session_path();
        let recent_path = session_path.with_file_name("recent-files.json");
        let recent_missing = !recent_path.exists();
        let recent = kirin_application::recent::RecentFiles::load(&recent_path);
        let recent_writable = recent.is_ok();
        let recent = recent.unwrap_or_default();
        let welcome = cx.new(|cx| {
            let mut welcome = welcome_panel::WelcomePanel::new(None, cx);
            welcome.set_recent(&recent, cx);
            welcome
        });
        let mut this = Self {
            menu_bar: AppMenuBar::new(cx),
            menu_signature: Vec::new(),
            focus: cx.focus_handle(),
            palette: None,
            recent_commands: Vec::new(),
            registry: kirin_application::commands::builtins(),
            dock,
            welcome,
            recent,
            recent_writer: std::sync::Arc::new(kirin_application::session::Writer::new(
                recent_path,
            )),
            recent_writable,
            showing_welcome: false,
            _skin: skin,
            previous: None,
            compact_level: 255,
            auto_collapsed: [false; 2],
            banners: Vec::new(),
            session_writer: std::sync::Arc::new(kirin_application::session::Writer::new(
                session_path.clone(),
            )),
            pending_save: None,
            session_path,
            session_writable: true,
            pending: None,
            opening_name: None,
            generation: 0,
            window_title: String::new(),
        };
        cx.observe(&panel_hub::hub(cx), |this, _, cx| {
            this.save(cx);
            cx.notify();
        })
        .detach();
        cx.subscribe_in(
            &panel_hub::hub(cx),
            window,
            |this, hub, event: &panel_hub::RevealProgram, window, cx| {
                let view = hub
                    .read(cx)
                    .views
                    .get(&event.source)
                    .and_then(|view| view.upgrade());
                if let Some(view) = view {
                    let id = panel_handle(view.clone()).panel_id(cx);
                    view.update(cx, |view, cx| {
                        view.navigate(event.address, cx);
                        window.focus(&view.focus, cx);
                    });
                    this.dock
                        .update(cx, |dock, cx| dock.select_panel(id, window, cx));
                }
            },
        )
        .detach();
        let saved_session = std::fs::read(&this.session_path);
        if let Ok(bytes) = &saved_session
            && let Ok(value) = serde_json::from_slice(bytes)
            && let Err(error) = reserve_panel_ids(&value)
        {
            this.session_writable = false;
            this.warn(
                "layout",
                "Layout not restored",
                format!("{error}. The saved file is kept."),
            );
        }
        let mut layout_restored = false;
        match saved_session {
            Ok(bytes) if this.session_writable => {
                match serde_json::from_slice::<DockAreaState>(&bytes) {
                    Ok(state) if state.version == Some(1) => {
                        if let Err(error) = this
                            .dock
                            .update(cx, |dock, cx| dock.load(state, window, cx))
                        {
                            this.session_writable = false;
                            this.warn(
                                "layout",
                                "Layout not restored",
                                format!("{error}. The saved file is kept."),
                            );
                        } else {
                            layout_restored = true;
                        }
                    }
                    _ => {
                        this.session_writable = false;
                        this.warn(
                            "layout",
                            "Layout not restored",
                            "The saved layout is damaged or from another version. It is kept unchanged.".into(),
                        );
                    }
                }
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                this.session_writable = false;
                this.warn(
                    "layout",
                    "Layout not restored",
                    format!("{error}. The saved file is kept."),
                );
            }
        }
        if !layout_restored {
            this.default_layout(window, cx);
        }
        if recent_missing
            && let Ok(bytes) = std::fs::read(&this.session_path)
            && let Ok(value) = serde_json::from_slice::<serde_json::Value>(&bytes)
        {
            for path in session_sources(&value).into_iter().rev() {
                this.recent.opened(path);
            }
            this.persist_recent(cx);
        }
        cx.subscribe_in(
            &this.dock,
            window,
            |this, _, event: &DockEvent, window, cx| {
                if matches!(event, DockEvent::LayoutChanged) {
                    this.dock.update(cx, |dock, cx| {
                        for placement in [
                            DockPlacement::Left,
                            DockPlacement::Right,
                            DockPlacement::Bottom,
                        ] {
                            if dock
                                .layout(placement)
                                .is_some_and(|tree| tree.panels().next().is_none())
                            {
                                dock.remove_dock(placement, window, cx);
                            }
                        }
                    });
                    this.save(cx);
                }
            },
        )
        .detach();
        cx.subscribe_in(
            &panel_hub::hub(cx),
            window,
            |this, _, event: &project_ui::ViewsClosed, window, cx| {
                this.views_closed(event, window, cx)
            },
        )
        .detach();
        let workspace = cx.entity().downgrade();
        // Closing the window quits, once unsaved projects are dealt with.
        window.on_window_should_close(cx, move |window, cx| {
            if panel_hub::allow_discarding_views(window, cx) {
                let _ = workspace.update(cx, |this, cx| this.quit(window, cx));
            }
            false
        });
        cx.on_app_quit(|this, cx| {
            let analysis_save = crate::decode_ui::shutdown(cx);
            this.pending_save.take();
            let work = if this.session_writable {
                let writer = this.session_writer.clone();
                let generation = writer.request();
                let state = this.dock.read(cx).dump(cx);
                Some(
                    cx.background_executor()
                        .spawn(async move { writer.write(generation, &state) }),
                )
            } else {
                None
            };
            let recent_work = if this.recent_writable {
                let writer = this.recent_writer.clone();
                let generation = writer.request();
                let recent = this.recent.clone();
                Some(
                    cx.background_executor()
                        .spawn(async move { writer.write(generation, &recent) }),
                )
            } else {
                None
            };
            async move {
                analysis_save.await;
                if let Some(work) = recent_work
                    && let Err(error) = work.await
                {
                    eprintln!("Could not save recent files on exit: {error}");
                }
                if let Some(work) = work
                    && let Err(error) = work.await
                {
                    eprintln!("Could not save layout on exit: {error}");
                }
            }
        })
        .detach();
        if let Some(path) = std::env::args_os()
            .skip(1)
            .find(|arg| !arg.to_string_lossy().starts_with('-'))
        {
            if std::env::args().any(|arg| arg == "--import-raw") {
                cx.defer_in(window, move |this, window, cx| {
                    this.raw_import_form(PathBuf::from(path), false, window, cx)
                });
            } else {
                this.open_path(PathBuf::from(path), window, cx);
            }
        }
        cx.on_release(|this, _| {
            if let Some(request) = &this.pending {
                request.cancel();
            }
        })
        .detach();
        window.focus(&this.focus, cx);
        this
    }
    fn choose_file(&mut self, _: &ImportBinary, window: &mut Window, cx: &mut Context<Self>) {
        let selection = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Import binary".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = selection.await;
            let _ = this.update_in(cx, |this, window, cx| match result {
                Ok(Ok(Some(paths))) => {
                    if let Some(path) = paths.into_iter().next() {
                        this.open_path(path, window, cx);
                    }
                }
                Ok(Ok(None)) => {}
                error => {
                    this.show_banner(Banner {
                        key: "open",
                        tone: alerts::Tone::Error,
                        title: Some("Could not show the file picker".into()),
                        message: format!("{error:?}"),
                        retry: None,
                    });
                    cx.notify();
                }
            });
        })
        .detach();
    }
    fn cancel_analysis(&mut self, _: &CancelAnalysis, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(request) = self.pending.take() {
            request.cancel();
        }
        self.generation += 1;
        self.opening_name = None;
        cx.notify();
    }
    fn open_path(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.open_with_raw(path, None, window, cx);
    }
    fn open_with_raw(
        &mut self,
        path: PathBuf,
        raw: Option<kirin_domain::raw_image::RawImage>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(request) = self.pending.take() {
            request.cancel();
        }
        let request = OpenRequest::default();
        self.pending = Some(request.clone());
        self.generation += 1;
        let generation = self.generation;
        self.dismiss_banner("open");
        self.opening_name = Some(
            path.file_name()
                .unwrap_or(path.as_os_str())
                .to_string_lossy()
                .into_owned(),
        );
        let retry_path = path.clone();
        let retry_raw = raw.clone();
        cx.notify();
        enum Imported {
            Program(Box<PreparedProgram>),
            /// No header to load from: ask how to interpret the bytes.
            Raw,
            /// A static library: ask which members to import.
            Archive(Vec<kirin_application::open::Member>),
        }
        let work = cx.background_executor().spawn(async move {
            match raw {
                Some(mut raw) => {
                    raw.source_identity = kirin_application::open::source_identity(&path)?;
                    let prepared = request.run_raw(&path, &raw)?.prepare()?;
                    Ok(Imported::Program(Box::new(prepared)))
                }
                None if kirin_application::open::needs_raw_import(&path)? => Ok(Imported::Raw),
                None if kirin_application::open::is_archive(&path) => {
                    Ok(Imported::Archive(request.members(&path)?))
                }
                None => Ok(Imported::Program(Box::new(request.run(&path)?.prepare()?))),
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.generation != generation {
                    return;
                }
                this.pending = None;
                this.opening_name = None;
                match result {
                    Ok(Imported::Program(opened)) => this.open_analyzed(*opened, None, window, cx),
                    Ok(Imported::Raw) => this.raw_import_form(retry_path, true, window, cx),
                    Ok(Imported::Archive(members)) => {
                        this.archive_import_form(retry_path, members, window, cx)
                    }
                    Err(error) => {
                        let name = retry_path
                            .file_name()
                            .unwrap_or(retry_path.as_os_str())
                            .to_string_lossy()
                            .into_owned();
                        this.show_banner(Banner {
                            key: "open",
                            tone: alerts::Tone::Error,
                            title: Some(format!("Could not import {name}")),
                            message: error,
                            retry: Some((retry_path, retry_raw)),
                        });
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }
    fn open_analyzed(
        &mut self,
        opened: PreparedProgram,
        project: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Untitled imports are listed once they are saved.
        if let Some(file) = &project {
            let image = opened.view.program.image.clone();
            self.remember_project(&image, file, Some(opened.source.clone()), cx);
        }
        self.persist_recent(cx);
        let panel = cx.new(|cx| {
            let mut panel = program_panel::ProgramPanel::from_view(opened.view, opened.notes, cx);
            panel.set_source(opened.source);
            panel
        });
        let replace_empty = panel_hub::hub(cx).read(cx).views.is_empty();
        let focus = panel.read(cx).focus.clone();
        self.dock.update(cx, |dock, cx| {
            if replace_empty {
                dock.set_center(
                    DockLayout::tabs().panel_view(panel_handle(panel), cx),
                    window,
                    cx,
                );
            } else {
                dock.add_panel_view(panel_handle(panel), DockPlacement::Center, None, window, cx);
            }
        });
        window.focus(&focus, cx);
        self.save(cx);
        cx.notify();
    }
    fn default_layout(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let inventory = cx.new(|cx| CompanionPanel::new(Companion::Inventory, window, cx));
        let program = if std::env::args().any(|arg| arg == "--sample") {
            panel_handle(cx.new(program_panel::ProgramPanel::sample))
        } else {
            panel_handle(cx.new(|cx| welcome_panel::WelcomePanel::new(None, cx)))
        };
        let context = cx.new(|cx| CompanionPanel::new(Companion::Context, window, cx));
        let decompiler = cx.new(|cx| {
            pseudocode_panel::PseudocodePanel::new(
                kirin_application::navigation::Binding::FollowActive,
                window,
                cx,
            )
        });
        self.dock.update(cx, |dock, cx| {
            dock.set_center(DockLayout::tabs().panel_view(program, cx), window, cx);
            dock.set_dock(
                DockPlacement::Left,
                DockLayout::tabs().panel_view(panel_handle(inventory), cx),
                window,
                cx,
            );
            dock.set_dock_size(DockPlacement::Left, px(240.), window, cx);
            dock.set_dock(
                DockPlacement::Right,
                DockLayout::tabs()
                    .panel_view(panel_handle(decompiler), cx)
                    .panel_view(panel_handle(context), cx),
                window,
                cx,
            );
            dock.set_dock_size(DockPlacement::Right, px(400.), window, cx);
        });
    }
    fn persist_recent(&mut self, cx: &mut Context<Self>) {
        self.welcome
            .update(cx, |welcome, cx| welcome.set_recent(&self.recent, cx));
        if !self.recent_writable {
            return;
        }
        let writer = self.recent_writer.clone();
        let generation = writer.request();
        let recent = self.recent.clone();
        let work = cx
            .background_executor()
            .spawn(async move { writer.write(generation, &recent) });
        cx.spawn(async move |this, cx| {
            if let Err(error) = work.await {
                let _ = this.update(cx, |this, cx| {
                    this.warn("recent", "Recent files not saved", error.to_string());
                    cx.notify();
                });
            }
        })
        .detach();
    }
    fn show_banner(&mut self, banner: Banner) {
        self.banners.retain(|shown| shown.key != banner.key);
        self.banners.push(banner);
    }
    fn dismiss_banner(&mut self, key: &str) {
        self.banners.retain(|shown| shown.key != key);
    }
    fn warn(&mut self, key: &'static str, title: &str, message: String) {
        self.show_banner(Banner {
            key,
            tone: alerts::Tone::Warning,
            title: Some(title.into()),
            message,
            retry: None,
        });
    }
    /// Import progress and workspace problems, in one strip style.
    fn banners(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut strips = div().flex().flex_col().flex_shrink_0();
        if let Some(name) = &self.opening_name {
            strips = strips.child(
                alerts::strip(
                    alerts::Tone::Progress,
                    None,
                    format!("Importing {name}…"),
                    alerts::Density::Regular,
                    cx,
                )
                .child(
                    Button::new("cancel-opening")
                        .small()
                        .label("Cancel")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.execute_command("kirin.cancel-analysis", window, cx)
                        })),
                ),
            );
        }
        for banner in &self.banners {
            let key = banner.key;
            let mut strip = alerts::strip(
                banner.tone,
                banner.title.clone().map(Into::into),
                banner.message.clone(),
                alerts::Density::Regular,
                cx,
            );
            if let Some((path, raw)) = banner.retry.clone() {
                strip = strip.child(
                    Button::new(SharedString::from(format!("retry-{key}")))
                        .small()
                        .label("Retry")
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.open_with_raw(path.clone(), raw.clone(), window, cx)
                        })),
                );
            }
            strips = strips.child(
                strip.child(
                    Button::new(SharedString::from(format!("dismiss-{key}")))
                        .ghost()
                        .xsmall()
                        .icon(gpui_kit::component::IconName::Close)
                        .tooltip("Dismiss")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.dismiss_banner(key);
                            cx.notify();
                        })),
                ),
            );
        }
        strips
    }
    fn adapt_docks(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let width = f32::from(window.viewport_size().width);
        let level = if width < 720. {
            2
        } else if width < 1040. {
            1
        } else {
            0
        };
        for placement in [DockPlacement::Right, DockPlacement::Left] {
            let index = layout::auto_slot(placement).unwrap_or_default();
            let open = self.dock.read(cx).is_dock_open(placement);
            // Reopening a dock manually takes precedence over automatic sizing.
            if self.auto_collapsed[index] && open {
                self.auto_collapsed[index] = false;
            }
            let was_compact = self.compact_level != 255 && self.compact_level > index as u8;
            let compact = level > index as u8;
            if compact && !was_compact && open && self.dock.read(cx).is_dock_collapsible(placement)
            {
                self.dock
                    .update(cx, |dock, cx| dock.toggle_dock(placement, window, cx));
                self.auto_collapsed[index] = true;
            } else if !compact && was_compact && self.auto_collapsed[index] {
                if !open {
                    self.dock
                        .update(cx, |dock, cx| dock.toggle_dock(placement, window, cx));
                }
                self.auto_collapsed[index] = false;
            }
        }
        self.compact_level = level;
    }
    fn save(&mut self, cx: &mut Context<Self>) {
        if !self.session_writable {
            return;
        }
        let writer = self.session_writer.clone();
        let generation = writer.request();
        let timer = cx
            .background_executor()
            .timer(std::time::Duration::from_millis(200));
        self.pending_save = Some(cx.spawn(async move |this, cx| {
            timer.await;
            let Ok(work) = this.update(cx, |this, cx| {
                let state = this.dock.read(cx).dump(cx);
                cx.background_executor()
                    .spawn(async move { writer.write(generation, &state) })
            }) else {
                return;
            };
            if let Err(error) = work.await {
                let _ = this.update(cx, |this, cx| {
                    this.warn("layout-save", "Layout not saved", error.to_string());
                    cx.notify();
                });
            }
        }));
    }
}
impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.update_window_title(window, cx);
        let showing_welcome = panel_hub::hub(cx).read(cx).views.is_empty();
        if showing_welcome && !self.showing_welcome {
            window.focus(&self.welcome.focus_handle(cx), cx);
        }
        self.showing_welcome = showing_welcome;
        self.adapt_docks(window, cx);
        let menus: Vec<_> = kirin_application::commands::MENUS
            .iter()
            .map(|menu| self.command_menu(menu.title, menu.commands, cx))
            .collect();
        let signature: Vec<_> = menus
            .iter()
            .flat_map(|menu| menu.items.iter())
            .filter_map(|item| {
                if let OwnedMenuItem::Action { name, disabled, .. } = item {
                    Some((name.clone(), *disabled))
                } else {
                    None
                }
            })
            .collect();
        if signature != self.menu_signature {
            self.menu_signature = signature;
            gpui_kit::component::GlobalState::global_mut(cx).set_app_menus(menus);
            self.menu_bar.update(cx, |bar, cx| bar.reload(cx));
        }
        div()
            .track_focus(&self.focus)
            .key_context("Workspace")
            .relative()
            .on_modifiers_changed(|_, window, _| window.refresh())
            .on_action(
                cx.listener(|this, action: &commands::InvokeCommand, window, cx| {
                    this.execute_command(&action.id, window, cx)
                }),
            )
            .on_action(cx.listener(|_, _: &OpenPreferences, _, cx| preferences_ui::open(cx)))
            .on_action(cx.listener(|this, _: &QuitKirin, window, cx| {
                this.execute_command("kirin.quit", window, cx)
            }))
            .on_action(cx.listener(|this, _: &ImportBinary, window, cx| {
                this.execute_command("kirin.import", window, cx)
            }))
            .on_action(cx.listener(|this, _: &OpenProject, window, cx| {
                this.execute_command("kirin.open-project", window, cx)
            }))
            .on_action(
                cx.listener(|this, action: &welcome_panel::OpenRecent, window, cx| {
                    this.open_project(action.path.clone(), window, cx);
                }),
            )
            .on_action(cx.listener(|this, _: &welcome_panel::ClearRecent, _, cx| {
                this.recent.clear();
                this.persist_recent(cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &CancelAnalysis, window, cx| {
                this.execute_command("kirin.cancel-analysis", window, cx)
            }))
            .on_action(cx.listener(|this, _: &RunCommand, window, cx| {
                this.execute_command("kirin.commands", window, cx)
            }))
            .on_action(cx.listener(|this, _: &FindProgram, window, cx| {
                this.execute_command("kirin.find", window, cx)
            }))
            .size_full()
            .flex()
            .flex_col()
            .bg(cx.theme().background)
            .rounded_tl(gpui_kit::component::window_corner_radii(window, cx).top_left)
            .rounded_tr(gpui_kit::component::window_corner_radii(window, cx).top_right)
            .rounded_bl(gpui_kit::component::window_corner_radii(window, cx).bottom_left)
            .rounded_br(gpui_kit::component::window_corner_radii(window, cx).bottom_right)
            .text_color(cx.theme().foreground)
            .child(
                TitleBar::new().child(
                    div()
                        .flex()
                        .items_center()
                        .gap_4()
                        .w_full()
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_size(px(11.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(cx.theme().muted_foreground.opacity(0.9))
                                .flex()
                                .gap(px(1.))
                                .children(
                                    ["K", "I", "R", "I", "N"]
                                        .into_iter()
                                        .map(|letter| div().child(letter)),
                                ),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .h_full()
                                .child(menubar_style::render(self.menu_bar.clone())),
                        ),
                ),
            )
            .child(self.banners(cx))
            .child(div().flex_1().min_h_0().child(
                if panel_hub::hub(cx).read(cx).views.is_empty() {
                    self.welcome.clone().into_any_element()
                } else {
                    self.dock.clone().into_any_element()
                },
            ))
            .child(
                StatusBar::new()
                    .rounded_bl(gpui_kit::component::window_corner_radii(window, cx).bottom_left)
                    .rounded_br(gpui_kit::component::window_corner_radii(window, cx).bottom_right)
                    .px_0()
                    .py_0()
                    .h(px(28.))
                    .child({
                        let wide = window.viewport_size().width >= px(900.);
                        let shown = {
                            let hub = panel_hub::hub(cx).read(cx);
                            hub.sources
                                .last_active
                                .get(&1)
                                .and_then(|id| hub.contexts.get(id))
                                .map(|context| {
                                    let address = match context.selection.byte_len() {
                                        Some(length) => format!(
                                            "@ 0x{:x}, {length} bytes selected",
                                            context.address()
                                        ),
                                        _ => format!("@ 0x{:x}", context.address()),
                                    };
                                    (
                                        context.program.image.clone(),
                                        context.program.name.clone(),
                                        context.program.architecture.clone(),
                                        address,
                                    )
                                })
                        };
                        let segments = shown.map(|(image, name, architecture, address)| {
                            (
                                self.program_segment(&image, name, window, cx),
                                architecture,
                                self.address_segment(address, wide, cx),
                            )
                        });
                        let hub = panel_hub::hub(cx);
                        let hub = hub.read(cx);
                        let context = hub
                            .sources
                            .last_active
                            .get(&1)
                            .and_then(|id| hub.contexts.get(id));
                        let mut activities: Vec<String> = hub.activity.values().cloned().collect();
                        if hub.classifications.values().any(|state| state.running) {
                            activities.push("Applying analysis changes…".into());
                        }
                        let activity = (!activities.is_empty()).then(|| activities.join(" · "));
                        let segment = |text: String| {
                            div()
                                .h_full()
                                .flex()
                                .items_center()
                                .px_3()
                                .border_r_1()
                                .border_color(cx.theme().status_bar_border)
                                .child(text)
                        };
                        div()
                            .flex()
                            .items_center()
                            .w_full()
                            .h(px(27.))
                            .min_w_0()
                            .when_some(segments, |bar, (program, architecture, address)| {
                                bar.child(program)
                                    .when(wide, |bar| {
                                        bar.child(segment(architecture).flex_shrink_0())
                                    })
                                    .child(address)
                            })
                            .child(div().flex_1().min_w_0())
                            .child(status_activity::render(
                                context
                                    .and_then(|context| hub.analysis.get(&context.program.image))
                                    .map(|state| state.analysis.clone()),
                                activity,
                                f32::from(window.viewport_size().width),
                                cx,
                            ))
                    }),
            )
            .child(self.render_palette(window, cx))
    }
}
fn reserve_panel_ids(value: &serde_json::Value) -> Result<(), &'static str> {
    fn visit(
        value: &serde_json::Value,
        ids: &mut std::collections::BTreeSet<u64>,
    ) -> Result<(), &'static str> {
        match value {
            serde_json::Value::Object(object) => {
                if object
                    .get("panel_name")
                    .and_then(|v| v.as_str())
                    .is_some_and(|name| name.starts_with("kirin."))
                    && let Some(saved) = value
                        .get("info")
                        .and_then(|v| v.get("panel"))
                        .and_then(|v| v.get("id"))
                {
                    let id = saved
                        .as_u64()
                        .filter(|id| *id != 0)
                        .ok_or("Invalid panel identity")?;
                    if !ids.insert(id) {
                        return Err("Duplicate panel identities");
                    }
                }
                for child in object.values() {
                    visit(child, ids)?;
                }
            }
            serde_json::Value::Array(array) => {
                for child in array {
                    visit(child, ids)?;
                }
            }
            _ => {}
        }
        Ok(())
    }
    let mut ids = std::collections::BTreeSet::new();
    visit(value, &mut ids)?;
    for id in ids {
        kirin_application::identity::reserve(id);
    }
    Ok(())
}
fn session_path() -> PathBuf {
    let base = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/state")))
        .unwrap_or_else(std::env::temp_dir);
    base.join("kirin/workspace.json")
}

fn session_sources(value: &serde_json::Value) -> Vec<PathBuf> {
    fn collect(value: &serde_json::Value, paths: &mut Vec<PathBuf>) {
        if value["panel_name"] == "kirin.program"
            && let Some(source) = value["info"]["panel"]["project"].as_str()
            && !source.is_empty()
        {
            let path = PathBuf::from(source);
            if !paths.contains(&path) {
                paths.push(path);
            }
        }
        match value {
            serde_json::Value::Object(object) => {
                for value in object.values() {
                    collect(value, paths);
                }
            }
            serde_json::Value::Array(array) => {
                for value in array {
                    collect(value, paths);
                }
            }
            _ => {}
        }
    }
    let mut paths = Vec::new();
    collect(value, &mut paths);
    paths
}
fn main() {
    gpui_kit::application()
        .with_assets(assets::Assets)
        .run(|cx| {
            gpui_kit::init(cx);
            preferences_ui::init(cx);
            themes_ui::reload(cx);
            program_panel::init(cx);
            pseudocode_panel::init(cx);
            memory_ui::init(cx);
            types_ui::init(cx);
            reference_ui::init(cx);
            strings_ui::init(cx);
            about_ui::init(cx);
            dialog_window::init(cx);
            // Last: command shortcuts replace any earlier command bindings.
            keybindings::init(cx);
            panel_hub::init(cx);
            register_panel(cx, "kirin.welcome", |build, _, cx| {
                if let Some(panel) = layout::reuse_panel(build.state(), cx) {
                    return panel;
                }
                let id = match build.info() {
                    PanelInfo::Panel(value) => value["id"].as_u64(),
                    _ => None,
                };
                panel_handle(cx.new(|cx| welcome_panel::WelcomePanel::new(id, cx)))
            });
            register_panel(cx, "kirin.pseudocode", |build, window, cx| {
                if let Some(panel) = layout::reuse_panel(build.state(), cx) {
                    return panel;
                }
                let value = match build.info() {
                    PanelInfo::Panel(value) => value.clone(),
                    _ => serde_json::Value::Null,
                };
                panel_handle(
                    cx.new(|cx| pseudocode_panel::PseudocodePanel::restore(&value, window, cx)),
                )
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
                register_panel(cx, name, |build, _, cx| {
                    if let Some(panel) = layout::reuse_panel(build.state(), cx) {
                        return panel;
                    }
                    let value = match build.info() {
                        PanelInfo::Panel(value) => value.clone(),
                        _ => serde_json::Value::Null,
                    };
                    match program_panel::ProgramPanel::prepare_restore(&value, cx) {
                        Ok((view, notes, source)) => panel_handle(cx.new(|cx| {
                            program_panel::ProgramPanel::restore(&value, view, notes, source, cx)
                        })),
                        Err(error) => panel_handle(cx.new(|cx| {
                            let mut panel =
                                WorkingPanel::new("Program unavailable".into(), error, cx);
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
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                        None,
                        size(px(1200.), px(800.)),
                        cx,
                    ))),
                    window_min_size: Some(size(px(400.), px(320.))),
                    window_decorations: Some(WindowDecorations::Client),
                    window_background: WindowBackgroundAppearance::Transparent,
                    ..TitleBar::window_options()
                },
                cx,
                |window, cx| cx.new(|cx| Workspace::new(window, cx)),
            )
            .expect("Could not open Kirin window");
            cx.activate(true);
        });
}

/// A raw import's interpretation, before its path so long paths truncate
/// first: "Generic ARM/Thumb v7 little endian · Thumb at 0x8000000, /path".
fn raw_label(raw: &kirin_domain::raw_image::RawImage, source: &std::path::Path) -> String {
    let processor = kirin_domain::raw_image::target_index(&raw.target)
        .map(|i| kirin_domain::raw_image::TARGETS[i].0)
        .map_or(raw.target.as_str(), |label| {
            label.split_once(" — ").map_or(label, |(name, _)| name)
        });
    // ARM and Thumb share a processor entry; keep them apart.
    let mode = match raw.isa.as_deref() {
        Some("thumb") => " · Thumb",
        Some("arm") => " · ARM",
        _ => "",
    };
    format!(
        "{processor}{mode} at 0x{:x}, {}",
        raw.base,
        source.display()
    )
}

#[cfg(test)]
mod session_tests {
    #[test]
    fn recent_sources_only_come_from_program_panels_and_are_deduplicated() {
        let panel = serde_json::json!({"panel_name":"kirin.program","info":{"panel":{"project":"/binary/one"}}});
        let layout = serde_json::json!({"children":[panel.clone(), panel,
            {"panel_name":"kirin.companion","info":{"panel":{"project":"/ignore"}}},
            {"panel_name":"kirin.program","info":{"panel":{"project":null}}}]});
        assert_eq!(
            super::session_sources(&layout),
            [std::path::PathBuf::from("/binary/one")]
        );
    }

    #[test]
    fn duplicate_panel_identities_are_rejected_before_restore() {
        let panel = serde_json::json!({"panel_name":"kirin.program","info":{"panel":{"id":17}}});
        assert!(super::reserve_panel_ids(&serde_json::json!([panel.clone(), panel])).is_err());
        assert!(
            super::reserve_panel_ids(
                &serde_json::json!({"panel_name":"kirin.program","info":{"panel":{}}})
            )
            .is_ok()
        );
    }
}
