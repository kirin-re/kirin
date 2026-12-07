//! The Move panel… dialog, which moves a panel from the keyboard into another tab group, a new
//! split beside a group, or an empty dock area.

use crate::state::App;
use kirin_app::navigation::PanelId;
use kirin_dock::{Edge, Place, Region, Side};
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

#[derive(Clone, Copy, PartialEq, Debug)]
enum Destination {
    Panel(PanelId),
    Empty(Region),
}

const PLACEMENTS: [&str; 5] = [
    "Join tab group",
    "Split left",
    "Split right",
    "Split above",
    "Split below",
];

fn area_label(region: Region) -> &'static str {
    match region {
        Region::Center => "Center",
        Region::Side(Side::Left) => "Left",
        Region::Side(Side::Right) => "Right",
        Region::Side(Side::Bottom) => "Bottom",
    }
}

fn empty_label(region: Region) -> &'static str {
    match region {
        Region::Center => "Center workspace (empty)",
        Region::Side(Side::Left) => "Left sidebar (empty)",
        Region::Side(Side::Right) => "Right sidebar (empty)",
        Region::Side(Side::Bottom) => "Bottom dock (empty)",
    }
}

/// Labels "{area} · {title}", with "(2)" and on for repeats.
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

/// The choices the form offers, read when it opens.
#[derive(Clone)]
struct Choices {
    panels: Vec<(PanelId, String)>,
    targets: Vec<(Destination, String)>,
}

fn choices(workspace: Workspace) -> Choices {
    let app = App::get();
    let dock = workspace.dock();
    let panels: Vec<PanelId> = dock.panels();
    let labels = number(
        panels
            .iter()
            .map(|id| {
                let area = dock.region_of(*id).map_or("Center", area_label);
                format!("{area} · {}", crate::workspace::dock_host::title(app, *id))
            })
            .collect(),
    );
    let panels: Vec<(PanelId, String)> = panels.into_iter().zip(labels).collect();
    let mut targets: Vec<(Destination, String)> = panels
        .iter()
        .map(|(id, label)| (Destination::Panel(*id), label.clone()))
        .collect();
    for region in Region::ALL {
        if !dock
            .panels()
            .iter()
            .any(|p| dock.region_of(*p) == Some(region))
        {
            targets.push((Destination::Empty(region), empty_label(region).into()));
        }
    }
    Choices { panels, targets }
}

/// Carries out a move, or returns the reason it is not possible.
fn apply(
    workspace: Workspace,
    source: PanelId,
    destination: Destination,
    placement: usize,
) -> Result<(), &'static str> {
    let dock = workspace.dock();
    if !dock.contains(source) {
        return Err("The source panel has closed. Reopen Move panel.");
    }
    let place = match destination {
        Destination::Panel(target) if target == source => {
            return Err("Choose a different destination panel.");
        }
        Destination::Panel(target) => {
            if !dock.contains(target) {
                return Err("The destination has closed. Reopen Move panel.");
            }
            match placement {
                0 => Place::Group(target),
                1 => Place::Split(target, Edge::Left),
                2 => Place::Split(target, Edge::Right),
                3 => Place::Split(target, Edge::Top),
                4 => Place::Split(target, Edge::Bottom),
                _ => return Err("Choose a placement."),
            }
        }
        Destination::Empty(region) => {
            if placement != 0 {
                return Err("Choose Join tab group when moving into an empty area.");
            }
            if dock
                .panels()
                .iter()
                .any(|p| dock.region_of(*p) == Some(region))
            {
                return Err("The destination is no longer empty. Reopen Move panel.");
            }
            match region {
                Region::Center => Place::Center,
                Region::Side(side) => Place::Side(side),
            }
        }
    };
    dock.move_to(source, place);
    if let Place::Side(side) = place {
        dock.set_side_open(side, true);
    }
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
        .and_then(|f| choices.panels.iter().position(|(id, _)| *id == f))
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
    let panel_labels: Vec<String> =
        choices.with_value(|c| c.panels.iter().map(|(_, l)| l.clone()).collect());
    let target_labels: Vec<String> =
        choices.with_value(|c| c.targets.iter().map(|(_, l)| l.clone()).collect());
    let placements: Vec<String> = PLACEMENTS.iter().map(|s| (*s).to_owned()).collect();
    let submit = move || {
        let index = |s: RwSignal<String, LocalStorage>| s.get_untracked().parse::<usize>().ok();
        let (Some(from), Some(to), Some(at)) =
            (index(source), index(destination), index(placement))
        else {
            return;
        };
        let picked = choices.with_value(|c| Some((c.panels.get(from)?.0, c.targets.get(to)?.0)));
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
                {select(source, "Panel to move", panel_labels)}
            }
            Field {
                FieldLabel {"Destination"}
                {select(destination, "Destination", target_labels)}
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
        let numbered = number(vec![
            "Center · a".into(),
            "Left · b".into(),
            "Center · a".into(),
        ]);
        assert_eq!(numbered, ["Center · a (1)", "Left · b", "Center · a (2)"]);
    }
}
