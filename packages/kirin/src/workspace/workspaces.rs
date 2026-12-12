//! All of Kirin's windows.
//!
//! Each main window holds at most one project, the way a VS Code window holds one folder, and can
//! have detached windows that belong to it. The session and the recent files list are shared by
//! every window.

use std::collections::HashMap;
use std::future::Future;
use std::rc::Rc;

use crate::state::hub::WindowKey;
use zdock::PanelId;
use zgui::prelude::*;
use zgui::reactive::{Mounted, Scope};

use crate::workspace::detached::Detached;
use crate::workspace::frame::{Frame, Workspace};
use crate::workspace::recent::Recent;
use crate::workspace::session::Saver;

/// Where a window last heard the pointer.
#[derive(Copy, Clone, Debug)]
pub struct Pointer {
    /// The window's own key.
    pub window: WindowKey,
    pub x: f32,
    pub y: f32,
    pub at: std::time::Instant,
}

/// The application's windows. Provided once, above every window.
///
/// Getters read without tracking unless their documentation says otherwise.
#[derive(Copy, Clone)]
pub struct Workspaces {
    /// Main windows, in the order they were opened.
    pub main: RwSignal<Vec<Workspace>, LocalStorage>,
    /// Detached windows, in the order they were opened.
    pub detached: RwSignal<Vec<Detached>, LocalStorage>,
    /// The main window that was focused last. Focusing a detached window counts as focusing its
    /// main window.
    pub focused: RwSignal<Option<WindowKey>, LocalStorage>,
    pub session: Saver,
    /// Incremented when the session changes in a way that panels do not track, such as a project
    /// being saved.
    touched: RwSignal<u64, LocalStorage>,
    pub recent: Recent,
    /// The last pointer position a window heard, in its CSS pixels, and when it was heard.
    ///
    /// A tab dragged out of one window lands where the pointer turns up next.
    pub pointer: RwSignal<Option<Pointer>, LocalStorage>,
    next: StoredValue<WindowKey, LocalStorage>,
    scope: StoredValue<Rc<Scope>, LocalStorage>,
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

    pub fn get() -> Self {
        expect_context::<Self>()
    }

    /// Notes that window `own` heard the pointer at `(x, y)`.
    pub fn heard_pointer(self, own: WindowKey, x: f32, y: f32) {
        self.pointer.set(Some(Pointer {
            window: own,
            x,
            y,
            at: std::time::Instant::now(),
        }));
    }

    /// Saves the session again soon: something it records changed untracked.
    pub fn touch(self) {
        self.touched.update(|t| *t += 1);
    }

    /// Tracks [`Workspaces::touch`].
    pub fn track(self) {
        self.touched.track();
    }

    /// Returns a key for a new window.
    pub fn mint(self) -> WindowKey {
        let key = self.next.get_value();
        self.next.set_value(key + 1);
        key
    }

    /// Returns a new owner above every window, which lives until it is unmounted.
    ///
    /// Reactive state that must outlive the window it was created from belongs to one, such as a
    /// watch for that window closing.
    pub fn mount(self) -> Mounted {
        self.scope.with_value(|s| s.mount())
    }

    /// Runs `build` under an owner that lives until [`Workspaces::dispose`] is called for `key`.
    ///
    /// A window's state outlives its view, which zgui may build again, but not the window itself.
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
    /// Work that a button or dialog starts for a window keeps running after that control
    /// unmounts. Nothing runs if the window is already disposed.
    pub fn spawn(self, key: WindowKey, future: impl Future<Output = ()> + 'static) {
        self.owners.with_value(|o| {
            if let Some(mounted) = o.get(&key) {
                mounted.with(|| spawn_local(future));
            }
        });
    }

    /// Closes `handle` and disposes of everything window `key` owned once the window is gone.
    ///
    /// The view still reads that state until it unmounts. zgui drops the view of a window before
    /// it reports why the window closed, so the close reason marks the moment to dispose.
    pub fn close_and_dispose(self, key: WindowKey, handle: Option<WindowHandle>) {
        let handle = handle.inspect(WindowHandle::close);
        crate::state::tasks::run(async move {
            if let Some(handle) = handle {
                // The reason is read under an owner above the windows. The scope of the closing
                // window ends before zgui reports the reason.
                let owner = self.mount();
                let reason = owner.with(|| handle.close_reason());
                crate::state::tasks::until(move || reason.with(Option::is_some)).await;
                owner.unmount();
            }
            let _zone = zgui::reactive::enter_non_reactive_zone();
            self.dispose(key);
        });
    }

    /// Disposes of everything window `key` owned.
    pub fn dispose(self, key: WindowKey) {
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

    /// Returns every main window.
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

    /// Returns the window that `invocation` was asked in.
    ///
    /// That is a detached window of its main window, or the main window itself.
    pub fn asked_in(self, invocation: &crate::state::commands::Invocation) -> Option<Frame> {
        let here = invocation.here.as_ref().map(WindowHandle::id);
        here.and_then(|id| {
            self.frames()
                .into_iter()
                .find(|f| f.window_id() == Some(id))
        })
        .or_else(|| self.workspace_untracked(invocation.window).map(|w| w.frame))
    }

    /// Returns the window whose dock holds `panel`.
    pub fn frame_of(self, panel: PanelId) -> Option<Frame> {
        self.frames().into_iter().find(|f| f.dock.contains(panel))
    }

    /// Returns the main or detached window whose own key is `own`.
    pub fn frame(self, own: WindowKey) -> Option<Frame> {
        self.frames().into_iter().find(|f| f.own == own)
    }

    /// Returns the main window to run an app-wide command in.
    ///
    /// That is the window focused last, or otherwise the first.
    pub fn frontmost(self) -> Option<Workspace> {
        let focused = self.focused.get_untracked();
        focused
            .and_then(|key| self.workspace_untracked(key))
            .or_else(|| self.all().into_iter().next())
    }

    /// Forgets a closed main window.
    pub fn unregister(self, key: WindowKey) {
        self.main.update(|m| m.retain(|w| w.key != key));
        if self.focused.get_untracked() == Some(key) {
            self.focused.set(self.all().first().map(|w| w.key));
        }
    }
}
