//! The Move panel… dialog, which moves a panel from the keyboard into another tab group or a new
//! split beside a group.

use crate::state::App;
use kirin_app::navigation::PanelId;
use kirin_dock::{Edge, Place};
use zgui::prelude::*;
use zgui_ui::prelude::*;

use crate::workspace::frame::Workspace;

/// Returns how many panels the dock of `workspace` holds. These are the panels Move panel… can
/// move.
pub fn movable_panel_count(workspace: Workspace) -> usize {
    workspace.dock().panels().len()
}

/// Opens the Move panel dialog over `workspace`'s window.
pub fn open(workspace: Workspace) {
    if workspace.dock().panels().is_empty() {
        workspace.frame.toast(
            crate::widgets::alerts::Tone::Info,
            "Open a panel before moving it.",
        );
        return;
    }
    workspace.moving.set(true);
}

const PLACEMENTS: [&str; 5] = [
    "Join tab group",
    "Split left",
    "Split right",
    "Split above",
    "Split below",
];

/// Numbers repeated labels "(1)", "(2)" and on.
fn number(labels: Vec<String>) -> Vec<String> {
    let mut counts = std::collections::BTreeMap::new();
    for label in &labels {
        *counts.entry(label.clone()).or_insert(0) += 1;
    }
    let mut seen = std::collections::BTreeMap::new();
    labels
        .into_iter()
        .map(|label| {
            if counts[&label] > 1 {
                let ordinal = seen.entry(label.clone()).or_insert(0);
                *ordinal += 1;
                format!("{label} ({ordinal})")
            } else {
                label
            }
        })
        .collect()
}

/// Returns the panels the form offers, each with its label, read when it opens.
///
/// The same list serves as the panels to move and as the destinations.
fn choices(workspace: Workspace) -> Vec<(PanelId, String)> {
    let app = App::get();
    let panels: Vec<PanelId> = workspace.dock().panels();
    let labels = number(
        panels
            .iter()
            .map(|id| crate::workspace::dock_host::title(app, *id))
            .collect(),
    );
    panels.into_iter().zip(labels).collect()
}

/// Carries out a move, or returns the reason it is not possible.
fn apply(
    workspace: Workspace,
    source: PanelId,
    target: PanelId,
    placement: usize,
) -> Result<(), &'static str> {
    let dock = workspace.dock();
    if !dock.contains(source) {
        return Err("The source panel has closed. Reopen Move panel.");
    }
    if target == source {
        return Err("Choose a different destination panel.");
    }
    if !dock.contains(target) {
        return Err("The destination has closed. Reopen Move panel.");
    }
    let place = match placement {
        0 => Place::Group(target),
        1 => Place::Split(target, Edge::Left),
        2 => Place::Split(target, Edge::Right),
        3 => Place::Split(target, Edge::Top),
        4 => Place::Split(target, Edge::Bottom),
        _ => return Err("Choose a placement."),
    };
    dock.move_to(source, place);
    Ok(())
}

/// Shows the Move panel dialog of `workspace`'s window, while it is open.
#[component]
pub fn MovePanelDialog(workspace: Workspace) -> impl IntoView {
    let open = Binding::controlled(
        Signal::derive_local(move || workspace.moving.get()),
        move |open: bool| workspace.moving.set(open),
    );
    view! {
        Dialog(open = open) {
            DialogContent(class = "ki-dialog-narrow", dismiss_on_outside_press = false) {
                {move || workspace.moving.get().then(|| view! { MoveForm(workspace = workspace) }.into_view())}
            }
        }
    }
}

#[component]
fn MoveForm(workspace: Workspace) -> impl IntoView {
    let choices = choices(workspace);
    let focused = workspace
        .dock()
        .focused()
        .and_then(|f| choices.iter().position(|(id, _)| *id == f))
        .unwrap_or(0);
    let source = RwSignal::new_local(focused.to_string());
    let destination = RwSignal::new_local(if focused == 0 { "1" } else { "0" }.to_owned());
    let placement = RwSignal::new_local("0".to_owned());
    let error = RwSignal::new_local(None::<String>);
    let choices = StoredValue::new_local(choices);
    let select = |value: RwSignal<String, LocalStorage>,
                  name: &'static str,
                  labels: Vec<String>| {
        let items = move || {
            labels
                .iter()
                .enumerate()
                .map(|(index, label)| {
                    let label = label.clone();
                    view! { SelectItem(value = index.to_string()) {{label.clone()}} }.into_view()
                })
                .collect::<Vec<_>>()
        };
        view! {
            Select(value = value) {
                SelectTrigger(label = name) {SelectValue()}
                SelectContent {{items()}}
            }
        }
    };
    let labels: Vec<String> = choices.with_value(|c| c.iter().map(|(_, l)| l.clone()).collect());
    let destinations = labels.clone();
    let placements: Vec<String> = PLACEMENTS.iter().map(|s| (*s).to_owned()).collect();
    let submit = move || {
        let index = |s: RwSignal<String, LocalStorage>| s.get_untracked().parse::<usize>().ok();
        let (Some(from), Some(to), Some(at)) =
            (index(source), index(destination), index(placement))
        else {
            return;
        };
        let picked = choices.with_value(|c| Some((c.get(from)?.0, c.get(to)?.0)));
        let Some((from, to)) = picked else {
            error.set(Some("Destination unavailable.".into()));
            return;
        };
        match apply(workspace, from, to, at) {
            Ok(()) => workspace.moving.set(false),
            Err(reason) => error.set(Some(reason.into())),
        }
    };
    view! {
        DialogHeader { DialogTitle {"Move panel"} }
        column(class = "ki-dialog-body") {
            Field {
                FieldLabel {"Panel to move"}
                {select(source, "Panel to move", labels)}
            }
            Field {
                FieldLabel {"Destination"}
                {select(destination, "Destination", destinations)}
            }
            Field(invalid = Signal::derive_local(move || error.with(Option::is_some))) {
                FieldLabel {"Placement"}
                {select(placement, "Placement", placements)}
                {move || error.get().map(|e| view! { FieldError {{e}} }.into_view())}
            }
        }
        DialogFooter {
            Button(variant = ButtonVariant::Outline, on:click = move |_| workspace.moving.set(false)) {"Cancel"}
            Button(on:click = move |_| submit()) {"Move"}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::number;

    #[test]
    fn repeated_labels_are_numbered() {
        let numbered = number(vec!["a".into(), "b".into(), "a".into()]);
        assert_eq!(numbered, ["a (1)", "b", "a (2)"]);
    }
}
