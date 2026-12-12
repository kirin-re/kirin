//! Context panel for the selection of a program view.
//!
//! The Context panel shows the selection of the program view that the panel is bound to.

mod details;

use crate::state::App;
use crate::widgets::source_menu::SourceToggleProps;
use zgui::prelude::*;
use zgui::reactive::UnsyncCallback;

use self::details::DetailsProps;
use crate::panels::sidebar::companion::Companion;
use crate::state::reactive::local_memo;

#[component]
pub fn ContextView(companion: Companion) -> impl IntoView {
    let app = App::get();
    let bound = companion.bound;
    let source = Signal::derive_local(move || bound.source_state());
    // The details are computed again when the context or the knowledge of the project changes.
    let details = local_memo(move || {
        let context = bound.retained.get()?;
        let knowledge = app.hub.knowledge(&context.program.image);
        let error = app
            .hub
            .projects
            .with(|p| p.get(&context.program.image).and_then(|s| s.failure()));
        Some(Shown {
            key: DetailsKey {
                error,
                ..DetailsKey::of(&context, knowledge.as_ref())
            },
            context,
            knowledge,
        })
    });
    view! {
        scroll(class = "kirin-context__page") {
            {move || details.with(|d| d.as_ref().map(|shown| {
                let (context, knowledge) = (shown.context.clone(), shown.knowledge.clone());
                AnyView::new(view! {
                    Details(context = context, knowledge = knowledge) {
                        SourceToggle(state = source, on_change = UnsyncCallback::new(move |mode| bound.apply(mode)))
                    }
                })
            }))}
        }
    }
}

/// Inputs of the details. The details are rebuilt only when one of these inputs changes.
///
/// The program, references, and knowledge are compared by pointer, so a new snapshot of any of them
/// counts as a change. The selection and error are compared by value.
#[derive(PartialEq)]
struct DetailsKey {
    program: usize,
    references: usize,
    selection: kirin_core::Selection,
    knowledge: Option<usize>,
    /// Error of the project. The details show it.
    error: Option<String>,
}

impl DetailsKey {
    /// Returns the key of `context` and `knowledge`. The key has no project error.
    fn of(
        context: &kirin_app::context::ProgramContext,
        knowledge: Option<&std::sync::Arc<kirin_app::knowledge::Knowledge>>,
    ) -> Self {
        Self {
            program: std::sync::Arc::as_ptr(&context.program) as usize,
            references: std::sync::Arc::as_ptr(&context.references) as usize,
            selection: context.selection.clone(),
            knowledge: knowledge.map(|k| std::sync::Arc::as_ptr(k) as usize),
            error: None,
        }
    }
}

/// Context and knowledge that the details show. Two of these are equal when their keys are equal.
struct Shown {
    key: DetailsKey,
    context: kirin_app::context::ProgramContext,
    knowledge: Option<std::sync::Arc<kirin_app::knowledge::Knowledge>>,
}

impl PartialEq for Shown {
    fn eq(&self, other: &Self) -> bool {
        self.key == other.key
    }
}
