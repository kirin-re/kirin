//! The Context panel, which describes what the followed view has selected in a Details tab and a
//! References tab.

mod details;

use crate::state::App;
use crate::widgets::controls::SwitchPillProps;
use crate::widgets::source_menu::SourceToggleProps;
use zgui::prelude::*;
use zgui::reactive::{RenderEffect, UnsyncCallback};
use zgui_ui::prelude::*;

use self::details::DetailsProps;
use crate::panels::sidebar::actions;
use crate::panels::sidebar::companion::Companion;
use crate::state::reactive::local_memo;
use crate::windows::references::ReferenceTableViewProps;

#[component]
pub fn ContextView(companion: Companion) -> impl IntoView {
    let app = App::get();
    let bound = companion.bound;
    let table = companion
        .references
        .expect("the Context panel has a references table");
    let tab = Binding::controlled(
        Signal::derive_local(move || {
            if companion.references_tab.get() {
                "references"
            } else {
                "details"
            }
            .to_owned()
        }),
        move |value: String| companion.references_tab.set(value == "references"),
    );
    // A tab shows on the press; the click after it changes nothing more.
    let press_tab = move |ev: &mut EventCx<'_, events::PointerDown>, references: bool| {
        if ev.button == Some(PointerButton::Primary) {
            companion.references_tab.set(references);
        }
    };
    let count = local_memo(move || {
        bound.retained.with(|c| {
            c.as_ref().map_or(0, |c| {
                let address = c.address();
                c.references.incoming_item(&c.program, address).len()
                    + c.references.outgoing(address).len()
            })
        })
    });
    // The References tab follows the selection while it shows.
    let follow = RenderEffect::new(move |_| {
        if !companion.references_tab.get() {
            return;
        }
        // Knowledge edits rebuild the rows too.
        app.hub.projects.track();
        if let Some(context) = bound.retained.get() {
            let address = context.address();
            table.show(context, address);
        }
    });
    on_cleanup_local(move || drop(follow));
    let activate = UnsyncCallback::new(move |address: u64| {
        if bound.source_closed.get_untracked() {
            return;
        }
        if let Some(context) = bound.context() {
            actions::go(app, &context, address, false);
        }
    });
    let source = Signal::derive_local(move || bound.source_state());
    // The details follow the context and the project's knowledge.
    let details = local_memo(move || {
        let context = bound.retained.get()?;
        let knowledge = app.hub.knowledge(&context.program.image);
        let error = app
            .hub
            .projects
            .with(|p| p.get(&context.program.image).and_then(|s| s.error.clone()));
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
        row(class = "kirin-companion__bar") {
            Tabs(value = tab, class = "kirin-context__tabs", label = "Context") {
                TabsList(class = "kirin-view-switch") {
                    SwitchPill(index = Signal::derive_local(move || usize::from(companion.references_tab.get())))
                    TabsTrigger(
                        value = "details",
                        a11y:label = "Selection details",
                        on:pointer_down = move |ev| press_tab(ev, false)
                    ) {"Details"}
                    TabsTrigger(
                        value = "references",
                        a11y:label = "Selection references",
                        on:pointer_down = move |ev| press_tab(ev, true)
                    ) {
                        {move || format!("References ({})", count.get())}
                    }
                }
            }
            SourceToggle(state = source, on_change = UnsyncCallback::new(move |mode| bound.apply(mode)))
        }
        {move || if companion.references_tab.get() {
            AnyView::new(view! {
                box(class = "kirin-context__references") {
                    ReferenceTableView(model = table, on_activate = activate)
                }
            })
        } else {
            AnyView::new(view! {
                scroll(class = "kirin-context__page") {
                    {move || details.with(|d| d.as_ref().map(|shown| {
                        let (context, knowledge) = (shown.context.clone(), shown.knowledge.clone());
                        AnyView::new(view! { Details(context = context, knowledge = knowledge) })
                    }))}
                }
            })
        }}
    }
}

/// The inputs the details show, compared by identity.
///
/// These are the program, references, selection and knowledge.
#[derive(PartialEq)]
struct DetailsKey {
    program: usize,
    references: usize,
    selection: kirin_core::Selection,
    knowledge: Option<usize>,
    /// The project's error, which the details show.
    error: Option<String>,
}

impl DetailsKey {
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

/// The details' inputs, equal when their key is.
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
