//! Preferences window and its pages.
//!
//! The pages cover appearance, the listing of the program view, analysis, and keyboard shortcuts.
//!
//! Every change applies to all windows straight away. Preference changes go through
//! `crate::state::prefs::Prefs`, and shortcuts are saved to `keybindings.json`.

mod analysis;
mod appearance;
pub mod fonts;
mod parts;
mod program_view;
mod server;
mod shortcuts;
mod terminal;

use std::cell::{Cell, RefCell};

use crate::state::App;
use zgui::prelude::*;
use zgui_ui::prelude::*;

use crate::forms::frame::*;
use crate::widgets::controls::ErrorLineProps;

const KEY: &str = "preferences";
const SERVER: &str = "server";
const SHORTCUTS: &str = "shortcuts";
const TERMINAL: &str = "terminal";

thread_local! {
    /// Page that was shown last. It is kept while the window is closed so that the window reopens
    /// on it.
    static PAGE: RefCell<String> = RefCell::new("appearance".to_owned());
    /// Page signal of the open window.
    ///
    /// The signal is disposed when the window that created it closes, so the page name is also kept
    /// in [`PAGE`].
    static SHOWN: Cell<Option<RwSignal<String, LocalStorage>>> = const { Cell::new(None) };
}

/// Opens Preferences on the MCP Server page, or raises it and shows that page.
pub fn open_server() {
    PAGE.with_borrow_mut(|page| SERVER.clone_into(page));
    if let Some(shown) = SHOWN.get() {
        shown.set(SERVER.to_owned());
    }
    open();
}

/// Opens Preferences on the Keyboard shortcuts page, or raises it and shows that page.
pub fn open_shortcuts() {
    PAGE.with_borrow_mut(|page| SHORTCUTS.clone_into(page));
    if let Some(shown) = SHOWN.get() {
        shown.set(SHORTCUTS.to_owned());
    }
    open();
}

/// Opens Preferences, or raises it if it is already open.
pub fn open() {
    let app = App::get();
    let options = crate::widgets::window::options(kirin_app::commands::PREFERENCES.label())
        .with_size(880.0, 640.0)
        .with_min_size(480.0, 480.0);
    if app
        .dialogs
        .open(KEY, options, || view! { PreferencesWindow() })
        .is_none()
    {
        log::warn!(target: "kirin::ui", "Could not open preferences: no window is open yet");
    }
}

#[component]
fn PreferencesWindow() -> impl IntoView {
    crate::forms::style::install();
    install_stylesheet("kirin-preferences", include_str!("preferences.css"));
    let app = App::get();
    // When a popover such as the list of a Select closes, nothing is left focused, and Escape
    // reaches nothing. The content of the window takes the focus back.
    let keeper = NodeRef::new();
    let host = zgui::view::current_host();
    let focused = zgui::view::focused_node();
    let refocus = zgui::reactive::RenderEffect::new(move |_| {
        if focused.get().is_none()
            && let (Some(host), Some(node)) = (host.as_ref(), keeper.get_untracked())
        {
            host.focus(node);
        }
    });
    on_cleanup_local(move || drop(refocus));
    let page = RwSignal::new_local(PAGE.with_borrow(Clone::clone));
    SHOWN.set(Some(page));
    let remember = zgui::reactive::RenderEffect::new(move |_| {
        page.with(|shown| PAGE.with_borrow_mut(|kept| shown.clone_into(kept)));
    });
    on_cleanup_local(move || {
        SHOWN.set(None);
        drop(remember);
    });
    view! {
        FormFrame(title = kirin_app::commands::PREFERENCES.label(), focus_window = true) {
            column(class = "kirin-prefs-focus", node_ref = keeper, tabindex = Focus::Programmatic) {
            Settings(page = page, label = kirin_app::commands::PREFERENCES.label(), class = "kirin-prefs") {
                SettingsPages(label = tr!("preferences-pages")) {
                    SettingsPage(value = "appearance") {{tr!("preferences-appearance")}}
                    SettingsPage(value = "program-view") {{tr!("panel-program-view")}}
                    SettingsPage(value = "analysis") {{tr!("preferences-analysis")}}
                    SettingsPage(value = SERVER) {{tr!("preferences-server")}}
                    SettingsPage(value = TERMINAL) {{tr!("preferences-terminal")}}
                    SettingsPage(value = SHORTCUTS) {{kirin_app::commands::SHORTCUTS.label()}}
                }
                SettingsPane(value = "appearance") {
                    appearance::AppearancePane()
                }
                SettingsPane(value = "program-view") {
                    program_view::ProgramViewPane()
                }
                SettingsPane(value = "analysis") {
                    analysis::AnalysisPane()
                }
                SettingsPane(value = SERVER) {
                    server::ServerPane()
                }
                SettingsPane(value = TERMINAL) {
                    terminal::TerminalPane()
                }
                SettingsPane(value = SHORTCUTS) {
                    shortcuts::ShortcutsPane()
                }
            }
            }
            if move || app.prefs.error.with(Option::is_some) {
                box(class = "kirin-prefs__problem") {
                    ErrorLine(error = app.prefs.error)
                }
            }
        }
    }
}
