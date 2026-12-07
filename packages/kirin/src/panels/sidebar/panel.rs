//! The view of an Inventory, Context or References panel. It is rebuilt from the panel's model on every mount.

use crate::state::App;
use crate::widgets::icons;
use crate::widgets::panel_state::{EmptyStateProps, NoticeProps, Tone};
use kirin_app::navigation::PanelId;
use zgui::prelude::*;

use crate::panels::sidebar::companion::{Companion, Role};
use crate::panels::sidebar::context::ContextViewProps;
use crate::panels::sidebar::inventory::InventoryViewProps;
use crate::panels::sidebar::references::ReferencesViewProps;

/// The extra state a panel shows beside its content.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Show {
    /// Following, with no program view open.
    NoProgram,
    /// Unfollowed, and its program is not open.
    Unavailable,
    Content,
}

#[component]
pub fn CompanionPanel(id: PanelId) -> impl IntoView {
    install_stylesheet("kirin-sidebar", include_str!("sidebar.css"));
    let app = App::get();
    let companion = Companion::get(app, id)?;
    let bound = companion.bound;
    let show = crate::state::reactive::local_memo(move || {
        if bound.retained.with(Option::is_some) {
            Show::Content
        } else if bound.pinned() {
            Show::Unavailable
        } else {
            Show::NoProgram
        }
    });
    let role = companion.role.kind();
    Some(view! {
        column(class = "kirin-companion", attr:data-role = role) {
            {move || match show.get() {
                Show::NoProgram => AnyView::new(view! {
                    EmptyState(
                        icon = icons::FOLDER_OPEN,
                        title = "No program open".to_owned(),
                        detail = Signal::stored_local("Import a binary to explore its contents.".to_owned())
                    )
                }),
                Show::Unavailable => AnyView::new(view! {
                    EmptyState(
                        icon = icons::CIRCLE_ALERT,
                        tone = Tone::Warning,
                        title = "Program unavailable".to_owned(),
                        detail = Signal::stored_local("Reopen its program or choose Follow program view.".to_owned())
                    )
                }),
                Show::Content => AnyView::new(view! {
                    if move || bound.source_closed.get() {
                        Notice(text = Signal::derive_local(move || if bound.pinned() {
                            "Source closed. Activate a program and choose Follow program view to reconnect."
                        } else {
                            "Source closed. Activate a program to reconnect."
                        }.to_owned()))
                    } else {}
                    {match companion.role {
                        Role::Inventory => AnyView::new(view! { InventoryView(companion = companion) }),
                        Role::Context => AnyView::new(view! { ContextView(companion = companion) }),
                        Role::References => AnyView::new(view! { ReferencesView(companion = companion) }),
                    }}
                }),
            }}
        }
    })
}
