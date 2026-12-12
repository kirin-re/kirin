//! Form styles and parts.
//!
//! This module installs the stylesheet of the forms and provides the parts that every form uses: a
//! labelled field, a labelled row, and a hint.

use zgui::prelude::*;

const SHEET: &str = include_str!("forms.css");

/// Installs the stylesheet of the forms in the current window.
pub fn install() {
    install_stylesheet("kirin-forms", SHEET);
}

/// Shows a field with its label above it.
#[component]
pub fn Labelled(#[prop(into)] label: String, children: Children) -> impl IntoView {
    view! {
        column(class = "kirin-field") {
            text(class = "kirin-field__label") {{label}}
            {children.into_view_once()}
        }
    }
}

/// Shows a row with its label beside the control.
#[component]
pub fn FormRow(#[prop(into)] label: String, children: Children) -> impl IntoView {
    view! {
        row(class = "kirin-form-row") {
            text(class = "kirin-form-row__label") {{label}}
            row(class = "kirin-form-row__value") {
                {children.into_view_once()}
            }
        }
    }
}

/// Shows muted explanatory text under a field.
#[component]
pub fn Hint(#[prop(into)] text: Signal<String, LocalStorage>) -> impl IntoView {
    view! { text(class = "kirin-hint") {{move || text.get()}} }
}
