//! State of the windows that have a dock.
//!
//! Besides the dock, a main window keeps its banners, any running import, and its layout from
//! before the last reset. That state belongs to the reactive owner of the window (see
//! [`Workspaces::own`]) so that zgui can rebuild the view of the window without losing it.
//!
//! [`Workspaces::own`]: crate::workspace::dock::workspaces::Workspaces::own

mod root;

pub use root::WorkspaceRootProps;

use std::path::PathBuf;

use crate::state::App;
use crate::state::hub::WindowKey;
use crate::widgets::notifications::Tone;
use kirin_app::analysis::open::OpenRequest;
use kirin_app::context::ProgramContext;
use kirin_app::navigation::PanelId;
use kirin_core::raw_image::RawImage;
use zdock::Dock;
use zgui::prelude::*;

use crate::widgets::dialogs::{Modal, Prompt, modal_open, show_prompt};
use crate::workspace::palette::Request;
use crate::workspace::session::Layout;

/// State shared by every window with a dock, main or detached.
#[derive(Copy, Clone)]
pub struct Frame {
    /// Key of the window itself.
    pub own: WindowKey,
    /// Key of the main window this window belongs to. For a main window, this is its own key.
    pub main: WindowKey,
    pub dock: Dock,
    /// zgui window. It is set once the window has opened.
    pub handle: StoredValue<Option<WindowHandle>, LocalStorage>,
    /// Command palette or finder open in this window.
    pub palette: RwSignal<Option<Request>, LocalStorage>,
    /// Active prompt modal shown over this window.
    prompt: StoredValue<Option<Modal>, LocalStorage>,
    /// Size of the window in CSS pixels as it last reported it.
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
            prompt: StoredValue::new_local(None),
            size: RwSignal::new_local(size),
            dragging: RwSignal::new_local(false),
        }
    }

    /// Returns the zgui window once it is open.
    pub fn handle(self) -> Option<WindowHandle> {
        self.handle.try_get_value().flatten()
    }

    pub fn window_id(self) -> Option<WindowId> {
        self.handle().map(|h| h.id())
    }

    /// Shows a toast in this window.
    pub fn toast(self, tone: Tone, message: impl Into<String>) {
        App::get()
            .notifications
            .show(self.window_id(), tone, message);
    }

    /// Returns `true` if this is a detached window.
    pub fn is_detached(self) -> bool {
        self.own != self.main
    }

    /// Returns `true` if the window waits for the user.
    ///
    /// That covers a prompt, the palette, and a modal dialog (e.g. the import wizards, Analysis
    /// options, or recovery).
    pub fn asking(self) -> bool {
        self.palette.with_untracked(Option::is_some) || modal_open(self.window_id())
    }

    /// Shows `prompt` over this window and replaces any prompt already shown.
    pub fn ask(self, prompt: Prompt) {
        if let Some(previous) = self.prompt.try_update_value(Option::take).flatten() {
            previous.close();
        }
        if let Some(modal) = show_prompt(self.window_id(), prompt) {
            self.prompt.set_value(Some(modal));
        }
    }
}

/// Workspace problem shown as a strip until it is resolved or dismissed.
///
/// There is one banner per `key`, so a repeated failure replaces the last banner instead of
/// stacking.
#[derive(Clone)]
pub struct Banner {
    pub key: &'static str,
    pub tone: Tone,
    pub title: Option<String>,
    pub message: String,
    /// Import that the user can try again from the banner.
    pub retry: Option<(PathBuf, Option<RawImage>)>,
}

/// Import or project open that this window runs.
#[derive(Copy, Clone)]
pub struct Opening {
    /// Name shown as "Importing {name}…" while an import runs.
    pub name: RwSignal<Option<String>, LocalStorage>,
    /// Request of the running import. Starting another import or cancelling ends the request.
    pub request: StoredValue<Option<OpenRequest>, LocalStorage>,
    /// Counter incremented by every new import or cancel. Results from an older import are dropped.
    pub generation: StoredValue<u64, LocalStorage>,
    /// Target project for the running import, or `None` for a new project.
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

    /// Starts a new import or open and cancels the one already running.
    ///
    /// Returns the request and generation of the new one.
    pub fn begin(self, name: String) -> (OpenRequest, u64) {
        self.cancel_request();
        let request = OpenRequest::default();
        self.request.set_value(Some(request.clone()));
        let generation = self.generation.get_value() + 1;
        self.generation.set_value(generation);
        self.name.set(Some(name));
        (request, generation)
    }

    /// Clears the running state and returns `true` if `generation` is still the current one.
    ///
    /// Returns `false` for the result of an import that was replaced or cancelled.
    pub fn finish(self, generation: u64) -> bool {
        if self.generation.try_get_value() != Some(generation) {
            return false;
        }
        self.request.set_value(None);
        self.name.set(None);
        true
    }

    /// Cancels the running import or open. Returns `true` if one was running.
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

    /// Returns `true` if an import or open is running.
    pub fn running(self) -> bool {
        self.name.with(Option::is_some)
    }
}

/// State of a main window.
///
/// Its getters are tracked, so the chrome of the window updates when views or projects change.
#[derive(Copy, Clone)]
pub struct Workspace {
    pub key: WindowKey,
    pub frame: Frame,
    pub banners: RwSignal<Vec<Banner>, LocalStorage>,
    pub opening: Opening,
    /// Layout before the last Reset layout. Restore previous layout applies it.
    pub previous: RwSignal<Option<Layout>, LocalStorage>,
    /// Project layout saved while no project is open, restored when the next program opens.
    pub project_layout: RwSignal<Option<Layout>, LocalStorage>,
    /// Welcome layout saved while a project is open, restored when the last program closes.
    pub welcome_layout: RwSignal<Option<Layout>, LocalStorage>,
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
            project_layout: RwSignal::new_local(None),
            welcome_layout: RwSignal::new_local(None),
            moving: RwSignal::new_local(false),
        }
    }

    pub fn dock(self) -> Dock {
        self.frame.dock
    }

    /// Shows a banner and replaces the banner with the same key. Errors and warnings are logged.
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

    /// Returns the active program view of this window.
    pub fn active_view(self) -> Option<PanelId> {
        let app = App::get();
        app.hub.sources.with(|s| {
            s.last_active
                .get(&self.key)
                .copied()
                .filter(|id| s.programs.get(id) == Some(&self.key))
        })
    }

    /// Returns the active program view of this window without tracking.
    pub fn active_view_untracked(self) -> Option<PanelId> {
        let app = App::get();
        app.hub.sources.with_untracked(|s| {
            s.last_active
                .get(&self.key)
                .copied()
                .filter(|id| s.programs.get(id) == Some(&self.key))
        })
    }

    /// Returns the context of the active program view of this window.
    pub fn active_context(self) -> Option<ProgramContext> {
        let id = self.active_view()?;
        App::get().hub.contexts.with(|c| c.get(&id).cloned())
    }

    /// Returns the context of the active program view of this window without tracking.
    pub fn active_context_untracked(self) -> Option<ProgramContext> {
        let id = self.active_view_untracked()?;
        App::get()
            .hub
            .contexts
            .with_untracked(|c| c.get(&id).cloned())
    }

    /// Returns the image of the active program of this window.
    pub fn active_image(self) -> Option<String> {
        let id = self.active_view()?;
        App::get().hub.image_of(id)
    }

    /// Returns the image of the active program of this window without tracking.
    pub fn active_image_untracked(self) -> Option<String> {
        let id = self.active_view_untracked()?;
        App::get().hub.image_of_untracked(id)
    }

    /// Returns the program views belonging to this workspace (across the main and detached windows).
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

    /// Returns `true` if this window shows any program view.
    pub fn has_views(self) -> bool {
        // The program panels are read with tracking so that a caller runs again when they change.
        let _ = App::get()
            .panels
            .of_kind(crate::workspace::dock::panel_kinds::PROGRAM);
        !self.views().is_empty()
    }

    /// Returns the first image of this window's project.
    pub fn project(self) -> Option<String> {
        App::get()
            .hub
            .projects
            .with(|p| p.of_window(self.key).map(|(image, _)| image.clone()))
    }

    /// Returns `true` if this window has a project or is busy creating one.
    ///
    /// A project that is opened while this window is occupied goes to a new window.
    pub fn occupied(self) -> bool {
        self.opening.running() || self.project().is_some() || self.has_views()
    }

    /// Returns the invocation of a command for this window.
    ///
    /// The command runs from `here` if it is given, and otherwise from the window itself.
    pub fn invocation(self, here: Option<WindowHandle>) -> crate::state::commands::Invocation {
        self.invocation_with(
            here,
            None,
            kirin_app::extensions::InvocationSource::MainMenu,
        )
    }

    /// Returns the invocation of a command for this window with an explicit subject and source.
    pub fn invocation_with(
        self,
        here: Option<WindowHandle>,
        subject: Option<kirin_app::extensions::Subject>,
        source: kirin_app::extensions::InvocationSource,
    ) -> crate::state::commands::Invocation {
        crate::state::commands::Invocation {
            window: self.key,
            here: here.or_else(|| self.frame.handle()),
            subject,
            source,
        }
    }
}
