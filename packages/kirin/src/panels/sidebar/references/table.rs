//! References table for one address.
//!
//! The references table lists the references of one address. It can be filtered and sorted.
//!
//! The table is compact in the References panel and full width in the Follow target window.

use std::rc::Rc;
use std::sync::Arc;

use crate::widgets::icons;
use kirin_app::context::ProgramContext;
use kirin_app::reference_listing;
use kirin_core::program::ReferenceKind;
use zgui::prelude::*;
use zgui::reactive::{RenderEffect, UnsyncCallback};

use super::rows::Rows;
use crate::widgets::assembly::AssemblyProps;
use crate::widgets::filter::FilterProps;
use crate::widgets::table::{Column, TableProps, TableState};

/// State of the table. The panel or window that shows the table keeps it.
#[derive(Copy, Clone)]
pub struct ReferenceTable {
    /// Program whose references the table shows, or `None` before one is shown.
    pub context: RwSignal<Option<ProgramContext>, LocalStorage>,
    /// Address whose references the table shows.
    pub address: RwSignal<u64, LocalStorage>,
    pub query: RwSignal<String, LocalStorage>,
    /// If true, the table lists only outgoing references.
    targets_only: bool,
    /// Controls the narrow columns and navigation on double-click or Enter.
    compact: bool,
    /// Rows and their order. `show` rebuilds them.
    rows: StoredValue<Rows, LocalStorage>,
    /// Inputs of the last build: the program and references pointers, the address, and the
    /// knowledge revision. `show` skips a build whose inputs are unchanged.
    built: StoredValue<Option<(usize, usize, u64, u64)>, LocalStorage>,
    /// Counter incremented whenever the rows or their order change.
    pub generation: RwSignal<u64, LocalStorage>,
    pub table: TableState,
}

impl ReferenceTable {
    /// Creates a table. If `compact` is true, the table has narrow columns and navigates on
    /// double-click or Enter.
    pub fn new(targets_only: bool, compact: bool) -> Self {
        let this = Self {
            context: RwSignal::new_local(None),
            address: RwSignal::new_local(0),
            query: RwSignal::new_local(String::new()),
            targets_only,
            compact,
            rows: StoredValue::new_local(Rows::default()),
            built: StoredValue::new_local(None),
            generation: RwSignal::new_local(0),
            table: TableState::new(&columns(compact)),
        };
        // The filter narrows the rows and starts over at the top without a selection.
        let filtering = RenderEffect::new(move |_| {
            let query = this.query.get();
            this.rows.update_value(|rows| {
                rows.filter(&query);
                rows.selected = None;
            });
            this.table.selected.set(None);
            this.table.scroll_to_top();
            this.generation.update(|g| *g += 1);
        });
        // Sorting moves the selection along with its reference.
        let sorting = RenderEffect::new(move |_| {
            let sort = this.table.sort.get();
            let position = this.rows.try_update_value(|rows| {
                rows.sort = sort;
                rows.sort_visible();
                rows.selected_position()
            });
            this.table.selected.set(position.flatten());
            if let Some(Some(position)) = position {
                this.table.reveal(position);
            }
            this.generation.update(|g| *g += 1);
        });
        on_cleanup_local(move || {
            drop(filtering);
            drop(sorting);
        });
        this
    }

    /// Shows the references at `address`.
    ///
    /// The rows are rebuilt only when the program, its knowledge revision, or the address changes.
    /// The sort and filter are kept.
    pub fn show(self, context: ProgramContext, address: u64) {
        let revision =
            crate::project::knowledge::snapshot(&context.program.image).map_or(0, |k| k.revision());
        let key = (
            Arc::as_ptr(&context.program) as usize,
            Arc::as_ptr(&context.references) as usize,
            address,
            revision,
        );
        let unchanged = self.built.with_value(|b| *b == Some(key));
        self.context.set(Some(context.clone()));
        if unchanged {
            return;
        }
        self.built.set_value(Some(key));
        self.address.set(address);
        let document = crate::project::knowledge::snapshot(&context.program.image);
        let rows = reference_listing::rows(
            &context.program,
            &context.references,
            address,
            self.targets_only,
            document.as_deref(),
        );
        let query = self.query.get_untracked();
        let sort = self.table.sort.get_untracked();
        self.rows.update_value(|current| {
            *current = Rows::new(rows, sort);
            current.filter(&query);
        });
        self.table.selected.set(None);
        self.generation.update(|g| *g += 1);
    }

    /// Returns the address that the table shows without tracking.
    pub fn shown(self) -> u64 {
        self.address.get_untracked()
    }

    /// Returns the mapped address of the row at `position`, to which activating the row goes.
    fn target(self, position: usize) -> Option<u64> {
        self.rows.with_value(|rows| {
            rows.at(position)
                .filter(|row| row.mapped)
                .map(|row| row.address)
        })
    }

    /// Returns the footer text with `note` appended.
    ///
    /// The footer reads `generation` as a tracked signal, so the text updates when the rows change.
    pub fn footer(self, note: &str) -> String {
        self.generation.track();
        self.rows.with_value(|rows| rows.footer(note))
    }
}

/// Returns the columns, which are narrow if `compact` is true.
fn columns(compact: bool) -> Vec<Column> {
    [
        ("Direction", 85., 84.),
        ("Kind", 110., 72.),
        ("Address", 160., 104.),
        ("Symbol", 220., 140.),
        ("Instruction", 360., 220.),
    ]
    .into_iter()
    .enumerate()
    .map(|(index, (label, wide, narrow))| Column {
        label: if compact && index == 0 {
            "From/To"
        } else {
            label
        }
        .to_owned(),
        width: if compact { narrow } else { wide },
    })
    .collect()
}

/// Creates the address and filter bar, followed by the table and its footer.
#[component]
pub fn ReferenceTableView(
    model: ReferenceTable,
    /// Callback called with the mapped address of the activated row.
    on_activate: UnsyncCallback<u64>,
    /// Text appended to the footer.
    #[prop(into, optional)]
    note: Option<Signal<String, LocalStorage>>,
    /// Controls after the filter.
    #[prop(optional)]
    children: Option<Children>,
) -> impl IntoView {
    let count = Signal::derive_local(move || {
        model.generation.track();
        model.rows.with_value(|rows| rows.visible.len())
    });
    let empty = Signal::derive_local(move || {
        model.generation.track();
        model.rows.with_value(|rows| {
            if !rows.visible.is_empty() {
                None
            } else if rows.rows.is_empty() {
                Some((
                    icons::INBOX,
                    "No references".to_owned(),
                    "Nothing refers to this address directly.".to_owned(),
                ))
            } else {
                Some((
                    icons::SEARCH,
                    "No matching references".to_owned(),
                    "Try a different filter.".to_owned(),
                ))
            }
        })
    });
    let cell: crate::widgets::table::Cell =
        Rc::new(move |position, column| cell(model, position, column));
    let menu: crate::widgets::table::Menu = Rc::new(move |position| {
        let context = model.context.get_untracked()?;
        let address = model
            .rows
            .with_value(|rows| rows.at(position).map(|r| r.address))?;
        Some((context, address))
    });
    let activate = UnsyncCallback::new(move |position: usize| {
        if let Some(address) = model.target(position) {
            on_activate.run(address);
        }
    });
    // Without the compact layout (the Follow target window), selecting a row navigates to it. The
    // compact References panel follows the selection instead, so it navigates on double-click or
    // Enter. Navigating only on activation keeps its list in place while the selection moves.
    let navigate_on_select = !model.compact;
    let select = UnsyncCallback::new(move |position: usize| {
        model
            .rows
            .update_value(|rows| rows.selected = rows.visible.get(position).copied());
        if navigate_on_select {
            activate.run(position);
        }
    });
    let footer = move || {
        let note = note.map(|n| n.get()).unwrap_or_default();
        model.footer(&note)
    };
    view! {
        column(class = "kirin-table", style = "flex: 1; min-height: 0;") {
            row(class = "kirin-table__toolbar") {
                text(class = "kirin-table__address kirin-mono") {{move || format!("0x{:x}", model.address.get())}}
                box(style = "flex: 1; min-width: 0;") {
                    Filter(value = model.query, placeholder = "Filter references…")
                }
                {children.map(|t| t.into_view_once())}
            }
            Table(
                state = model.table,
                columns = columns(model.compact),
                count = count,
                generation = model.generation,
                cell = cell,
                menu = menu,
                empty = empty,
                on_select = select,
                on_activate = activate,
                label = "References"
            )
            text(class = "kirin-table__footer") {{footer}}
        }
    }
}

/// Creates one cell.
///
/// Access kinds use the memory-region permission colors. Addresses and symbols use the listing
/// colors, and instructions are highlighted.
fn cell(model: ReferenceTable, position: usize, column: usize) -> AnyView {
    let (text, tone, line) = model.rows.with_value(|rows| {
        let Some(row) = rows.at(position) else {
            return (String::new(), None, None);
        };
        let tone = match column {
            0 => Some("muted"),
            1 => Some(match row.reference {
                ReferenceKind::Read => "read",
                ReferenceKind::Write => "write",
                ReferenceKind::Call | ReferenceKind::Branch | ReferenceKind::ConditionalBranch => {
                    "flow"
                }
                _ => "muted",
            }),
            _ if !row.mapped => Some("muted"),
            2 => Some("number"),
            3 => Some("function"),
            _ => None,
        };
        let architecture = model
            .context
            .with_untracked(|c| c.as_ref().map(|c| c.program.architecture.clone()))
            .unwrap_or_default();
        let line = row
            .mnemonic
            .filter(|_| column == 4 && row.mapped)
            .filter(|&length| row.instruction.is_char_boundary(length))
            .map(|length| {
                let (mnemonic, operands) = row.instruction.split_at(length);
                kirin_app::assembly::instruction(
                    &architecture,
                    mnemonic,
                    operands.trim_start(),
                    false,
                )
            });
        (rows.cell(position, column), tone, line)
    });
    let mono = column >= 2;
    match line {
        Some(line) => AnyView::new(view! {
            box(class = "kirin-table__td kirin-ellipsis", attr:data-mono = "") {
                Assembly(line = line, class = "kirin-ellipsis")
            }
        }),
        None => AnyView::new(view! {
            text(
                class = "kirin-table__td kirin-ellipsis",
                attr:data-mono = mono.then(String::new),
                attr:data-tone = tone.map(str::to_owned)
            ) {{text}}
        }),
    }
}
