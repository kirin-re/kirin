//! Defines [`App`], the handles to all shared state and services, provided once above every
//! window.

use zgui::prelude::*;

use crate::analysis::classification::Classification;
use crate::analysis::decode::Decode;
use crate::analysis::runs::Analysis;
use crate::project::cleanup::Cleanup;
use crate::state::button_layout::ButtonLayout;
use crate::state::commands::{Commands, Invocation};
use crate::state::dialog_windows::DialogWindows;
use crate::state::hub::Hub;
use crate::state::keys::Keymap;
use crate::state::panels::Panels;
use crate::state::prefs::Prefs;
use crate::theme::{Fonts, Themes};
use crate::widgets::alerts::{Toasts, Tone};

thread_local! {
    /// The application, for code running outside any component (see [`App::current`]).
    static CURRENT: std::cell::Cell<Option<App>> = const { std::cell::Cell::new(None) };
}

/// Everything shared: copied freely, resolved with [`App::get`] from any component.
#[derive(Copy, Clone)]
pub struct App {
    pub hub: Hub,
    pub panels: Panels,
    pub commands: Commands,
    pub keymap: Keymap,
    pub prefs: Prefs,
    pub themes: Themes,
    pub toasts: Toasts,
    pub dialogs: DialogWindows,
    pub decode: Decode,
    pub classification: Classification,
    pub analysis: Analysis,
    pub cleanup: Cleanup,
    /// Title bar buttons on each side, as the desktop lays them out.
    pub button_layout: RwSignal<ButtonLayout, LocalStorage>,
    /// Problems found during startup, such as an unreadable key bindings file. They are shown once
    /// the first window exists.
    pub startup_problems: StoredValue<Vec<String>, LocalStorage>,
}

impl App {
    /// Creates the shared state and provides it to every window.
    ///
    /// Call it in the root scope of the application (`app().with_context`).
    pub fn provide(fonts: Fonts) -> Self {
        let (keymap, keymap_problem) = Keymap::load();
        let hub = Hub::new();
        let app = Self {
            hub,
            panels: Panels::new(),
            commands: Commands::new(),
            keymap,
            prefs: Prefs::load(),
            themes: Themes::load(fonts),
            toasts: Toasts::new(),
            dialogs: DialogWindows::new(),
            decode: Decode::new(hub),
            classification: Classification::new(),
            analysis: Analysis::new(),
            cleanup: Cleanup::new(),
            button_layout: RwSignal::new_local(ButtonLayout::default()),
            startup_problems: StoredValue::new_local(keymap_problem.into_iter().collect()),
        };
        ButtonLayout::load(app.button_layout);
        provide_context(app);
        CURRENT.with(|current| current.set(Some(app)));
        app
    }

    /// Returns the application where no context reaches, such as in tasks on the UI thread.
    ///
    /// Returns `None` before [`App::provide`] has run.
    pub fn current() -> Option<Self> {
        CURRENT.with(std::cell::Cell::get)
    }

    /// Returns the application, from any component or task on the UI thread.
    ///
    /// # Panics
    ///
    /// Panics before [`App::provide`] has run, which happens before any window opens.
    pub fn get() -> Self {
        Self::current()
            .or_else(use_context::<Self>)
            .expect("App::provide runs at startup")
    }

    /// Runs command `id`. If the command cannot run right now, a toast in the asking window
    /// explains why.
    pub fn run(self, id: &str, invocation: &Invocation) {
        if let Err(reason) = self.commands.run(id, invocation) {
            let window = invocation.here.as_ref().map(WindowHandle::id);
            self.toasts.show(window, Tone::Warning, reason);
        }
    }
}
