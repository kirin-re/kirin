//! The frame of the Types window.
//!
//! Draws the window's title bar (with an Undo button) and places the type list beside the
//! selected type. Escape clears a multiple selection first, then leaves the import page, and
//! then closes the window.

use crate::state::App;
use crate::widgets::{IconProps, icons};
use zgui::prelude::*;
use zgui::reactive::{RenderEffect, UnsyncCallback};
use zgui_ui::prelude::*;

use super::body::MainProps;
use super::model::Model;
use super::sidebar::SidebarProps;
use super::truncate::TruncateDialogProps;
use crate::widgets::window::{WindowBarProps, WindowFrameProps};

#[component]
pub(crate) fn TypesFrame(model: Model) -> impl IntoView {
    install_stylesheet("kirin-types", include_str!("types.css"));
    let root = NodeRef::new();
    // The window's shortcuts receive key presses while no field in the window has focus.
    let shortcut = RenderEffect::new(move |previous: Option<Option<WindowShortcut>>| {
        drop(previous);
        root.get();
        root.window_shortcut()
    });
    on_cleanup_local(move || drop(shortcut));
    // Reloads the model when the program's knowledge changes, such as after an undo or an edit in
    // another window. The reload does not run while a save is in progress.
    let reload = RenderEffect::new(move |_| {
        let image = model.image();
        let revision = App::get().hub.knowledge(&image).map_or(0, |d| d.revision());
        model.table.track();
        if revision != model.revision.get_value() && !model.busy.get_untracked() {
            model.reload();
        }
    });
    on_cleanup_local(move || drop(reload));
    let focus = focused_node();
    // Moves focus to the name field while `name_focus` is set, then clears the flag.
    let name = RenderEffect::new(move |_| {
        let node = focus.get();
        if !model.name_focus.get() {
            return;
        }
        if node.is_some_and(|node| model.name_field.contains(node)) {
            model.name_focus.set(false);
        } else {
            model.name_field.focus();
            model.name_field.select_all();
        }
    });
    on_cleanup_local(move || drop(name));

    let title = model
        .context
        .with_value(|c| format!("Types: {}", c.program.name));
    let undo = move || {
        App::get()
            .hub
            .knowledge(&model.image())
            .and_then(|d| d.undo_label().map(str::to_owned))
    };
    let undo_disabled = Signal::derive_local(move || !model.ready() || undo().is_none());

    view! {
        Toaster {
        RegisterToasts()
        WindowFrame {
            column(
                class = "kirin-window__body kirin-types-window",
                node_ref = root,
                on:key_down = move |ev| {
                    if ev.key == Key::Named(NamedKey::Escape) && !ev.repeat {
                        ev.prevent_default();
                        model.escape();
                    }
                }
            ) {
                WindowBar(title = title, on_close = UnsyncCallback::new(move |()| model.close())) {
                    Tooltip {
                        TooltipTrigger {
                            Button(
                                variant = ButtonVariant::Ghost,
                                size = ButtonSize::IconSm,
                                disabled = undo_disabled,
                                a11y:label = "Undo",
                                on:click = move |_| crate::project::knowledge::undo(&model.context.get_value())
                            ) {
                                Icon(icon = icons::UNDO_2)
                            }
                        }
                        TooltipContent {
                            {move || undo().map_or_else(|| "Undo".to_owned(), |label| format!("Undo {}", label.to_lowercase()))}
                        }
                    }
                }
                row(class = "kirin-types-columns") {
                    Sidebar(model = model)
                    Main(model = model)
                }
                TruncateDialog(model = model)
            }
        }
        }
    }
}

/// Registers this window's toast queue, so toasts sent to the window show in its Toaster.
///
/// Such a toast can report, for example, that a type cannot be deleted.
#[component]
fn RegisterToasts() -> impl IntoView {
    crate::state::App::get().toasts.register();
}
