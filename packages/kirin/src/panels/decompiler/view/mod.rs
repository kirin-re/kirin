//! Decompiler panel view.
//!
//! The view of the decompiler panel is built from the model of the panel.
//!
//! The dock mounts a new view each time the panel moves, so the view has no state of its own.

pub(crate) mod code;
mod completion;
mod edit_bar;
mod find;
mod theme_colors;
pub(crate) mod toolbar;

use crate::state::App;
use crate::widgets::dialogs::{Anchor, Rect};
use kirin_app::commands;
use kirin_app::navigation::{Binding, PanelId};
use zgui::prelude::*;

use crate::panels::decompiler::menu::IntoAnyView;
use crate::panels::decompiler::model::Decompiler;
use crate::widgets::panel_state::{EmptyStateProps, LoadingProps, NoticeProps, Tone};
use code::CodeProps;
use edit_bar::EditBarProps;
use find::FindBarProps;
use toolbar::ToolbarProps;

const SHEET: &str = include_str!("../decompiler.css");

/// Shows the view of decompiler panel `panel`.
#[component]
pub fn DecompilerView(panel: PanelId) -> impl IntoView {
    install_stylesheet("kirin-decompiler", SHEET);
    let app = App::get();
    let Some(model) = app.panels.get::<Decompiler>(panel) else {
        return view! { box() }.into_any_view();
    };
    model.here.set_value(try_use_window());
    let create_key = move || {
        app.keymap
            .label(&commands::CREATE_FUNCTION.id)
            .map_or_else(String::new, |key| format!(" ({key})"))
    };
    let closed_notice = move || {
        if model.binding.with(|b| matches!(b, Binding::Pinned { .. })) {
            "Source closed. Activate a program and choose Follow program view to reconnect."
        } else {
            "Source closed. Activate a program to reconnect."
        }
        .to_owned()
    };
    // Forms open below the caret. Without a caret rectangle, they open near the top of the panel.
    let root = NodeRef::new();
    crate::widgets::dialogs::provide_anchor(root, move || {
        let caret = model
            .editor
            .get_untracked()
            .and_then(|editor| editor.caret_rect().get_untracked());
        Some(match caret {
            Some(caret) => Anchor::Item(Rect {
                x: caret.x,
                y: caret.y,
                width: caret.width,
                height: caret.height,
            }),
            None => Anchor::Area(Rect::of(root)?),
        })
    });
    let has_result = move || model.result.with(Option::is_some);
    let editing = move || model.edit.with(Option::is_some);
    view! {
        column(class = "kirin-decompiler", node_ref = root, a11y:role = Role::Region, a11y:label = "Decompiler") {
            Toolbar(model = model)
            if move || model.search_open.get() && has_result() {
                FindBar(model = model)
            }
            if move || model.source_closed.get() {
                Notice(text = Signal::derive_local(closed_notice))
            }
            if move || model.preview.with(Option::is_some) && has_result() {
                Notice(text = Signal::derive_local(move || format!(
                    "Preview: this code isn't assigned a function. Create a function at its start{} to edit it.",
                    create_key()
                )))
            }
            // The retained text stays on screen while the code refreshes and after a failed
            // refresh.
            if move || !editing() && has_result() && model.pending.get() {
                Notice(text = "Refreshing…".to_owned(), busy = true)
            }
            if move || !editing() && has_result() && !model.pending.get() && model.status.with(Option::is_some) {
                Notice(
                    text = Signal::derive_local(move || model.status.with(|s| {
                        s.as_ref().map(|s| format!("{}. Showing the previous text.", s.title())).unwrap_or_default()
                    })),
                    tone = model.status.with_untracked(|s| s.as_ref().map_or(Tone::Neutral, |s| s.tone()))
                )
            }
            if move || model.result.with(Option::is_some) {
                Code(model = model)
            } else {
                if move || model.pending.get() {
                    Loading(
                        title = "Decompiling…".to_owned(),
                        detail = Signal::derive_local(move || model.function_name().unwrap_or_default())
                    )
                } else {
                    {move || model.status.get().map(|status| view! {
                        EmptyState(
                            icon = status.icon(),
                            tone = status.tone(),
                            title = status.title().to_owned(),
                            detail = Signal::stored_local(status.detail().unwrap_or_default())
                        )
                    }.into_any_view())}
                }
            }
            if move || model.edit.with(Option::is_some) {
                EditBar(model = model)
            }
        }
    }
    .into_any_view()
}

/// Returns the items of the ⋯ menu of the panel. The items choose what the panel follows.
///
/// While an edit is open, the menu shows one disabled item that tells the user to save or cancel
/// the edit.
pub(crate) fn panel_menu(panel: PanelId) -> AnyView {
    let app = App::get();
    use crate::widgets::source_menu::SourceMenuItemsProps;
    use zgui::reactive::UnsyncCallback;
    use zgui_ui::prelude::*;
    let Some(model) = app.panels.get::<Decompiler>(panel) else {
        return view! { box() }.into_any_view();
    };
    if model.edit.with_untracked(Option::is_some) {
        return view! {
            MenuItem(disabled = Signal::stored_local(true)) {"Save or cancel the edit first"}
        }
        .into_any_view();
    }
    view! {
        SourceMenuItems(
            state = Signal::derive_local(move || model.source_state()),
            on_change = UnsyncCallback::new(move |mode| model.change_source(mode))
        )
    }
    .into_any_view()
}
