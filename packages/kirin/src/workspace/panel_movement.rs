//! Move panel dialog.
//!
//! The Move panel dialog lets the user move a panel from the keyboard into another tab group or
//! into a new split beside another panel.

use kirin_app::navigation::PanelId;
use zdock::{Edge, Place};
use zgui::prelude::*;
use zgui_ui::prelude::*;

use crate::workspace::frame::Workspace;

/// Opens the Move panel dialog over the window of `workspace`.
///
/// If no panel is open, shows a toast instead, since there is nothing to move.
pub fn open(workspace: Workspace) {
    if workspace.dock().panels().is_empty() {
        workspace.frame.toast(
            crate::widgets::alerts::Tone::Info,
            tr!("workspace-move-no-panel"),
        );
        return;
    }
    workspace.moving.set(true);
}

/// Returns the placement labels. `apply` picks a placement by index, so their order matters.
fn placements() -> Vec<String> {
    vec![
        tr!("workspace-move-join-group"),
        tr!("workspace-move-split-left"),
        tr!("workspace-move-split-right"),
        tr!("workspace-move-split-above"),
        tr!("workspace-move-split-below"),
    ]
}

/// Appends an ordinal such as " (2)" to each label that occurs more than once.
///
/// Repeats are numbered in the order in which they appear, so the first repeat gets " (1)".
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

/// Returns the open panels and their labels, read when the form opens.
///
/// The form uses the same list for the panel to move and for the destination.
fn choices(workspace: Workspace) -> Vec<(PanelId, String)> {
    let panels: Vec<PanelId> = workspace.dock().panels();
    let labels = number(
        panels
            .iter()
            .map(|id| crate::workspace::dock_host::title(*id))
            .collect(),
    );
    panels.into_iter().zip(labels).collect()
}

/// Moves `source` to `placement` relative to `target`, or returns the reason why the move is not
/// possible.
fn apply(
    workspace: Workspace,
    source: PanelId,
    target: PanelId,
    placement: usize,
) -> Result<(), String> {
    let dock = workspace.dock();
    if !dock.contains(source) {
        return Err(tr!("workspace-move-source-closed"));
    }
    if target == source {
        return Err(tr!("workspace-move-same-panel"));
    }
    if !dock.contains(target) {
        return Err(tr!("workspace-move-destination-closed"));
    }
    let place = match placement {
        0 => Place::Group(target),
        1 => Place::Split(target, Edge::Left),
        2 => Place::Split(target, Edge::Right),
        3 => Place::Split(target, Edge::Top),
        4 => Place::Split(target, Edge::Bottom),
        _ => return Err(tr!("workspace-move-choose-placement")),
    };
    dock.move_to(source, place);
    Ok(())
}

/// Shows the Move panel dialog of the window of `workspace` while `workspace.moving` is set.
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
    let select = |value: RwSignal<String, LocalStorage>, name: String, labels: Vec<String>| {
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
    let placements = placements();
    let submit = move || {
        let index = |s: RwSignal<String, LocalStorage>| s.get_untracked().parse::<usize>().ok();
        let (Some(from), Some(to), Some(at)) =
            (index(source), index(destination), index(placement))
        else {
            return;
        };
        let picked = choices.with_value(|c| Some((c.get(from)?.0, c.get(to)?.0)));
        let Some((from, to)) = picked else {
            error.set(Some(tr!("workspace-move-destination-unavailable")));
            return;
        };
        match apply(workspace, from, to, at) {
            Ok(()) => workspace.moving.set(false),
            Err(reason) => error.set(Some(reason)),
        }
    };
    view! {
        DialogHeader { DialogTitle {{tr!("workspace-move-title")}} }
        column(class = "ki-dialog-body") {
            Field {
                FieldLabel {{tr!("workspace-move-panel")}}
                {select(source, tr!("workspace-move-panel"), labels)}
            }
            Field {
                FieldLabel {{tr!("workspace-move-destination")}}
                {select(destination, tr!("workspace-move-destination"), destinations)}
            }
            Field(invalid = Signal::derive_local(move || error.with(Option::is_some))) {
                FieldLabel {{tr!("workspace-move-placement")}}
                {select(placement, tr!("workspace-move-placement"), placements)}
                {move || error.get().map(|e| view! { FieldError {{e}} }.into_view())}
            }
        }
        DialogFooter {
            Button(variant = ButtonVariant::Outline, on:click = move |_| workspace.moving.set(false)) {{tr!("cancel")}}
            Button(on:click = move |_| submit()) {{tr!("move")}}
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
