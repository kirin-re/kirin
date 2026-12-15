//! Anchored popover for choosing one of several outgoing targets from an address.

use kirin_app::context::ProgramContext;
use kirin_app::navigation::PanelId;
use kirin_app::reference_listing::{self, Row};
use zgui::prelude::*;
use zgui::reactive::UnsyncCallback;
use zgui_ui::prelude::*;

use crate::widgets::popover::{PopoverHandle, show_popover};

/// Width of the target picker popover in CSS pixels.
const POPOVER_WIDTH: f32 = 380.0;

/// Opens an anchored popover listing the outgoing targets of `context`'s selected address.
pub fn show(context: ProgramContext) {
    let address = context.address();
    let document = crate::project::knowledge::snapshot(&context.program.image);
    let rows = reference_listing::rows(
        &context.program,
        &context.references,
        address,
        true,
        document.as_deref(),
    );
    if rows.is_empty() {
        return;
    }
    let source = context.source;
    show_popover(None, POPOVER_WIDTH, move || {
        view! { TargetPicker(source = source, rows = rows) }
    });
}

/// Formats the primary label and secondary detail line for one target row.
fn format_row(row: &Row) -> (String, Option<String>) {
    let address = if row.mapped {
        format!("{:#x}", row.address)
    } else {
        tr!(
            "references-address-unmapped",
            address = format!("{:#x}", row.address),
        )
    };
    if row.symbol.is_empty() {
        let detail = (!row.instruction.is_empty()).then(|| row.instruction.clone());
        (address, detail)
    } else {
        let detail = if row.instruction.is_empty() {
            address
        } else {
            format!("{address} · {}", row.instruction)
        };
        (row.symbol.clone(), Some(detail))
    }
}

#[component]
fn TargetPicker(source: PanelId, rows: Vec<Row>) -> impl IntoView {
    install_stylesheet(
        "kirin-search-popover",
        include_str!("../../widgets/search_popover.css"),
    );
    let form = PopoverHandle::current();
    let items = StoredValue::new_local(rows.into_iter().enumerate().collect::<Vec<_>>());
    view! {
        box(class = "kirin-search-popover") {
            Command {
                CommandInput(
                    placeholder = tr!("listing-follow-target-filter"),
                    label = tr!("listing-follow-target-title"),
                )
                CommandList(class = "kirin-search-popover-list") {
                    CommandEmpty { {tr!("listing-follow-target-empty")} }
                    for item in move || items.get_value(), key = |item: &(usize, Row)| item.0 {
                        TargetRow(source = source, row = item.1, form = form)
                    }
                }
            }
        }
    }
}

#[component]
fn TargetRow(source: PanelId, row: Row, form: Option<PopoverHandle>) -> impl IntoView {
    let (label, detail) = format_row(&row);
    let text = row.search_text();
    let target = row.address;
    let mapped = row.mapped;
    let kind = row.kind;
    view! {
        CommandItem(
            value = format!("{target:#x}"),
            text = text,
            disabled = !mapped,
            on_select = UnsyncCallback::new(move |()| {
                if let Some(form) = form {
                    form.close();
                }
                crate::panels::program::navigate(source, target);
            }),
        ) {
            row(class = "kirin-search-popover-row") {
                column(class = "kirin-search-popover-text") {
                    text(class = "kirin-search-popover-label kirin-ellipsis") {{label.clone()}}
                    {detail.clone().map(|detail| AnyView::new(view! {
                        text(class = "kirin-search-popover-detail kirin-ellipsis") {{detail}}
                    }))}
                }
                text(class = "kirin-search-popover-detail") {{kind.clone()}}
            }
        }
    }
}
