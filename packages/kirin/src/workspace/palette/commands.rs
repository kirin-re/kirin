//! Command palette rows.
//!
//! When the query is empty, commands run from the palette in this session come first. The other
//! commands follow in label order. Commands that cannot run right now are listed last with the
//! reason they cannot run.

use crate::state::App;
use kirin_app::commands;
use zgui::prelude::*;
use zgui::reactive::UnsyncCallback;
use zgui_ui::listbox::Listbox;
use zgui_ui::prelude::*;

use super::footer::FooterProps;
use crate::workspace::commands::availability;
use crate::workspace::dock::workspaces::Workspaces;
use crate::workspace::frame::Frame;

/// Command row as the palette lists it.
#[derive(Clone)]
struct Row {
    id: String,
    label: String,
    description: String,
    key: Option<String>,
    reason: Option<String>,
}

fn rows(frame: Frame) -> Vec<Row> {
    let app = App::get();
    let Some(workspace) = Workspaces::get().workspace_untracked(frame.main) else {
        return Vec::new();
    };
    let here = frame.handle();
    let mut rows: Vec<Row> = app
        .commands
        .all()
        .into_iter()
        .filter(|c| c.id != commands::COMMANDS.id && availability::applies(workspace, &c.id))
        .map(|command| Row {
            label: availability::label(workspace, &command.id),
            description: command.description(),
            key: app.keymap.label(&command.id),
            reason: availability::reason(workspace, &command.id, here.clone()),
            id: command.id.into_owned(),
        })
        .collect();
    rows.sort_by_key(|row| row.label.to_lowercase());
    rows
}

#[component]
pub fn Commands(frame: Frame) -> impl IntoView {
    let rows = StoredValue::new_local(rows(frame));
    let recent = App::get().commands.recent.get_untracked();
    view! {
        CommandInput(placeholder = tr!("palette-command-placeholder"), label = tr!("palette-command-input"))
        Groups(frame = frame, rows = rows.get_value(), recent = recent)
        Counted(rows = rows.get_value())
    }
}

/// Shows the footer with the number of matching commands that can run.
#[component]
fn Counted(rows: Vec<Row>) -> impl IntoView {
    let listbox = Listbox::current();
    let texts: Vec<String> = rows
        .iter()
        .filter(|row| row.reason.is_none())
        .map(|row| search_text(row).to_lowercase())
        .collect();
    let count = Signal::derive_local(move || {
        let query = listbox
            .map(|l| l.filter())
            .unwrap_or_default()
            .trim()
            .to_lowercase();
        texts.iter().filter(|text| text.contains(&query)).count()
    });
    view! { Footer(find = false, count = count) }
}

/// Returns the text that the search matches for a row. It contains the label, ID, description, and
/// key.
fn search_text(row: &Row) -> String {
    format!(
        "{} {} {} {}",
        row.label,
        row.id,
        row.description,
        row.key.clone().unwrap_or_default()
    )
}

#[component]
fn Groups(frame: Frame, rows: Vec<Row>, recent: Vec<String>) -> impl IntoView {
    let listbox = Listbox::current();
    let empty = Memo::new(move |_| listbox.is_none_or(|l| l.filter().trim().is_empty()));
    let rows = StoredValue::new_local(rows);
    let recent = StoredValue::new_local(recent);
    let build = move |empty: bool| {
        let (mut first, mut rest, mut unavailable) = (Vec::new(), Vec::new(), Vec::new());
        rows.with_value(|rows| {
            for row in rows {
                if row.reason.is_some() {
                    unavailable.push(row.clone());
                } else if empty && recent.with_value(|r| r.contains(&row.id)) {
                    first.push(row.clone());
                } else {
                    rest.push(row.clone());
                }
            }
        });
        recent.with_value(|recent| {
            first.sort_by_key(|row| recent.iter().position(|id| *id == row.id));
        });
        let group = |label: String, rows: Vec<Row>| {
            (!rows.is_empty()).then(|| {
                let items = rows
                    .into_iter()
                    .map(|row| view! { Item(frame = frame, row = row) }.into_view())
                    .collect::<Vec<_>>();
                view! { CommandGroup(label = label) {{items}} }.into_view()
            })
        };
        view! {
            {group(tr!("palette-recently-used"), first)}
            {group(if empty { tr!("palette-all-commands") } else { tr!("palette-commands") }, rest)}
            {group(tr!("palette-unavailable-now"), unavailable)}
        }
    };
    view! {
        CommandList(label = tr!("palette-commands"), class = "kirin-command-list") {
            {move || build(empty.get())}
            CommandEmpty {{tr!("palette-no-command-matches")}}
        }
    }
}

#[component]
fn Item(frame: Frame, row: Row) -> impl IntoView {
    let id = row.id.clone();
    let text = search_text(&row);
    let disabled = row.reason.is_some();
    let detail = row
        .reason
        .clone()
        .unwrap_or_else(|| row.description.clone());
    let key = row.key.clone().filter(|_| !disabled);
    let select = UnsyncCallback::new(move |()| {
        let app = App::get();
        app.commands.recent.update(|recent| {
            recent.retain(|r| *r != id);
            recent.insert(0, id.clone());
            recent.truncate(5);
        });
        frame.palette.set(None);
        crate::workspace::commands::dispatch::run(frame, &id);
    });
    view! {
        CommandItem(value = row.id.clone(), text = text, disabled = disabled, on_select = select) {
            text(class = "kirin-command__label") {{row.label.clone()}}
            text(class = "kirin-command__detail kirin-ellipsis") {{detail.clone()}}
            {key.clone().map(|key| view! { Kbd(class = "kirin-command__key") {{key}} }.into_view())}
        }
    }
}
