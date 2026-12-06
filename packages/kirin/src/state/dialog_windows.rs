//! Windows that exist at most once, such as forms and reference tables. Opening one that is already
//! open raises it.

use std::collections::HashMap;

use zgui::prelude::*;

use crate::theme::ThemeRootProps;
use crate::widgets::dialogs::FormHostProps;

#[derive(Copy, Clone)]
pub struct DialogWindows {
    windows: StoredValue<Option<Windows>, LocalStorage>,
    open: StoredValue<HashMap<String, WindowHandle>, LocalStorage>,
}

impl DialogWindows {
    pub fn new() -> Self {
        Self {
            windows: StoredValue::new_local(None),
            open: StoredValue::new_local(HashMap::new()),
        }
    }

    /// Stores the application's window registry. The first window root calls this.
    pub fn attach(self, windows: Windows) {
        if self.windows.with_value(Option::is_none) {
            self.windows.set_value(Some(windows));
        }
    }

    /// Returns the window registry of the application once the first window has opened.
    pub fn registry(self) -> Option<Windows> {
        self.windows.get_value()
    }

    /// Opens the window `key` with `view` inside Kirin's theme, or raises it when it is open.
    ///
    /// The window belongs to the main window focused last: kept above it, and floated by tiling
    /// desktops (Hyprland, Sway) rather than tiled beside it.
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
        let parent = crate::workspace::shell::focused_handle();
        if let Some(parent) = &parent {
            options = options.with_parent(parent);
        }
        let view = std::rc::Rc::new(view);
        let handle = windows.open(options, move || {
            let view = std::rc::Rc::clone(&view);
            let app = crate::state::App::get();
            let here = try_use_window();
            zgui::view! {
                ThemeRoot {
                    FormHost()
                    column(
                        class = "kirin-dialog-root",
                        style = "height: 100%; min-height: 0;",
                        on:key_down = move |event| global_keys(app, here.clone(), event)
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

    /// Returns the window opened under `key` while it is open.
    pub fn get(self, key: &str) -> Option<WindowHandle> {
        self.open.update_value(|o| o.retain(|_, h| h.is_open()));
        self.open.with_value(|o| o.get(key).cloned())
    }

    /// Closes the window `key`.
    pub fn close(self, key: &str) {
        if let Some(handle) = self.open.try_update_value(|o| o.remove(key)).flatten() {
            handle.close();
        }
    }
}

/// Runs application commands such as Quit and Preferences from the keys of a dialog window.
///
/// They run for the main window focused last, through the same path as in a workspace. Keys that
/// a dialog handles itself stop before they get here.
fn global_keys(
    app: crate::state::App,
    _here: Option<WindowHandle>,
    event: &EventCx<'_, events::KeyDown>,
) {
    let chords = crate::state::keys::chords(event);
    let Some(id) = app
        .keymap
        .resolve(&chords, crate::state::keys::Scopes::default())
    else {
        return;
    };
    if !crate::state::commands::APPLICATION.contains(&id.as_str()) {
        return;
    }
    event.prevent_default();
    event.stop_propagation();
    crate::workspace::shell::run_app_command(&id);
}

impl Default for DialogWindows {
    fn default() -> Self {
        Self::new()
    }
}
