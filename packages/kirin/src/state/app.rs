//! Handle to all shared state and services.
//!
//! [`App`] is that handle. The application provides it once, above every window.

use kirin_app::preferences::Preferences;
use zgui::prelude::*;

use crate::analysis::classification::Classification;
use crate::analysis::decode::Decode;
use crate::analysis::runs::Analysis;
use crate::project::cleanup::Cleanup;
use crate::server::Server;
use crate::state::button_layout::ButtonLayout;
use crate::state::commands::Commands;
use crate::state::dialog_windows::DialogWindows;
use crate::state::hub::Hub;
use crate::state::keys::Keymap;
use crate::state::menus::Menus;
use crate::state::panels::Panels;
use crate::state::prefs::Prefs;
use crate::theme::{Fonts, Themes};
use crate::widgets::notifications::NotificationCenter;

thread_local! {
    /// Application for code that runs outside any component (see [`App::current`]).
    static CURRENT: std::cell::Cell<Option<App>> = const { std::cell::Cell::new(None) };
}

/// Handles to all shared state and services.
///
/// The struct is `Copy`, so it is copied freely. Components resolve it with [`App::get`].
#[derive(Copy, Clone)]
pub struct App {
    pub hub: Hub,
    pub panels: Panels,
    pub commands: Commands,
    pub menus: Menus,
    pub keymap: Keymap,
    pub prefs: Prefs,
    pub themes: Themes,
    pub notifications: NotificationCenter,
    pub dialogs: DialogWindows,
    pub decode: Decode,
    pub classification: Classification,
    pub analysis: Analysis,
    pub cleanup: Cleanup,
    pub server: Server,
    /// Title bar buttons on each side, as the desktop lays them out.
    pub button_layout: RwSignal<ButtonLayout, LocalStorage>,
    /// Problems found during startup (e.g. an unreadable key bindings file). The first
    /// window shows them.
    pub startup_problems: StoredValue<Vec<String>, LocalStorage>,
}

impl App {
    /// Creates the shared state and provides it to every window.
    ///
    /// `preferences` is the result of reading the preferences file, with the reason as the error.
    /// Call it in the root scope of the application (`app().with_context`).
    pub fn provide(fonts: Fonts, preferences: Result<Preferences, String>) -> Self {
        let prefs = Prefs::new(preferences);
        let (keymap, keymap_problem) = Keymap::load();
        let notifications = NotificationCenter::new();
        let hub = Hub::new(notifications);
        let app = Self {
            hub,
            panels: Panels::new(),
            commands: Commands::new(),
            menus: Menus::new(),
            keymap,
            prefs,
            themes: Themes::load(fonts),
            notifications,
            dialogs: DialogWindows::new(),
            decode: Decode::new(hub),
            classification: Classification::new(),
            analysis: Analysis::new(),
            cleanup: Cleanup::new(),
            server: Server::new(),
            button_layout: RwSignal::new_local(ButtonLayout::default()),
            startup_problems: StoredValue::new_local(keymap_problem.into_iter().collect()),
        };
        ButtonLayout::load(app.button_layout);
        provide_context(app);
        CURRENT.with(|current| current.set(Some(app)));
        app
    }

    /// Returns the application where no context reaches (e.g. in tasks on the UI thread).
    ///
    /// Returns `None` before [`App::provide`] has run.
    pub fn current() -> Option<Self> {
        CURRENT.with(std::cell::Cell::get)
    }

    /// Returns the application from any component or task on the UI thread.
    ///
    /// # Panics
    ///
    /// Panics before [`App::provide`] has run, which happens before any window opens.
    pub fn get() -> Self {
        Self::current()
            .or_else(use_context::<Self>)
            .expect("App::provide runs at startup")
    }
}
