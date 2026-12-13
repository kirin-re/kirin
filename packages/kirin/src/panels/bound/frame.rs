//! Frame around the view of a bound panel.
//!
//! The dock mounts a new view whenever the panel moves. The view reads the model of the panel.

use std::rc::Rc;

use crate::state::panels::PanelKind;
use crate::widgets::icons;
use crate::widgets::panel_state::{EmptyStateProps, NoticeProps, Tone};
use zgui::prelude::*;

use super::binding::Bound;
/// State that a panel shows instead of its content.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Show {
    /// The panel follows the active view, but no program view is open.
    NoProgram,
    /// The panel does not follow the active view, and its program is not open.
    Unavailable,
    Content,
}

/// Shows the content of a bound panel, or the state that replaces it while the panel has no context.
///
/// `kind` is set as the `data-kind` attribute of the frame so that the stylesheet of the kind can
/// pad it.
#[component]
pub fn BoundFrame(
    kind: PanelKind,
    bound: Bound,
    content: Rc<dyn Fn() -> AnyView>,
) -> impl IntoView {
    install_stylesheet("kirin-bound", include_str!("bound.css"));
    let show = crate::state::reactive::local_memo(move || {
        if bound.retained.with(Option::is_some) {
            Show::Content
        } else if bound.pinned() {
            Show::Unavailable
        } else {
            Show::NoProgram
        }
    });
    view! {
        column(class = "kirin-bound", attr:data-kind = kind) {
            {move || match show.get() {
                Show::NoProgram => AnyView::new(view! {
                    EmptyState(
                        icon = icons::FOLDER_OPEN,
                        title = tr!("panels-no-program-open"),
                        detail = Signal::stored_local(tr!("panels-no-program-open-detail"))
                    )
                }),
                Show::Unavailable => AnyView::new(view! {
                    EmptyState(
                        icon = icons::CIRCLE_ALERT,
                        tone = Tone::Warning,
                        title = tr!("program-unavailable"),
                        detail = Signal::stored_local(tr!("panels-program-unavailable-detail"))
                    )
                }),
                Show::Content => AnyView::new(view! {
                    if move || bound.source_closed.get() {
                        Notice(text = Signal::derive_local(move || if bound.pinned() {
                            tr!("panels-followed-view-closed-follow")
                        } else {
                            tr!("panels-followed-view-closed")
                        }))
                    } else {}
                    {content()}
                }),
            }}
        }
    }
}
