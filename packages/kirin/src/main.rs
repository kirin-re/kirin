//! Kirin desktop application (GPUI frontend).

mod assets;
mod command_actions;
mod fonts;
mod forms;
mod keybindings;
mod panel_hub;
mod panels;
mod project;
mod retire;
mod themes;
mod widgets;
mod windows;
mod workspace;

use std::rc::Rc;

/// Global allocator for the desktop process.
///
/// Program snapshots are built, cloned and freed on background threads while the GUI thread
/// draws. The glibc allocator makes the GUI thread wait on its arena locks for up to a second
/// at a time on large programs.
#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn main() {
    use std::io::IsTerminal;
    kirin_app::diagnostics::init(std::io::stderr().is_terminal());
    gpui_kit::application()
        .with_assets(assets::Assets)
        .run(|cx| {
            gpui_kit::init(cx);
            fonts::init(cx);
            windows::preferences::init(cx);
            themes::reload(cx);
            panels::program::init(cx);
            panels::decompiler::init(cx);
            windows::memory::init(cx);
            windows::types::init(cx);
            windows::references::init(cx);
            windows::strings::init(cx);
            windows::about::init(cx);
            widgets::dialog_window::init(cx);
            widgets::form_popover::init(cx);

            // Last: command shortcuts replace any earlier command bindings.
            keybindings::init(cx);
            workspace::menus::init(cx);
            command_actions::listen_app(cx, Rc::new(workspace::workspaces::run_app_command));
            panel_hub::init(cx);
            project::cleanup::init(cx);
            panels::register(cx);
            let startup = workspace::workspaces::init(cx);
            let mut windows = startup.windows.into_iter();
            let first = workspace::workspaces::open(windows.next(), true, cx);

            for state in windows {
                workspace::workspaces::open(Some(state), false, cx);
            }
            if let (Some((title, message)), Some((_, workspace))) = (
                startup.warning,
                workspace::workspaces::all(cx).into_iter().next(),
            ) {
                workspace.update(cx, |workspace, cx| {
                    workspace.warn("layout", title, message);
                    cx.notify();
                });
            }
            if first.is_none() {
                cx.quit();
            }
            project::recovery::check(cx);
            cx.activate(true);
        });
}
