//! State of a window with a dock.
//!
//! Besides the dock, a window keeps its banners, any running import, and the layout from before the
//! last reset. The state lives under its own reactive owner (see [`Workspaces::own`]), so zgui can
//! rebuild the window's view without losing it.
//!
//! [`Workspaces::own`]: crate::workspace::workspaces::Workspaces::own

mod root;

pub use root::WorkspaceRootProps;

use std::path::PathBuf;

use crate::state::App;
use crate::state::hub::WindowKey;
use crate::widgets::alerts::Tone;
use kirin_app::analysis::open::OpenRequest;
use kirin_app::context::ProgramContext;
use kirin_app::navigation::PanelId;
use kirin_core::raw_image::RawImage;
use kirin_dock::Dock;
use zgui::prelude::*;

use crate::workspace::palette::Request;
use crate::workspace::prompt::Prompt;
use crate::workspace::session::Layout;

/// The state every Kirin window with a dock has, main or detached.
#[derive(Copy, Clone)]
pub struct Frame {
    /// The window's own key.
    pub own: WindowKey,
    /// Key of the main window this window belongs to. For a main window, this is its own key.
    pub main: WindowKey,
    pub dock: Dock,
    pub handle: StoredValue<Option<WindowHandle>, LocalStorage>,
    /// The command palette or finder open in this window.
    pub palette: RwSignal<Option<Request>, LocalStorage>,
    /// The decision this window is asking for, shown as a modal dialog over it.
    pub prompt: RwSignal<Option<Prompt>, LocalStorage>,
    /// The window's size in CSS pixels, as it last reported it.
    pub size: RwSignal<(f32, f32), LocalStorage>,
    /// If true, files are being dragged over the window.
    pub dragging: RwSignal<bool, LocalStorage>,
}

impl Frame {
    pub fn new(own: WindowKey, main: WindowKey, dock: Dock, size: (f32, f32)) -> Self {
        Self {
            own,
            main,
            dock,
            handle: StoredValue::new_local(None),
            palette: RwSignal::new_local(None),
            prompt: RwSignal::new_local(None),
            size: RwSignal::new_local(size),
            dragging: RwSignal::new_local(false),
        }
    }

    /// Returns the zgui window, once it is open.
    pub fn handle(self) -> Option<WindowHandle> {
        self.handle.try_get_value().flatten()
    }

    pub fn window_id(self) -> Option<WindowId> {
        self.handle().map(|h| h.id())
    }

    /// Shows a toast in this window.
    pub fn toast(self, tone: Tone, message: impl Into<String>) {
        App::get().toasts.show(self.window_id(), tone, message);
    }

    /// Returns true if this is a detached window.
    pub fn is_detached(self) -> bool {
        self.own != self.main
    }

    /// Returns true if a modal dialog is open over this window.
    ///
    /// That includes the window's questions, the palette, and dialogs such as the import wizards,
    /// Analysis options and recovery.
    pub fn asking(self) -> bool {
        self.prompt.with_untracked(Option::is_some)
            || self.palette.with_untracked(Option::is_some)
            || crate::widgets::dialogs::modal_open(self.window_id())
    }

    /// Asks for a decision over this window, replacing any question it was asking.
    pub fn ask(self, prompt: Prompt) {
        self.prompt.set(Some(prompt));
    }
}

/// A workspace problem shown as a strip until it is resolved or dismissed.
///
/// There is one banner per `key`, so a repeated failure replaces the last rather than stacking.
#[derive(Clone)]
pub struct Banner {
    pub key: &'static str,
    pub tone: Tone,
    pub title: Option<String>,
    pub message: String,
    /// An import that can be tried again from the banner.
    pub retry: Option<(PathBuf, Option<RawImage>)>,
}

/// The import or project open this window is running.
#[derive(Copy, Clone)]
pub struct Opening {
    /// The name shown as "Importing {name}…", while one runs.
    pub name: RwSignal<Option<String>, LocalStorage>,
    pub request: StoredValue<Option<OpenRequest>, LocalStorage>,
    /// Incremented by every new import or cancel. Results from an older import are dropped.
    pub generation: StoredValue<u64, LocalStorage>,
    /// The project that the running import adds to. `None` creates a new project.
    pub into: StoredValue<Option<String>, LocalStorage>,
}

impl Opening {
    fn new() -> Self {
        Self {
            name: RwSignal::new_local(None),
            request: StoredValue::new_local(None),
            generation: StoredValue::new_local(0),
            into: StoredValue::new_local(None),
        }
    }

    /// Starts a new import or open, cancelling the one running: answers its request and
    /// generation.
    pub fn begin(self, name: String) -> (OpenRequest, u64) {
        self.cancel_request();
        let request = OpenRequest::default();
        self.request.set_value(Some(request.clone()));
        let generation = self.generation.get_value() + 1;
        self.generation.set_value(generation);
        self.name.set(Some(name));
        (request, generation)
    }

    /// Returns true if `generation` is still the current one, and finishes the banner if so.
    pub fn finish(self, generation: u64) -> bool {
        if self.generation.try_get_value() != Some(generation) {
            return false;
        }
        self.request.set_value(None);
        self.name.set(None);
        true
    }

    /// Cancels what is running. Answers whether anything was.
    pub fn cancel(self) -> bool {
        let running = self.cancel_request();
        if running {
            self.generation.update_value(|g| *g += 1);
            self.name.set(None);
        }
        running
    }

    fn cancel_request(self) -> bool {
        match self.request.try_update_value(Option::take).flatten() {
            Some(request) => {
                request.cancel();
                true
            }
            None => false,
        }
    }

    /// Returns true if an import or open is running.
    pub fn running(self) -> bool {
        self.name.with(Option::is_some)
    }
}

/// A main window.
///
/// Its getters are tracked, so the window's chrome updates as views and projects change.
#[derive(Copy, Clone)]
pub struct Workspace {
    pub key: WindowKey,
    pub frame: Frame,
    pub banners: RwSignal<Vec<Banner>, LocalStorage>,
    pub opening: Opening,
    /// The layout before the last Reset layout, for Restore previous layout.
    pub previous: RwSignal<Option<Layout>, LocalStorage>,
    /// If true, the Move panel dialog is open.
    pub moving: RwSignal<bool, LocalStorage>,
}

impl Workspace {
    pub fn new(key: WindowKey, dock: Dock, size: (f32, f32)) -> Self {
        Self {
            key,
            frame: Frame::new(key, key, dock, size),
            banners: RwSignal::new_local(Vec::new()),
            opening: Opening::new(),
            previous: RwSignal::new_local(None),
            moving: RwSignal::new_local(false),
        }
    }

    pub fn dock(self) -> Dock {
        self.frame.dock
    }

    /// Shows a banner, replacing the one with the same key. Errors and warnings are logged.
    pub fn show_banner(self, banner: Banner) {
        let title = banner.title.as_deref().unwrap_or_default();
        match banner.tone {
            Tone::Error => log::error!(target: "kirin::ui", "{title}: {}", banner.message),
            Tone::Warning => log::warn!(target: "kirin::ui", "{title}: {}", banner.message),
            _ => {}
        }
        self.banners.update(|b| {
            b.retain(|shown| shown.key != banner.key);
            b.push(banner);
        });
    }

    pub fn warn(self, key: &'static str, title: &str, message: String) {
        self.show_banner(Banner {
            key,
            tone: Tone::Warning,
            title: Some(title.into()),
            message,
            retry: None,
        });
    }

    pub fn dismiss_banner(self, key: &str) {
        if self
            .banners
            .with_untracked(|b| b.iter().any(|s| s.key == key))
        {
            self.banners.update(|b| b.retain(|s| s.key != key));
        }
    }

    /// Returns this window's active program view.
    pub fn active_view(self) -> Option<PanelId> {
        let app = App::get();
        app.hub.sources.with(|s| {
            s.last_active
                .get(&self.key)
                .copied()
                .filter(|id| s.programs.get(id) == Some(&self.key))
        })
    }

    /// Returns the context of this window's active program view.
    pub fn active_context(self) -> Option<ProgramContext> {
        let id = self.active_view()?;
        App::get().hub.contexts.with(|c| c.get(&id).cloned())
    }

    /// Returns the image of this window's active program.
    pub fn active_image(self) -> Option<String> {
        let id = self.active_view()?;
        App::get()
            .hub
            .contexts
            .with(|c| c.get(&id).map(|c| c.program.image.clone()))
    }

    /// Returns the program views in this window and its detached windows.
    pub fn views(self) -> Vec<PanelId> {
        let app = App::get();
        let registered: Vec<PanelId> = app.hub.sources.with(|s| {
            s.programs
                .iter()
                .filter(|(_, w)| **w == self.key)
                .map(|(id, _)| *id)
                .collect()
        });
        registered
            .into_iter()
            .filter(|id| app.panels.kind(*id).is_some())
            .collect()
    }

    /// Returns true if this window shows any program view.
    pub fn has_views(self) -> bool {
        // Membership in the panel store is tracked through `of_kind`.
        let _ = App::get()
            .panels
            .of_kind(crate::workspace::panel_kinds::PROGRAM);
        !self.views().is_empty()
    }

    /// Returns the first image of this window's project.
    pub fn project(self) -> Option<String> {
        App::get()
            .hub
            .projects
            .with(|p| p.of_window(self.key).map(|(image, _)| image.clone()))
    }

    /// Returns true if this window has a project or is busy making one.
    ///
    /// Another project goes to a new window while this one is occupied.
    pub fn occupied(self) -> bool {
        self.opening.running() || self.project().is_some() || self.has_views()
    }

    /// Returns the command invocation for this window.
    ///
    /// The command is asked in `here`, or in the window itself when `here` is `None`.
    pub fn invocation(self, here: Option<WindowHandle>) -> crate::state::commands::Invocation {
        crate::state::commands::Invocation {
            window: self.key,
            here: here.or_else(|| self.frame.handle()),
        }
    }
}
