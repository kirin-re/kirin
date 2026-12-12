//! Some windows exist at most once (the Types and Strings windows, for example). Opening one that
//! is already open raises it.

use std::collections::HashMap;

use zgui::prelude::*;

use crate::theme::ThemeRootProps;
use crate::widgets::dialogs::FormHostProps;

/// Registry of the single-instance windows of the application. Each window is found by its key.
#[derive(Copy, Clone)]
pub struct DialogWindows {
    /// Window registry. The first window root to attach sets it.
    windows: StoredValue<Option<Windows>, LocalStorage>,
    /// Open windows keyed by their key. [`Self::get`] forgets the ones that have closed.
    open: StoredValue<HashMap<String, WindowHandle>, LocalStorage>,
}

impl DialogWindows {
    pub fn new() -> Self {
        Self {
            windows: StoredValue::new_local(None),
            open: StoredValue::new_local(HashMap::new()),
        }
    }

    /// Stores the window registry of the application. The first window root calls this.
    pub fn attach(self, windows: Windows) {
        if self.windows.with_value(Option::is_none) {
            self.windows.set_value(Some(windows));
        }
    }

    /// Returns the window registry, or `None` before the first window root has attached it.
    pub fn registry(self) -> Option<Windows> {
        self.windows.get_value()
    }

    /// Opens the window `key` with `view` inside Kirin's theme, or raises it if it is open.
    ///
    /// The window is a child of the main window that was focused last, so it stays above that
    /// window. Tiling desktops (Hyprland, Sway) float it instead of tiling it beside that window.
    ///
    /// # Returns
    ///
    /// Returns `None` before the window registry is attached.
    pub fn open<F, V>(
        self,
        key: impl Into<String>,
        mut options: WindowOptions,
        view: F,
    ) -> Option<WindowHandle>
    where
        F: Fn() -> V + 'static,
        V: IntoView + 'static,
    {
        let key = key.into();
        if let Some(handle) = self.get(&key) {
            handle.focus();
            return Some(handle);
        }
        let windows = self.registry()?;
        let parent = crate::workspace::workspaces::Workspaces::get()
            .focused
            .get_untracked()
            .and_then(crate::workspace::shell::handle);
        if let Some(parent) = &parent {
            options = options.with_parent(parent);
        }
        let view = std::rc::Rc::new(view);
        let handle = windows.open(options, move || {
            let view = std::rc::Rc::clone(&view);
            let here = try_use_window();
            zgui::view! {
                ThemeRoot {
                    FormHost()
                    column(
                        class = "kirin-dialog-root",
                        style = "height: 100%; min-height: 0;",
                        on:key_down = move |event| global_keys(here.clone(), event)
                    ) {
                        {view()}
                    }
                }
            }
        });
        self.open.update_value(|o| {
            o.insert(key, handle.clone());
        });
        Some(handle)
    }

    /// Returns the window opened under `key`, or `None` if it is no longer open.
    pub fn get(self, key: &str) -> Option<WindowHandle> {
        self.open.update_value(|o| o.retain(|_, h| h.is_open()));
        self.open.with_value(|o| o.get(key).cloned())
    }
}

/// Runs application commands such as Quit and Preferences from the keys of a dialog window.
///
/// The commands run for the main window that was focused last, through the same path as in a
/// workspace. A dialog handles its own keys first, so those keys never reach this function.
fn global_keys(_here: Option<WindowHandle>, event: &EventCx<'_, events::KeyDown>) {
    let chords = crate::state::keys::chords(event);
    let Some(id) = crate::state::App::get()
        .keymap
        .resolve(&chords, crate::state::keys::Scopes::default())
    else {
        return;
    };
    if crate::workspace::shell::run_app_command(&id) {
        event.prevent_default();
        event.stop_propagation();
    }
}

impl Default for DialogWindows {
    fn default() -> Self {
        Self::new()
    }
}
