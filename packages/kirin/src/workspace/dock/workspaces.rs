//! Main and detached windows that Kirin has open.
//!
//! Each main window opens at most one project, as a VS Code window opens one folder. Detached
//! windows belong to a main window. All windows use the same session and recent files list.

use std::collections::HashMap;
use std::future::Future;
use std::rc::Rc;

use crate::state::hub::WindowKey;
use zdock::PanelId;
use zgui::prelude::*;
use zgui::reactive::{Mounted, Scope};

use crate::workspace::dock::detached::Detached;
use crate::workspace::frame::{Frame, Workspace};
use crate::workspace::session::recent::Recent;
use crate::workspace::session::Saver;

/// Last pointer position that a window received, with the time when it arrived.
#[derive(Copy, Clone, Debug)]
pub struct Pointer {
    /// Key of the window that received the pointer.
    pub window: WindowKey,
    /// Horizontal position within the window in CSS pixels.
    pub x: f32,
    /// Vertical position within the window in CSS pixels.
    pub y: f32,
    /// Time when the window received the pointer.
    pub at: std::time::Instant,
}

/// Registry of the application's windows, provided once above every window.
///
/// Getter methods read their signals without tracking them, unless their documentation says
/// otherwise.
#[derive(Copy, Clone)]
pub struct Workspaces {
    /// Main windows in the order they were opened.
    pub main: RwSignal<Vec<Workspace>, LocalStorage>,
    /// Detached windows in the order they were opened.
    pub detached: RwSignal<Vec<Detached>, LocalStorage>,
    /// Main window that was focused last. Focusing a detached window counts as focusing its main
    /// window.
    pub focused: RwSignal<Option<WindowKey>, LocalStorage>,
    /// Writer of the session file, which contains the layout of every window.
    pub session: Saver,
    /// Number of calls to [`Workspaces::touch`]. The session snapshot tracks this count, so each
    /// touch saves the session again.
    touched: RwSignal<u64, LocalStorage>,
    /// Recently opened projects. Every window uses this list.
    pub recent: Recent,
    /// Last pointer position that a window received, in its CSS pixels, with the time when it
    /// arrived.
    ///
    /// When a tab is released outside its window, it lands in the window of the same main window
    /// that receives the pointer next. See `dropped_outside` in `detached.rs`.
    pub pointer: RwSignal<Option<Pointer>, LocalStorage>,
    /// Key that [`Workspaces::mint`] returns next.
    next: StoredValue<WindowKey, LocalStorage>,
    /// Parent owner used by [`Workspaces::mount`] to create child owners.
    scope: StoredValue<Rc<Scope>, LocalStorage>,
    /// Reactive owners for each window's state, keyed by window.
    owners: StoredValue<HashMap<WindowKey, Mounted>, LocalStorage>,
}

impl Workspaces {
    /// Creates the registry and provides it to everything below the current scope.
    pub fn provide() -> Self {
        let this = Self {
            main: RwSignal::new_local(Vec::new()),
            detached: RwSignal::new_local(Vec::new()),
            focused: RwSignal::new_local(None),
            session: Saver::new(),
            touched: RwSignal::new_local(0),
            recent: Recent::load(),
            pointer: RwSignal::new_local(None),
            next: StoredValue::new_local(1),
            scope: StoredValue::new_local(Rc::new(Scope::new())),
            owners: StoredValue::new_local(HashMap::new()),
        };
        provide_context(this);
        this
    }

    /// Returns the registry that [`Workspaces::provide`] provided above the current scope.
    ///
    /// # Panics
    ///
    /// Panics if no scope above the current one provides a registry.
    pub fn get() -> Self {
        expect_context::<Self>()
    }

    /// Records the pointer at `(x, y)` in CSS pixels that window `own` received.
    pub fn heard_pointer(self, own: WindowKey, x: f32, y: f32) {
        self.pointer.set(Some(Pointer {
            window: own,
            x,
            y,
            at: std::time::Instant::now(),
        }));
    }

    /// Runs the session snapshot again, which saves the session again if its contents changed.
    ///
    /// Call this for a session change that no tracked signal reports (a project being saved, for
    /// example).
    pub fn touch(self) {
        self.touched.update(|t| *t += 1);
    }

    /// Subscribes the current reactive scope to [`Workspaces::touch`].
    pub fn track(self) {
        self.touched.track();
    }

    /// Returns a key that no earlier call returned.
    pub fn mint(self) -> WindowKey {
        let key = self.next.get_value();
        self.next.set_value(key + 1);
        key
    }

    /// Returns a new owner above every window. The caller decides when to unmount it.
    ///
    /// Use an owner for reactive state that must outlive the window where it was created (e.g.
    /// a watch that reports when that window closes).
    pub fn mount(self) -> Mounted {
        self.scope.with_value(|s| s.mount())
    }

    /// Runs `build` under an owner that [`Workspaces::dispose`] unmounts for `key`.
    ///
    /// zgui may drop the view of the window and build it again, so the state is kept until the
    /// window is disposed.
    pub fn own<T>(self, key: WindowKey, build: impl FnOnce() -> T) -> T {
        let mounted = self.mount();
        let value = mounted.with(build);
        self.owners.update_value(|o| {
            o.insert(key, mounted);
        });
        value
    }

    /// Runs `future` on the UI thread until it finishes or window `key` is disposed.
    ///
    /// Use this for work that a button or dialog starts, because that control can unmount while the
    /// work runs. If the window is already disposed, the future is dropped without running.
    pub fn spawn(self, key: WindowKey, future: impl Future<Output = ()> + 'static) {
        self.owners.with_value(|o| {
            if let Some(mounted) = o.get(&key) {
                mounted.with(|| spawn_local(future));
            }
        });
    }

    /// Closes `handle` and disposes of everything that window `key` owned once the window is gone.
    ///
    /// The view of the window still reads that state until it unmounts. zgui drops the view before
    /// it reports why the window closed, so disposal can start once that report arrives.
    pub fn close_and_dispose(self, key: WindowKey, handle: Option<WindowHandle>) {
        let handle = handle.inspect(WindowHandle::close);
        crate::state::tasks::run(async move {
            if let Some(handle) = handle {
                // The reason is read under an owner above the windows, because the scope of the
                // closing window ends before zgui reports the reason.
                let owner = self.mount();
                let reason = owner.with(|| handle.close_reason());
                crate::state::tasks::until(move || reason.with(Option::is_some)).await;
                owner.unmount();
            }
            let _zone = zgui::reactive::enter_non_reactive_zone();
            self.dispose(key);
        });
    }

    /// Unmounts everything that window `key` owned.
    ///
    /// Does nothing if the window has no owner left.
    pub fn dispose(self, key: WindowKey) {
        crate::extensions::on_workspace_closed(key);
        if let Some(mounted) = self.owners.try_update_value(|o| o.remove(&key)).flatten() {
            mounted.unmount();
        }
    }

    /// Returns main window `key`. This read is tracked.
    pub fn workspace(self, key: WindowKey) -> Option<Workspace> {
        self.main.with(|m| m.iter().find(|w| w.key == key).copied())
    }

    /// Returns main window `key` without tracking.
    pub fn workspace_untracked(self, key: WindowKey) -> Option<Workspace> {
        self.main
            .with_untracked(|m| m.iter().find(|w| w.key == key).copied())
    }

    /// Returns every main window without tracking.
    pub fn all(self) -> Vec<Workspace> {
        self.main.get_untracked()
    }

    /// Returns the detached windows of main window `main`. This read is tracked.
    pub fn detached_of(self, main: WindowKey) -> Vec<Detached> {
        self.detached
            .with(|d| d.iter().filter(|d| d.frame.main == main).copied().collect())
    }

    /// Returns every window that has a dock, both main and detached.
    pub fn frames(self) -> Vec<Frame> {
        let mut frames: Vec<Frame> = self
            .main
            .with_untracked(|m| m.iter().map(|w| w.frame).collect());
        frames.extend(
            self.detached
                .with_untracked(|d| d.iter().map(|d| d.frame).collect::<Vec<_>>()),
        );
        frames
    }

    /// Returns the frame for the window where `invocation` was requested.
    ///
    /// The frame belongs to a detached window of `invocation`'s main window, or to the main window
    /// itself.
    pub fn asked_in(self, invocation: &crate::state::commands::Invocation) -> Option<Frame> {
        let here = invocation.here.as_ref().map(WindowHandle::id);
        here.and_then(|id| {
            self.frames()
                .into_iter()
                .find(|f| f.window_id() == Some(id))
        })
        .or_else(|| self.workspace_untracked(invocation.window).map(|w| w.frame))
    }

    /// Returns the window whose dock contains `panel`.
    pub fn frame_of(self, panel: PanelId) -> Option<Frame> {
        self.frames().into_iter().find(|f| f.dock.contains(panel))
    }

    /// Returns the main or detached window whose own key is `own`.
    pub fn frame(self, own: WindowKey) -> Option<Frame> {
        self.frames().into_iter().find(|f| f.own == own)
    }

    /// Returns the main window that should handle an app-wide command.
    ///
    /// That is the window focused last. If no window is focused, it is the first main window.
    pub fn frontmost(self) -> Option<Workspace> {
        let focused = self.focused.get_untracked();
        focused
            .and_then(|key| self.workspace_untracked(key))
            .or_else(|| self.all().into_iter().next())
    }

    /// Forgets a closed main window.
    ///
    /// If that window was focused, the first remaining main window becomes focused.
    pub fn unregister(self, key: WindowKey) {
        self.main.update(|m| m.retain(|w| w.key != key));
        if self.focused.get_untracked() == Some(key) {
            self.focused.set(self.all().first().map(|w| w.key));
        }
    }
}
