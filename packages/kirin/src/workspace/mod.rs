//! Owns a main window: its dock, title bar, menus, banners, and the import that fills it.
//!
//! The child modules hold the rest of `Workspace`: commands, layout, tabs, detached
//! windows, and the project and import flows.

pub(crate) mod commands;
pub(crate) mod detached;
pub(crate) mod dock_skin;
pub(crate) mod layout;
pub(crate) mod menus;
pub(crate) mod project_files;
pub(crate) mod tabs;
pub(crate) mod workspaces;

mod archive_import;
mod file_drop;
mod import_target;
mod menubar_style;
mod panel_movement;
mod raw_import;
mod signature_export;
mod status_activity;
mod status_segments;
mod tab_search;

use crate::{
    command_actions, panel_hub,
    panels::{
        companion::{Companion, CompanionPanel},
        decompiler, program, welcome,
    },
    project::{analysis, knowledge},
    themes,
    widgets::alerts,
};
use gpui_kit::component::{
    ActiveTheme, Disableable, Sizable, TitleBar,
    button::{Button, ButtonVariants},
    dock::{
        DockArea, DockAreaState, DockEvent, DockLayout, DockPlacement, DockSkin, PanelInfo,
        PanelState, panel_handle,
    },
    menu::AppMenuBar,
    status_bar::StatusBar,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use kirin_app::analysis::open::{OpenRequest, PreparedProgram};
use std::{path::PathBuf, rc::Rc};

/// Workspace problem shown as a strip until it is resolved or dismissed.
///
/// There is at most one banner per `key`, so a repeated failure replaces the earlier banner
/// instead of stacking.
struct Banner {
    key: &'static str,
    tone: alerts::Tone,
    title: Option<String>,
    message: String,

    /// Import that can be retried from the banner.
    retry: Option<(PathBuf, Option<kirin_core::raw_image::RawImage>)>,
}

pub(crate) struct Workspace {
    /// Window title last set, naming the project of the active program.
    window_title: String,
    menu_bar: Entity<AppMenuBar>,

    /// Records whether the menus fit in the title bar, see `menubar_style`.
    menu_fit: Rc<menubar_style::Fit>,
    menu_signature: Vec<(String, bool, bool)>,
    focus: FocusHandle,
    palette: Option<commands::Palette>,

    /// Commands run from the palette this session, most recent first.
    recent_commands: Vec<String>,
    registry: kirin_app::commands::Registry,
    dock: Entity<DockArea>,
    welcome: Entity<welcome::WelcomePanel>,
    showing_welcome: bool,

    /// Id of this window, under which its program views are registered.
    window_id: u64,

    /// If true, the window is fullscreen, which the View menu shows as a check.
    ///
    /// Updated on render, because entering or leaving fullscreen resizes the window.
    fullscreen: bool,
    handle: AnyWindowHandle,

    /// Window size in pixels as last rendered, saved with the session.
    window_size: (f32, f32),

    /// Project that the import in progress adds to, or `None` to create a new project.
    import_into: Option<String>,
    _skin: Rc<DockSkin>,
    previous: Option<DockAreaState>,
    compact_level: u8,
    auto_collapsed: [bool; 2],
    banners: Vec<Banner>,
    pending: Option<OpenRequest>,
    opening_name: Option<String>,
    generation: u64,
}
impl Workspace {
    fn new(
        window: &mut Window,
        layout: Option<DockAreaState>,
        first: bool,
        cx: &mut Context<Self>,
    ) -> Self {
        themes::apply(Some(window), cx);
        cx.observe_window_appearance(window, |_, window, cx| {
            themes::apply(Some(window), cx);
            cx.notify();
        })
        .detach();

        // The menus of the active window go to the macOS menubar, see `menus::publish`.
        if menus::NATIVE {
            cx.observe_window_activation(window, |_, _, cx| cx.notify())
                .detach();
        }
        let (dock, skin) = dock_skin::dock_area(window, cx);
        let recent = workspaces::recent(cx);
        let welcome = cx.new(|cx| {
            let mut welcome = welcome::WelcomePanel::new(None, cx);
            let files = recent.read(cx).files.clone();
            welcome.set_recent(&files, cx);
            welcome
        });
        cx.observe(&recent, |this, recent, cx| {
            let files = recent.read(cx).files.clone();
            this.welcome
                .update(cx, |welcome, cx| welcome.set_recent(&files, cx));
        })
        .detach();
        let menu_bar = AppMenuBar::new(cx);

        // A menu looks up item keys along the dispatch paths of the previous frame. The key
        // context hints (`keybindings::MENU_CONTEXT`) sit on the menu itself, which exists only
        // after it has been drawn. When the bar opens or switches a menu, this redraws once
        // more after the frame that first shows it, because callbacks for the next frame run
        // before that frame. Without this, the keys appear only after a hover.
        cx.observe_in(&menu_bar, window, |_, _, window, _| {
            window.on_next_frame(|window, _| {
                window.on_next_frame(|window, _| window.refresh());
            });
        })
        .detach();
        let bounds = window.bounds().size;
        let mut this = Self {
            menu_bar,
            menu_fit: Rc::default(),
            menu_signature: Vec::new(),
            focus: cx.focus_handle(),
            palette: None,
            recent_commands: Vec::new(),
            registry: kirin_app::commands::builtins(),
            dock,
            welcome,
            showing_welcome: false,
            window_id: workspaces::id(window),
            fullscreen: false,
            handle: window.window_handle(),
            window_size: (f32::from(bounds.width), f32::from(bounds.height)),
            import_into: None,
            _skin: skin,
            previous: None,
            compact_level: 255,
            auto_collapsed: [false; 2],
            banners: Vec::new(),
            pending: None,
            opening_name: None,
            generation: 0,
            window_title: String::new(),
        };
        workspaces::register(window, cx.entity().downgrade(), cx);
        cx.observe(&panel_hub::hub(cx), |this, _, cx| {
            this.save(cx);
            cx.notify();
        })
        .detach();
        cx.subscribe_in(
            &panel_hub::hub(cx),
            window,
            |this, hub, event: &panel_hub::RevealProgram, window, cx| {
                // Only the window that holds the view reveals it.
                if hub.read(cx).sources.programs.get(&event.source) != Some(&this.window_id) {
                    return;
                }
                let view = hub
                    .read(cx)
                    .views
                    .get(&event.source)
                    .and_then(|view| view.upgrade());
                if let Some(view) = view {
                    let address = event.address;
                    this.show_view(view, move |view, cx| view.navigate(address, cx), window, cx);
                }
            },
        )
        .detach();
        let mut layout_restored = false;

        match layout {
            Some(state) if state.version == Some(1) => {
                match this
                    .dock
                    .update(cx, |dock, cx| dock.load(state, window, cx))
                {
                    Ok(()) => layout_restored = true,
                    Err(error) => this.warn(
                        "layout",
                        "Layout not restored",
                        format!("{error}. The default layout is shown."),
                    ),
                }
            }
            Some(_) => this.warn(
                "layout",
                "Layout not restored",
                "The saved layout is damaged. The default layout is shown.".into(),
            ),
            None => {}
        }
        if !layout_restored {
            this.default_layout(window, cx);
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
            |this, _, event: &project_files::ViewsClosed, window, cx| {
                if event.window == this.window_id {
                    this.views_closed(event, window, cx)
                }
            },
        )
        .detach();
        let workspace = cx.entity().downgrade();

        // Closing the window closes its project, and closing the last window quits.
        window.on_window_should_close(cx, move |window, cx| {
            if panel_hub::allow_discarding_views(window, cx) {
                let _ = workspace.update(cx, |this, cx| this.close_window(window, cx));
            }
            false
        });

        if first
            && let Some(path) = std::env::args_os()
                .skip(1)
                .find(|arg| !arg.to_string_lossy().starts_with('-'))
        {
            // Deferred because a dialog cannot open while the window is built. If a project
            // was restored in this window, the import asks where it should go.
            let raw = std::env::args().any(|arg| arg == "--import-raw");
            cx.defer_in(window, move |this, window, cx| {
                this.begin_import(PathBuf::from(path), raw, window, cx)
            });
        }
        cx.on_release(|this, cx| {
            if let Some(request) = &this.pending {
                request.cancel();
            }
            workspaces::unregister(this.handle, cx);
        })
        .detach();
        window.focus(&this.focus, cx);
        this
    }

    fn choose_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
                        this.begin_import(path, false, window, cx);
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

    fn cancel_analysis(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if self.pending.is_none() {
            // Without a pending import, cancels the analysis of the current program.
            if let Some(image) = self.active_image(cx) {
                analysis::cancel(&image, cx);
            }
            return;
        }
        if let Some(request) = self.pending.take() {
            request.cancel();
        }
        self.generation += 1;
        self.opening_name = None;
        cx.notify();
    }

    /// Returns the image of the active program view in this window.
    fn active_image(&self, cx: &App) -> Option<String> {
        let hub = panel_hub::hub(cx).read(cx);
        hub.sources
            .last_active
            .get(&self.window_id)
            .and_then(|id| hub.contexts.get(id))
            .map(|context| context.program.image.clone())
    }

    fn open_path(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.open_with_raw(path, None, window, cx);
    }

    fn open_with_raw(
        &mut self,
        path: PathBuf,
        raw: Option<kirin_core::raw_image::RawImage>,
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
            /// The file has no header to load from, so the user picks how to read the bytes.
            Raw,
            /// The file is a static library, so the user picks which members to import.
            Archive(Vec<kirin_app::analysis::open::Member>),
        }
        let work = cx.background_executor().spawn(async move {
            match raw {
                Some(mut raw) => {
                    raw.source_identity = kirin_app::analysis::open::source_identity(&path)?;

                    // Analysis starts once the view is open, see `project::analysis`.
                    let prepared = request.run_raw(&path, &raw, None)?.prepare()?;
                    Ok(Imported::Program(Box::new(prepared)))
                }
                None if kirin_app::analysis::open::needs_raw_import(&path)? => Ok(Imported::Raw),
                None if kirin_app::analysis::open::is_archive(&path) => {
                    Ok(Imported::Archive(request.members(&path)?))
                }

                // Analysis starts once the view is open, see `project::analysis`.
                None => Ok(Imported::Program(Box::new(
                    request.open(&path, None)?.prepare()?,
                ))),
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
                    Ok(Imported::Program(opened)) => this.finish_import(*opened, window, cx),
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
        let panel = cx.new(|cx| {
            let mut panel = program::ProgramPanel::from_view(opened.view, opened.notes, cx);
            panel.set_source(opened.source);
            panel
        });
        let replace_empty = !self.has_views(cx);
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
        let program = panel_handle(cx.new(|cx| welcome::WelcomePanel::new(None, cx)));
        let context = cx.new(|cx| CompanionPanel::new(Companion::Context, window, cx));
        let decompiler = cx.new(|cx| {
            decompiler::DecompilerPanel::new(
                kirin_app::navigation::Binding::FollowActive,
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

    fn show_banner(&mut self, banner: Banner) {
        let title = banner.title.as_deref().unwrap_or_default();

        match banner.tone {
            alerts::Tone::Error => log::error!(target: "kirin::ui", "{title}: {}", banner.message),
            alerts::Tone::Warning => log::warn!(target: "kirin::ui", "{title}: {}", banner.message),
            _ => {}
        }
        self.banners.retain(|shown| shown.key != banner.key);
        self.banners.push(banner);
    }

    fn dismiss_banner(&mut self, key: &str) {
        self.banners.retain(|shown| shown.key != key);
    }
    pub(crate) fn warn(&mut self, key: &'static str, title: &str, message: String) {
        self.show_banner(Banner {
            key,
            tone: alerts::Tone::Warning,
            title: Some(title.into()),
            message,
            retry: None,
        });
    }

    /// Renders import progress and workspace problems as alert strips.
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
        workspaces::save_session(cx);
    }
}
impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.update_window_title(window, cx);
        let size = window.bounds().size;
        self.window_size = (f32::from(size.width), f32::from(size.height));
        let showing_welcome = !self.has_views(cx);

        if showing_welcome && !self.showing_welcome {
            window.focus(&self.welcome.focus_handle(cx), cx);
        }
        self.showing_welcome = showing_welcome;
        self.adapt_docks(window, cx);
        self.fullscreen = window.is_fullscreen();
        let menus = self.menus(cx);
        let signature = menus::signature(&menus);
        menus::publish(&menus, &signature, window, cx);

        if !menus::NATIVE && signature != self.menu_signature {
            self.menu_signature = signature;
            gpui_kit::component::GlobalState::global_mut(cx).set_app_menus(menus.clone());
            self.menu_bar.update(cx, |bar, cx| bar.reload(cx));
        }
        let menu_collapsed = !menus::NATIVE && self.menu_fit.collapsed();
        let listens = self.listens(cx);
        let workspace = cx.entity().downgrade();
        let run: command_actions::Run = Rc::new(move |id, window, cx| {
            let _ = workspace.update(cx, |this, cx| this.execute_command(id, window, cx));
        });
        detached::drag_out(div())
            .track_focus(&self.focus)
            .key_context("Workspace")
            .relative()
            .group(file_drop::GROUP)
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                this.drop_files(paths, window, cx)
            }))
            .on_modifiers_changed(|_, window, _| window.refresh())
            .map(|root| command_actions::listen(root, listens, run))
            .on_action(
                cx.listener(|this, action: &welcome::OpenRecent, window, cx| {
                    this.open_project(action.path.clone(), window, cx);
                }),
            )
            .on_action(cx.listener(|_, _: &welcome::ClearRecent, _, cx| {
                workspaces::update_recent(cx, |recent| recent.clear());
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
                TitleBar::new()
                    // The close button asks about unsaved changes like any other close.
                    .on_close_window(cx.listener(|this, _, window, cx| {
                        if panel_hub::allow_discarding_views(window, cx) {
                            this.close_window(window, cx);
                        }
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_4()
                            .w_full()
                            // GPUI Kit pads the content of a fullscreen title bar by 0.75rem
                            // for the hidden macOS window buttons. Other platforms need no
                            // such space, so the margin cancels the padding.
                            .when(
                                window.is_fullscreen() && !cfg!(target_os = "macos"),
                                |bar| bar.ml(-(window.rem_size() * 0.75)),
                            )
                            // When the menus do not fit, a single button holding them comes
                            // first, see `menubar_style::overflow`.
                            .when(menu_collapsed, |bar| {
                                bar.child(menubar_style::overflow(&menus))
                            })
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
                            // macOS draws the menubar itself, see `menus`. The menubar
                            // has no minimum width, because the GPUI Kit `TitleBar` never
                            // shrinks below its content. A wide menubar would push the
                            // window buttons out of the window instead of collapsing.
                            .when(!menus::NATIVE, |bar| {
                                bar.child(div().flex_1().w_0().min_w_0().h_full().child(
                                    menubar_style::render(
                                        self.menu_bar.clone(),
                                        &menus,
                                        &self.menu_fit,
                                        menu_collapsed,
                                    ),
                                ))
                            }),
                    ),
            )
            .child(self.banners(cx))
            .child(div().flex_1().min_h_0().child(if showing_welcome {
                self.welcome.clone().into_any_element()
            } else {
                self.dock.clone().into_any_element()
            }))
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
                                .get(&self.window_id)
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
                            .get(&self.window_id)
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
                                    // An unanalyzed program says so in its view, not here.
                                    .filter(|context| context.program.analysis.is_some())
                                    .and_then(|context| hub.analysis.get(&context.program.image))
                                    .map(|state| state.analysis.clone()),
                                activity,
                                f32::from(window.viewport_size().width),
                                cx,
                            ))
                    }),
            )
            .child(self.render_palette(window, cx))
            .child(file_drop::overlay(cx))
            .children(crate::widgets::form_popover::layer(window, cx))
    }
}
