//! Kirin's desktop application.
//!
//! `main` sets up logging and fonts, registers every panel kind and command, and hands the command
//! line to `workspace::startup`, which restores the saved windows or opens a new one. The screens
//! live in `workspace`, `panels`, `windows` and `forms`; analysis and project state that the
//! screens share live in `state`, `analysis` and `project`.

// A release build on Windows is a GUI program, so starting it opens no console window. Development
// builds keep the console for their log output.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
// `view!` needs a closure wherever a value changes (`if move || shown()`), which clippy reads as
// redundant.
#![allow(clippy::redundant_closure)]

pub mod analysis;
mod desktop;
mod forms;
#[cfg(feature = "headless")]
mod headless;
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

/// Global allocator: mimalloc, except in development builds that link zgui as a shared library.
///
/// Programs are built, cloned and freed on background threads while the interface draws, and the
/// arena locks of glibc make the interface wait on them. A `dynamic_linking` build keeps the
/// system allocator, because zgui and the standard library it shares are built for it, and memory
/// freed by the other allocator crashes.
/// Application ID that names Kirin to the desktop.
///
/// It is the Flatpak ID, the name of the Linux `.desktop` file and the Wayland app ID, and they
/// must match for the desktop to find Kirin's icon. The packaging files under `packaging/` repeat
/// it.
pub const APP_ID: &str = "re.kirin.Kirin";

#[cfg(not(feature = "dynamic_linking"))]
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;
#[cfg(feature = "dynamic_linking")]
use mimalloc as _;

fn main() -> Result<(), zgui::Error> {
    use std::io::IsTerminal;
    kirin_app::diagnostics::init(std::io::stderr().is_terminal());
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
        let app = App::provide(fonts);
        if let Some(windows) = try_use_windows() {
            app.dialogs.attach(windows);
        }
        register(app);
        if workspace::native_menu::NATIVE {
            let workspaces = workspace::workspaces::Workspaces::get();
            std::mem::forget(zgui::desktop::on_menu(move |id| {
                workspace::native_menu::picked(workspaces, id)
            }));
        }
        workspace::startup::start(app, arguments);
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
/// The workspace registers last, adding fallbacks for shared commands that no module handles.
fn register(app: App) {
    analysis::register(app);
    panels::unavailable::register(app);
    panels::program::register(app);
    panels::decompiler::register(app);
    panels::sidebar::register(app);
    windows::types::register(app);
    forms::register(app);
    forms::import::register(app);
    workspace::workspaces::Workspaces::provide();
    workspace::shell::install(app);
    workspace::panel_kinds::register(app);
    workspace::commands::register(app);
}

/// Erases a view's type, for code that picks one of several views.
trait Boxed {
    fn boxed(self) -> zgui::view::AnyView;
}

impl<V: IntoView> Boxed for V {
    fn boxed(self) -> zgui::view::AnyView {
        zgui::view::AnyView::new(self)
    }
}
