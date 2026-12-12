//! The Preferences window.
//!
//! It has pages for appearance, the program view's listing, analysis limits and keyboard
//! shortcuts. Every change applies to all windows straight away. Preferences are saved by
//! `crate::state::prefs::Prefs`, and shortcuts to `keybindings.json`.

mod analysis;
mod appearance;
pub mod fonts;
mod listing;
mod parts;
mod shortcuts;

use std::cell::{Cell, RefCell};

use crate::state::App;
use zgui::prelude::*;
use zgui_ui::prelude::*;

use crate::forms::frame::*;
use crate::widgets::controls::ErrorLineProps;

const KEY: &str = "preferences";
const SHORTCUTS: &str = "shortcuts";

thread_local! {
    /// The page Preferences shows, kept while the window is closed so it opens where it was.
    static PAGE: RefCell<String> = RefCell::new("appearance".to_owned());
    /// The page signal of the open window.
    ///
    /// A signal belongs to the window that creates it and is disposed when that window closes,
    /// so the page itself is kept in [`PAGE`].
    static SHOWN: Cell<Option<RwSignal<String, LocalStorage>>> = const { Cell::new(None) };
}

/// Opens Preferences on the Keyboard shortcuts page, or raises it and shows that page.
pub fn open_shortcuts() {
    PAGE.with_borrow_mut(|page| SHORTCUTS.clone_into(page));
    if let Some(shown) = SHOWN.get() {
        shown.set(SHORTCUTS.to_owned());
    }
    open();
}

/// Opens Preferences, or raises it.
pub fn open() {
    let app = App::get();
    let options = crate::widgets::window::options("Preferences")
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
    // A popover that closes (a Select's list) leaves nothing focused, and Escape would reach
    // nothing; the window's content takes the focus back.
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
        FormFrame(title = "Preferences".to_owned(), focus_window = true) {
            column(class = "kirin-prefs-focus", node_ref = keeper, tabindex = Focus::Programmatic) {
            Settings(page = page, label = "Preferences", class = "kirin-prefs") {
                SettingsPages(label = "Pages") {
                    SettingsPage(value = "appearance") {"Appearance"}
                    SettingsPage(value = "program-view") {"Program view"}
                    SettingsPage(value = "analysis") {"Analysis"}
                    SettingsPage(value = SHORTCUTS) {"Keyboard shortcuts"}
                }
                SettingsPane(value = "appearance") {
                    appearance::AppearancePane()
                }
                SettingsPane(value = "program-view") {
                    listing::ListingPane()
                }
                SettingsPane(value = "analysis") {
                    analysis::AnalysisPane()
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
