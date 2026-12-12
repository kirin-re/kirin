//! Types window body.
//!
//! The main area of the Types window shows either the import page or the header of the selected
//! type, its notices, and its layout or C text.

use crate::widgets::alerts::{AlertStripProps, Density, Tone};
use crate::widgets::icons;
use crate::widgets::panel_state::EmptyStateProps;
use kirin_app::types::problems::problem_text;
use kirin_core::types::{Provenance, TypeKind};
use zgui::prelude::*;

use super::bar::LayoutBarProps;
use super::grid::GridProps;
use super::model::{Model, View};
#[allow(unused_imports)]
use super::{c_view::CViewProps, header::HeaderProps, import::ImportPageProps};
use crate::widgets::type_input::TypeInputProps;

/// Shows the import page while an import is open, or else the selected type.
#[component]
pub(crate) fn Main(model: Model) -> impl IntoView {
    let importing = move || model.import.with(Option::is_some);
    let has_type = move || model.selected.get().is_some() && model.current().is_some();
    view! {
        column(class = "kirin-types-main") {
            if move || importing() {
                ImportPage(model = model)
            } else {
                if move || has_type() {
                    Header(model = model)
                    Notices(model = model)
                    if move || model.view.get() == View::C {
                        CView(model = model)
                    } else {
                        LayoutBody(model = model)
                    }
                } else {
                    Nothing(model = model)
                }
            }
        }
    }
}

/// Shows the last error and then a placeholder for the empty window.
///
/// The placeholder invites the user to create a type when the table has none. Otherwise, it shows
/// that no type is selected.
#[component]
fn Nothing(model: Model) -> impl IntoView {
    let error = move || model.error.get();
    let empty = move || model.sorted.with(|s| s.is_empty());
    view! {
        if move || error().is_some() {
            AlertStrip(
                tone = Tone::Error,
                message = Signal::derive_local(move || error().unwrap_or_default()),
                density = Density::Compact
            )
        } else {}
        if move || empty() {
            EmptyState(
                icon = icons::BRACES,
                title = tr!("types-none"),
                detail = tr!("types-none-detail")
            )
        } else {
            EmptyState(icon = icons::BRACES, title = tr!("types-none-selected"))
        }
    }
}

/// Shows the error of the last edit, or the first problem of the selected type if there is no
/// error.
///
/// The notice counts the other problems of the type in parentheses.
#[component]
fn Notices(model: Model) -> impl IntoView {
    let notice = Memo::new(move |_| {
        if let Some(error) = model.error.get() {
            return Some((Tone::Error, error));
        }
        let (id, def) = model.current()?;
        let problems = model.table.with(|t| t.problems(id, &def, model.layout));
        let problem = problems.first()?;
        let text = problem_text(&problem.kind);
        let text = match problem.field.and_then(|i| def.kind.fields().get(i)) {
            Some(field) => tr!(
                "types-field-problem",
                field = field.name.as_str(),
                problem = text
            ),
            None => text,
        };
        let text = match problems.len() {
            1 => text,
            n => tr!("types-problem-and-more", problem = text, count = n - 1),
        };
        Some((Tone::Warning, text))
    });
    view! {
        if move || notice.with(|n| n.as_ref().is_some_and(|n| n.0 == Tone::Error)) {
            AlertStrip(
                tone = Tone::Error,
                message = Signal::derive_local(move || notice.with(|n| n.as_ref().map(|n| n.1.clone()).unwrap_or_default())),
                density = Density::Compact
            )
        } else {
            if move || notice.with(Option::is_some) {
                AlertStrip(
                    tone = Tone::Warning,
                    message = Signal::derive_local(move || notice.with(|n| n.as_ref().map(|n| n.1.clone()).unwrap_or_default())),
                    density = Density::Compact
                )
            } else {}
        }
    }
}

/// Body that the Layout view shows for a type of each kind.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Shape {
    Table,
    Typedef,
    Function,
    Opaque,
}

#[component]
fn LayoutBody(model: Model) -> impl IntoView {
    let shape = Memo::new(move |_| match model.current().map(|(_, def)| def.kind) {
        Some(TypeKind::Typedef(_)) => Shape::Typedef,
        Some(TypeKind::Function(_)) => Shape::Function,
        Some(TypeKind::Opaque { .. }) | None => Shape::Opaque,
        Some(_) => Shape::Table,
    });
    view! {
        column(class = "kirin-types-body") {
            if move || shape.get() == Shape::Table {
                LayoutBar(model = model)
                Grid(model = model)
                Footer(model = model)
            } else {
                if move || shape.get() == Shape::Typedef {
                    Target(model = model)
                } else {
                    text(class = "kirin-hint kirin-types-note") {
                        {move || if shape.get() == Shape::Function {
                            tr!("types-function-hint")
                        } else {
                            tr!("types-opaque-hint")
                        }}
                    }
                }
            }
        }
    }
}

/// Shows the editing hint, the provenance of the type, and its number of fields or members.
#[component]
fn Footer(model: Model) -> impl IntoView {
    let facts = move || {
        let (_, def) = model.current()?;
        let summary = match &def.kind {
            TypeKind::Enum { members, .. } => tr!("types-member-count", count = members.len()),
            kind => tr!("types-field-count", count = kind.fields().len()),
        };
        let provenance = match &def.provenance {
            Provenance::User => None,
            Provenance::Adopted(from) => Some(tr!("types-adopted-from", from = from.as_str())),
            Provenance::Imported(from) => Some(super::import::imported_from(from)),
        };
        Some((summary, provenance))
    };
    view! {
        row(class = "kirin-types-footer") {
            text(class = "kirin-types-hint kirin-ellipsis") {{tr!("types-edit-cell-hint")}}
            text(class = "kirin-types-fact") {
                {move || facts().and_then(|f| f.1).unwrap_or_default()}
            }
            text(class = "kirin-types-fact") {{move || facts().map(|f| f.0).unwrap_or_default()}}
        }
    }
}

/// Shows the target of a typedef in a type field. The field offers type names as the user types.
#[component]
fn Target(model: Model) -> impl IntoView {
    let disabled = Signal::derive_local(move || !model.ready());
    view! {
        row(class = "kirin-types-target") {
            text(class = "kirin-types-header-label") {{tr!("types-aliases")}}
            box(class = "kirin-types-target-field", on:focus_out = move |_| model.save_target()) {
            TypeInput(
                value = model.target,
                types = model.type_source(),
                layout = model.layout,
                placeholder = tr!("types-type-placeholder"),
                label = tr!("types-aliases"),
                disabled = disabled,
                on_submit = zgui::reactive::UnsyncCallback::new(move |()| model.save_target()),
                class = "kirin-types-field kirin-types-target-input"
            )
            }
        }
    }
}
