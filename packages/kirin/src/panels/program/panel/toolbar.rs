//! Toolbar for a program view.
//!
//! Contains Back and Forward, the cursor-location breadcrumb, a decoding spinner, analysis notes,
//! and the Linear/Graph switch.
//!
//! The toolbar never shrinks. Pressing a button returns focus to the view so that view shortcuts
//! keep working.

use crate::state::App;
use crate::state::keys::Scopes;
use crate::widgets::icons;
use kirin_app::analysis::messages::note_text;
use kirin_app::commands;
use kirin_app::navigation::Presentation;
use kirin_app::pcode::Representation;
use zgui::prelude::*;
use zgui::reactive::UnsyncCallback;
use zgui_ui::prelude::*;

use crate::panels::program::model::ProgramModel;
use crate::widgets::IconProps;
use crate::widgets::controls::{SwitchPillProps, ToolButtonProps};
use crate::widgets::warnings::WarningsButtonProps;

/// Returns "label (key)", or the label alone when the command has no key.
fn with_key(label: String, key: Option<String>) -> String {
    match key {
        Some(key) => tr!("label-with-shortcut", label = label, shortcut = key),
        None => label,
    }
}

#[component]
fn HistoryButton(model: ProgramModel, back: bool) -> impl IntoView {
    let app = App::get();
    let (label, command, icon) = if back {
        (
            tr!("listing-previous-location"),
            &commands::BACK.id,
            icons::CHEVRON_LEFT,
        )
    } else {
        (
            tr!("listing-next-location"),
            &commands::FORWARD.id,
            icons::CHEVRON_RIGHT,
        )
    };
    let disabled = move || {
        model.view.with(|v| {
            if back {
                !v.navigation.can_go_back()
            } else {
                !v.navigation.can_go_forward()
            }
        })
    };
    view! {
        ToolButton(
            icon = icon,
            label = label.clone(),
            tooltip = Signal::derive_local(move || with_key(label.clone(), app.keymap.label(command))),
            disabled = Signal::derive_local(disabled),
            on_click = UnsyncCallback::new(move |()| {
                model.history(back);
                model.focus();
            })
        )
    }
}

// `view!`'s `if` and `for` take a closure expression, even around a named closure.
#[allow(clippy::redundant_closure)]
#[component]
pub fn Toolbar(model: ProgramModel, node: NodeRef) -> impl IntoView {
    let app = App::get();
    let breadcrumb = move || {
        let program = model.program.get();
        let selected = model.selection.with(|s| s.location().virtual_address);
        let knowledge = app.hub.knowledge(&program.image);
        match program.function_at(selected) {
            Some(function) => {
                kirin_app::symbols::name(&program, knowledge.as_deref(), function.start)
                    .unwrap_or(&function.name)
                    .to_owned()
            }
            None => format!("{}:0x{selected:x}", program.address_space),
        }
    };
    let decoding = move || {
        let image = model.program.with(|p| p.image.clone());
        let pcode = model.representation.get() == Representation::Pcode;
        app.hub.decoding.with(|d| d.contains(&image))
            || (pcode && app.hub.pcode_decoding.with(|d| d.contains(&image)))
    };
    // The graph needs decoded control flow at the cursor.
    let graph_available = Memo::new(move |_| {
        let program = model.program.get();
        let selected = model.selection.with(|s| s.location().virtual_address);
        program
            .function_at(selected)
            .is_some_and(|f| !f.blocks.is_empty())
    });
    let presentation = Binding::controlled(
        Signal::derive_local(move || match model.presentation.get() {
            Presentation::Graph => "graph".to_owned(),
            _ => "linear".to_owned(),
        }),
        move |next: String| {
            let mode = match next.as_str() {
                "graph" => Presentation::Graph,
                "linear" => Presentation::Linear,
                _ => return,
            };
            model.change_presentation(mode);
            model.focus();
        },
    );
    // Act on pointer press (like the menubar) so that the following click changes nothing.
    let press = move |ev: &mut EventCx<'_, events::PointerDown>, mode: Presentation| {
        if ev.button != Some(PointerButton::Primary)
            || mode == Presentation::Graph && !graph_available.get_untracked()
        {
            return;
        }
        model.change_presentation(mode);
        model.focus();
    };
    let key = move || app.keymap.label(&commands::TOGGLE_GRAPH.id);
    let graph_tip = move || {
        if graph_available.get() {
            with_key(tr!("listing-show-graph"), key())
        } else {
            tr!("listing-no-control-flow")
        }
    };
    view! {
        row(
            node_ref = node,
            class = "kirin-toolbar kl-toolbar",
            attr:data-key-context = "ProgramControls",
            on:key_down = move |ev| {
                // Without the Program scope, a workspace binding still runs. A key bound only in
                // the Program scope stops here, because otherwise the key would type into or press
                // the controls.
                let chords = crate::state::keys::chords(ev);
                let workspace = Scopes { workspace: true, program: false };
                let program = Scopes { workspace: true, program: true };
                if app.keymap.resolve(&chords, workspace).is_none()
                    && app.keymap.resolve(&chords, program).is_some()
                {
                    ev.stop_propagation();
                }
            }
        ) {
            HistoryButton(model = model, back = true)
            HistoryButton(model = model, back = false)
            text(class = "kl-breadcrumb kirin-ellipsis") {{breadcrumb}}
            if move || decoding() {
                Tooltip {
                    TooltipTrigger(class = "kl-toolbar-spinner") {
                        Spinner(label = tr!("listing-decoding-functions"))
                    }
                    TooltipContent {{tr!("listing-decoding-functions")}}
                }
            }
            WarningsButton(
                title = tr!("listing-analysis-notes"),
                description = tr!("listing-analysis-notes-description"),
                count = Signal::derive_local(move || model.notes.with(|n| n.len())),
                line = std::rc::Rc::new(move |index: usize| {
                    model.notes.with(|n| n.list().get(index).map(note_text).unwrap_or_default())
                })
            )
            Tooltip {
                TooltipTrigger {
                    DropdownMenu {
                        DropdownMenuTrigger(
                            variant = ButtonVariant::Ghost,
                            size = ButtonSize::Sm
                        ) {
                            text {{move || match model.representation.get() {
                                Representation::Assembly => tr!("listing-rep-assembly"),
                                Representation::Pcode => tr!("listing-rep-pcode"),
                            }}}
                            Icon(icon = icons::CHEVRON_DOWN)
                        }
                        DropdownMenuContent {
                            MenuCheckboxItem(
                                checked = Binding::controlled(
                                    Signal::derive_local(move || model.representation.get() == Representation::Assembly),
                                    move |_| {
                                        model.representation.set(Representation::Assembly);
                                        model.focus();
                                    }
                                )
                            ) {{tr!("listing-rep-assembly")}}
                            MenuCheckboxItem(
                                checked = Binding::controlled(
                                    Signal::derive_local(move || model.representation.get() == Representation::Pcode),
                                    move |_| {
                                        model.representation.set(Representation::Pcode);
                                        model.focus();
                                    }
                                )
                            ) {{tr!("listing-rep-pcode")}}
                        }
                    }
                }
                TooltipContent {{tr!("listing-representation-tooltip")}}
            }
            Tabs(value = presentation, label = tr!("listing-presentation"), class = "kl-presentation") {
                TabsList(class = "kirin-view-switch") {
                    SwitchPill(index = Signal::derive_local(move || usize::from(model.presentation.get() == Presentation::Graph)))
                    Tooltip {
                        TooltipTrigger {
                            TabsTrigger(
                                value = "linear",
                                on:pointer_down = move |ev| press(ev, Presentation::Linear)
                            ) {{tr!("listing-linear")}}
                        }
                        TooltipContent {{move || with_key(tr!("listing-show-linear"), key())}}
                    }
                    Tooltip {
                        TooltipTrigger {
                            TabsTrigger(
                                value = "graph",
                                disabled = Signal::derive_local(move || !graph_available.get()),
                                on:pointer_down = move |ev| press(ev, Presentation::Graph)
                            ) {{tr!("listing-graph")}}
                        }
                        TooltipContent {{graph_tip}}
                    }
                }
            }
        }
    }
}
