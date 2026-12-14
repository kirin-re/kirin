//! Kirin desktop application.
//!
//! `main` sets up logging and fonts and registers every panel kind and command. It then passes the
//! command line to `workspace::startup`, which restores the saved windows or opens a new one.
//!
//! The screens are in `workspace`, `panels`, `windows`, and `forms`. Their shared state is in
//! `state`, `analysis`, and `project`.

// A release build on Windows is a GUI program, so starting it opens no console window. Development
// builds keep the console for their log output.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
// `view!` needs a closure wherever a value changes, as in `if move || shown()`. Clippy reads
// those closures as redundant.
#![allow(clippy::redundant_closure)]

// Looks up a message in the desktop catalog. See `i18n`.
macro_rules! tr {
    ($($arguments:tt)*) => {
        kirin_app::localize!($crate::i18n::CATALOG, $($arguments)*)
    };
}

pub mod analysis;
mod desktop;
mod extension_dialogs;
mod extension_permissions;
mod extensions;
mod forms;
#[cfg(feature = "headless")]
mod headless;
mod i18n;
mod panels;
pub mod project;
mod state;
mod theme;
mod widgets;
mod windows;
mod workspace;

use crate::state::App;
use crate::theme::Fonts;
use zgui::prelude::*;

/// Application ID used by the desktop to identify Kirin.
///
/// The same value is the Flatpak ID, the name of the Linux `.desktop` file, and the Wayland app ID.
/// The desktop matches them to find Kirin's icon, so they must agree. The packaging files under
/// `packaging/` repeat the value.
pub const APP_ID: &str = "re.kirin.Kirin";

// Kirin uses mimalloc as the global allocator, except in `dynamic_linking` builds.
//
// Programs are built, cloned, and freed on background threads while the interface draws. glibc's
// arena locks would stall the interface. A `dynamic_linking` build keeps the system
// allocator, because zgui and its shared standard library are built for it. Memory freed by
// the other allocator crashes.
#[cfg(not(feature = "dynamic_linking"))]
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;
#[cfg(feature = "dynamic_linking")]
use mimalloc as _;

fn main() -> Result<(), zgui::Error> {
    use std::io::IsTerminal;
    kirin_app::diagnostics::init(std::io::stderr().is_terminal());
    // Load preferences first so that the language is selected before any message is looked up.
    let preferences = kirin_app::preferences::load();
    kirin_app::i18n::select(
        preferences
            .as_ref()
            .ok()
            .and_then(|values| values.language.as_deref()),
    );
    let fonts = Fonts::installed();
    let arguments = workspace::startup::Arguments::parse(std::env::args_os().skip(1));
    let builder = app()
        .with_title("Kirin")
        .with_application_id(APP_ID)
        .without_primary_window()
        .with_exit_policy(ExitPolicy::Explicit);
    Fonts::register(builder.fonts());
    let builder = if workspace::native_menu::NATIVE {
        builder.with_menu(workspace::native_menu::menus)
    } else {
        builder
    };
    let builder = builder.with_context(move || {
        let app = App::provide(fonts, preferences);
        if let Some(windows) = try_use_windows() {
            app.dialogs.attach(windows);
        }
        register();
        if workspace::native_menu::NATIVE {
            let workspaces = workspace::workspaces::Workspaces::get();
            std::mem::forget(zgui::desktop::on_menu(move |id| {
                workspace::native_menu::picked(workspaces, id)
            }));
        }
        workspace::startup::start(arguments);
    });
    #[cfg(feature = "headless")]
    if let Some(script) = std::env::var_os("KIRIN_HEADLESS") {
        if let Err(error) = headless::run(builder, &script.to_string_lossy()) {
            eprintln!("kirin: {error}");
            std::process::exit(1);
        }
        return Ok(());
    }
    builder.run(|| ())
}

/// Registers the panel kinds and commands of every screen module.
///
/// The workspace registers last and adds fallbacks for shared commands that no module handles.
fn register() {
    analysis::register();
    extensions::register();
    panels::unavailable::register();
    panels::program::register();
    panels::decompiler::register();
    panels::inventory::register();
    panels::context::register();
    panels::references::register();
    panels::strings::register();
    panels::targets::register();
    panels::memory_regions::register();
    panels::types::register();
    forms::register();
    forms::import::register();
    workspace::workspaces::Workspaces::provide();
    workspace::shell::install();
    workspace::panel_kinds::register();
    workspace::commands::register();
}

/// Erases the type of a view for code that picks one of several views.
trait Boxed {
    fn boxed(self) -> zgui::view::AnyView;
}

impl<V: IntoView> Boxed for V {
    fn boxed(self) -> zgui::view::AnyView {
        zgui::view::AnyView::new(self)
    }
}
