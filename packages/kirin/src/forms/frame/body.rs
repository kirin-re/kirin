//! Form body and footer.
//!
//! Below its title bar, a form has a scrolling body and a footer of buttons.

use zgui::prelude::*;

/// Shows the fields of the form. The body scrolls when the window is too small for them.
#[component]
pub fn FormBody(children: Children) -> impl IntoView {
    view! {
        scroll(class = "kirin-form__scroll") {
            column(class = "kirin-form__body") {
                {children.into_view_once()}
            }
        }
    }
}

/// Shows the buttons along the bottom of a form at the end of the row.
///
/// The optional `start` content appears at the start of the row, before the buttons.
#[component]
pub fn FormFooter(#[prop(optional)] start: Option<Children>, children: Children) -> impl IntoView {
    view! {
        row(class = "kirin-form__footer") {
            row(class = "kirin-form__footer-start") {
                {start.map(|start| start.into_view_once())}
            }
            {children.into_view_once()}
        }
    }
}
