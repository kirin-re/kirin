//! Provides the references table for the floating References window and the References tab
//! of the Context panel.
//!
//! Each nonmodal References window is bound to its source program view and survives
//! navigation in that view.

use crate::{panel_hub, panels::program::ProgramPanel, project::knowledge};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    component::{
        ActiveTheme, IconName, Sizable, TitleBar,
        button::{Button, ButtonVariants},
        checkbox::Checkbox,
        input::{Input, InputEvent, InputState},
        menu::PopupMenu,
        table::{Column, ColumnSort, DataTable, TableDelegate, TableEvent, TableState},
    },
    *,
};
use kirin_app::{
    context::ProgramContext,
    reference_listing::{self, Row},
};
use std::collections::BTreeMap;

actions!(references_window, [CloseReferences]);
#[derive(Default)]
struct Windows(BTreeMap<(u64, bool), (AnyWindowHandle, WeakEntity<References>)>);
impl Global for Windows {}

/// Installs the open-window state and its close key.
pub fn init(cx: &mut App) {
    cx.set_global(Windows::default());
    cx.bind_keys([KeyBinding::new(
        "escape",
        CloseReferences,
        Some("ReferencesWindow"),
    )]);
}

/// Opens or retargets the References window of `view`.
///
/// `targets_only` restricts the table to the references of the selected targets.
pub fn open(
    context: ProgramContext,
    view: WeakEntity<ProgramPanel>,
    targets_only: bool,
    cx: &mut App,
) {
    let key = (context.source, targets_only);

    if let Some((handle, entity)) = cx.global::<Windows>().0.get(&key).cloned()
        && entity
            .update(cx, |this, cx| {
                this.view = view.clone();
                this.retarget(context.clone(), cx);
            })
            .is_ok()
        && handle
            .update(cx, |_, window, _| window.activate_window())
            .is_ok()
    {
        return;
    }
    let result = gpui_kit::open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(800.), px(540.)),
                cx,
            ))),
            window_min_size: Some(size(px(600.), px(300.))),
            kind: WindowKind::Floating,
            focus: true,
            titlebar: None,
            window_decorations: Some(WindowDecorations::Client),
            window_background: WindowBackgroundAppearance::Transparent,
            ..TitleBar::window_options()
        },
        cx,
        |window, cx| {
            window.set_window_title(&format!("References: {}", context.program.name));
            cx.new(|cx| References::new(context, view, targets_only, window, cx))
        },
    );

    match result {
        Ok((handle, entity)) => {
            cx.global_mut::<Windows>()
                .0
                .insert(key, (handle, entity.downgrade()));
        }
        Err(error) => log::warn!(target: "kirin::ui", "Could not open references: {error}"),
    }
}
struct Rows {
    /// Program that the rows describe, used by row context menus.
    context: Option<ProgramContext>,

    /// If true, the table uses narrow columns for docked panels.
    compact: bool,
    architecture: String,
    rows: Vec<Row>,
    search: Vec<String>,
    visible: Vec<usize>,
    sort: Option<(usize, ColumnSort)>,
    selected: Option<usize>,
    restoring_selection: bool,
}
impl Rows {
    fn filter(&mut self, query: &str) {
        let query = query.trim().to_lowercase();
        self.visible = self
            .search
            .iter()
            .enumerate()
            .filter_map(|(i, text)| text.contains(&query).then_some(i))
            .collect();
        self.sort_visible();
    }

    fn sort_visible(&mut self) {
        let rows = &self.rows;
        let sort = self.sort;
        self.visible.sort_unstable_by(|&a, &b| {
            let Some((column, direction)) = sort else {
                return a.cmp(&b);
            };

            if direction == ColumnSort::Default {
                return a.cmp(&b);
            }
            let left = &rows[a];
            let right = &rows[b];
            let order = match column {
                0 => right.incoming.cmp(&left.incoming),
                1 => left.kind.cmp(&right.kind),
                2 => left.address.cmp(&right.address),
                3 => left.symbol.cmp(&right.symbol),
                _ => left.instruction.cmp(&right.instruction),
            };
            let order = if direction == ColumnSort::Descending {
                order.reverse()
            } else {
                order
            };
            order.then(a.cmp(&b))
        });
    }

    fn cell(&self, row: usize, col: usize) -> String {
        let row = &self.rows[self.visible[row]];

        match col {
            0 => if row.incoming { "From" } else { "To" }.into(),
            1 => row.kind.clone(),
            2 => format!(
                "0x{:x}{}",
                row.address,
                if row.mapped { "" } else { " (unmapped)" }
            ),
            3 => row.symbol.clone(),
            _ => row.instruction.clone(),
        }
    }
}
impl TableDelegate for Rows {
    fn columns_count(&self, _: &App) -> usize {
        5
    }

    fn rows_count(&self, _: &App) -> usize {
        self.visible.len()
    }

    fn column(&self, i: usize, _: &App) -> Column {
        let (key, label, width, compact) = [
            ("direction", "Direction", 85., 84.),
            ("kind", "Kind", 110., 72.),
            ("address", "Address", 160., 104.),
            ("symbol", "Symbol", 220., 140.),
            ("code", "Instruction", 360., 220.),
        ][i];
        let width = if self.compact { compact } else { width };
        let label = if self.compact && i == 0 {
            "From/To"
        } else {
            label
        };
        Column::new(key, label)
            .width(px(width))
            .resizable(true)
            .sort(
                self.sort
                    .filter(|(col, _)| *col == i)
                    .map_or(ColumnSort::Default, |(_, direction)| direction),
            )
    }

    fn perform_sort(
        &mut self,
        column: usize,
        direction: ColumnSort,
        window: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) {
        self.sort = Some((column, direction));
        self.sort_visible();
        cx.defer_in(window, |table, _, cx| {
            let selected = table
                .delegate()
                .selected
                .and_then(|id| table.delegate().visible.iter().position(|&row| row == id));
            if let Some(row) = selected {
                table.delegate_mut().restoring_selection = true;
                table.set_selected_row(row, cx);
                table.scroll_to_row(row, cx);
            }
            cx.notify();
        });
    }

    fn render_empty(
        &mut self,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        if self.rows.is_empty() {
            crate::widgets::panel_state::empty(
                IconName::Inbox,
                crate::widgets::panel_state::Tone::Neutral,
                "No references",
                Some("Nothing refers to this address directly.".into()),
                cx,
            )
        } else {
            crate::widgets::panel_state::empty(
                IconName::Search,
                crate::widgets::panel_state::Tone::Neutral,
                "No matching references",
                Some("Try a different filter.".into()),
                cx,
            )
        }
    }

    fn render_th(
        &mut self,
        col: usize,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        div()
            .text_sm()
            .text_color(cx.theme().muted_foreground)
            .child(self.column(col, cx).name)
    }

    fn context_menu(
        &mut self,
        row: usize,
        menu: PopupMenu,
        window: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> PopupMenu {
        match (&self.context, self.visible.get(row)) {
            (Some(context), Some(&index)) => crate::widgets::location_menu::build(
                context.clone(),
                crate::widgets::location_menu::Entry::at(self.rows[index].address),
                menu,
                window,
                cx,
            ),
            _ => menu,
        }
    }

    fn cell_label(&self, row: usize, col: usize, _: &App) -> Option<SharedString> {
        Some(self.cell(row, col).into())
    }

    fn render_td(
        &mut self,
        row: usize,
        col: usize,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        use kirin_core::program::ReferenceKind;
        let data = &self.rows[self.visible[row]];
        let theme = cx.theme();
        let syntax = |name: &str| theme.highlight_theme.style(name).and_then(|s| s.color);

        // Access kinds share the colors of the memory region permissions.
        let color = match col {
            0 => Some(theme.muted_foreground),
            1 => match data.reference {
                ReferenceKind::Read => Some(theme.info),
                ReferenceKind::Write => Some(theme.warning),
                ReferenceKind::Call | ReferenceKind::Branch | ReferenceKind::ConditionalBranch => {
                    Some(theme.success)
                }
                _ => Some(theme.muted_foreground),
            },
            _ if !data.mapped => Some(theme.muted_foreground),
            2 => syntax("number"),
            3 => syntax("function"),
            _ => None,
        };
        let cell = div()
            .text_sm()
            .when(col >= 2, |d| {
                d.font_family(cx.theme().mono_font_family.clone())
            })
            .when_some(color, |d, color| d.text_color(color));
        match data.mnemonic.filter(|_| col == 4 && data.mapped) {
            Some(length) if data.instruction.is_char_boundary(length) => {
                let (mnemonic, operands) = data.instruction.split_at(length);
                cell.child(crate::widgets::assembly_style::render(
                    kirin_app::program_view::assembly::instruction(
                        &self.architecture,
                        mnemonic,
                        operands.trim_start(),
                        false,
                    ),
                    cx,
                ))
            }
            _ => cell.child(self.cell(row, col)),
        }
    }
}

/// Event emitted when a row is chosen, carrying the mapped address to navigate to.
pub struct Activate(pub u64);

/// Filterable, sortable table of the references at a single address.
pub struct ReferenceTable {
    context: Option<ProgramContext>,
    address: u64,
    targets_only: bool,
    revision: u64,
    compact: bool,

    /// If true, selecting a row navigates to it.
    ///
    /// Otherwise rows navigate on double-click or Enter, so a view that follows the selection
    /// keeps the list in place.
    navigate_on_select: bool,
    query: Entity<InputState>,
    table: Entity<TableState<Rows>>,
}
impl EventEmitter<Activate> for ReferenceTable {}
impl ReferenceTable {
    /// Creates an empty references table.
    ///
    /// A `compact` table has narrow columns and navigates on double-click or Enter.
    pub fn new(
        targets_only: bool,
        compact: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let query = cx.new(|cx| InputState::new(window, cx).placeholder("Filter references…"));
        let table = cx.new(|cx| {
            TableState::new(
                Rows {
                    context: None,
                    compact,
                    architecture: String::new(),
                    rows: Vec::new(),
                    search: Vec::new(),
                    visible: Vec::new(),
                    sort: None,
                    selected: None,
                    restoring_selection: false,
                },
                window,
                cx,
            )
        });
        cx.subscribe(&query, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                let query = this.query.read(cx).value();
                this.table.update(cx, |table, cx| {
                    table.delegate_mut().filter(&query);
                    table.clear_selection(cx);
                    table.scroll_to_row(0, cx);
                    table.refresh(cx);
                    cx.notify();
                });
                cx.notify();
            }
        })
        .detach();
        cx.subscribe(&table, |this, table, event: &TableEvent, cx| {
            if matches!(event, TableEvent::ClearSelection) {
                table.update(cx, |table, _| table.delegate_mut().selected = None);
            }
            if let TableEvent::DoubleClickedRow(index) = event {
                this.activate(*index, cx);
            }
            if let TableEvent::SelectRow(index) = event {
                let restoring = table.update(cx, |table, _| {
                    let rows = table.delegate_mut();
                    rows.selected = rows.visible.get(*index).copied();
                    std::mem::take(&mut rows.restoring_selection)
                });

                if !restoring && this.navigate_on_select {
                    this.activate(*index, cx);
                }
            }
        })
        .detach();
        Self {
            context: None,
            address: 0,
            targets_only,
            revision: 0,
            compact,
            navigate_on_select: !compact,
            query,
            table,
        }
    }

    fn activate(&mut self, visible: usize, cx: &mut Context<Self>) {
        let rows = self.table.read(cx).delegate();
        if let Some(row) = rows.visible.get(visible).and_then(|i| rows.rows.get(*i))
            && row.mapped
        {
            cx.emit(Activate(row.address));
        }
    }

    /// Returns the address of the selected reference.
    pub fn address(&self) -> u64 {
        self.address
    }

    /// Returns the focus handle of the table.
    pub fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.table.focus_handle(cx)
    }

    /// Shows the references at `address`.
    ///
    /// The rows are rebuilt only when the program, its references, its knowledge revision or
    /// the address changed. Sorting and the filter persist.
    pub fn show(&mut self, context: ProgramContext, address: u64, cx: &mut Context<Self>) {
        let revision = knowledge::snapshot(&context.program.image, cx)
            .as_ref()
            .map_or(0, |k| k.revision());
        let unchanged = self.context.as_ref().is_some_and(|current| {
            std::sync::Arc::ptr_eq(&current.program, &context.program)
                && std::sync::Arc::ptr_eq(&current.references, &context.references)
        }) && self.address == address
            && self.revision == revision;
        self.context = Some(context);
        if !unchanged {
            self.address = address;
            self.rebuild(cx);
        }
    }

    fn rebuild(&mut self, cx: &mut Context<Self>) {
        let Some(context) = self.context.clone() else {
            return;
        };
        let knowledge = knowledge::snapshot(&context.program.image, cx);
        self.revision = knowledge.as_ref().map_or(0, |k| k.revision());
        let rows = reference_listing::rows(
            &context.program,
            &context.references,
            self.address,
            self.targets_only,
            knowledge.as_deref(),
        );
        let search = rows.iter().map(Row::search_text).collect();
        let mut delegate = Rows {
            architecture: context.program.architecture.clone(),
            context: Some(context),
            compact: self.compact,
            rows,
            search,
            visible: Vec::new(),
            sort: self.table.read(cx).delegate().sort,
            selected: None,
            restoring_selection: false,
        };
        delegate.filter(&self.query.read(cx).value());
        self.table.update(cx, |table, cx| {
            *table.delegate_mut() = delegate;
            table.clear_selection(cx);
            table.refresh(cx);
            cx.notify();
        });
        cx.notify();
    }

    /// Returns a toolbar row with the address, the filter and any `trailing` owner controls.
    pub fn toolbar(&self, trailing: Option<AnyElement>, cx: &App) -> Div {
        div()
            .flex()
            .items_center()
            .gap_2()
            .p_2()
            .child(
                div()
                    .flex_shrink_0()
                    .font_family(cx.theme().mono_font_family.clone())
                    .text_sm()
                    .child(format!("0x{:x}", self.address)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(Input::new(&self.query).small()),
            )
            .children(trailing)
            .text_color(cx.theme().foreground)
    }

    /// Returns the table with a count footer, with `note` appended to the count.
    pub fn body(&self, note: &str, cx: &App) -> Div {
        let rows = self.table.read(cx).delegate();
        let (incoming, total) = (
            rows.rows.iter().filter(|row| row.incoming).count(),
            rows.rows.len(),
        );
        let count = if rows.visible.len() == total {
            format!("{incoming} incoming, {} outgoing{note}", total - incoming)
        } else {
            format!("{} of {total} references{note}", rows.visible.len())
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .child(DataTable::new(&self.table).bordered(false)),
            )
            .child(
                div()
                    .px_2()
                    .py_1()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(count),
            )
    }
}
impl Render for ReferenceTable {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "enter"
                    && event.keystroke.modifiers == Modifiers::none()
                    && let Some(row) = this.table.read(cx).selected_row()
                {
                    this.activate(row, cx);
                    cx.stop_propagation();
                }
            }))
            .size_full()
            .flex()
            .flex_col()
            .child(self.toolbar(None, cx))
            .child(self.body("", cx))
    }
}

struct References {
    context: ProgramContext,
    view: WeakEntity<ProgramPanel>,
    last_seen: u64,
    targets_only: bool,
    follow: bool,
    closed: bool,
    table: Entity<ReferenceTable>,
    focus: FocusHandle,
}
impl References {
    fn new(
        context: ProgramContext,
        view: WeakEntity<ProgramPanel>,
        targets_only: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        let table = cx.new(|cx| ReferenceTable::new(targets_only, false, window, cx));
        window.focus(&table.read(cx).focus_handle(cx), cx);
        let key = (context.source, targets_only);
        cx.on_release(move |_, cx| {
            cx.global_mut::<Windows>().0.remove(&key);
        })
        .detach();
        cx.subscribe(&table, |this, _, Activate(address): &Activate, cx| {
            if this.closed {
                return;
            }
            let address = *address;
            this.last_seen = address;
            let context = this.context.clone();
            let _ = this.view.update(cx, |panel, cx| {
                let current = panel_hub::hub(cx)
                    .read(cx)
                    .contexts
                    .get(&context.source)
                    .cloned();
                if current.is_some_and(|c| {
                    c.program.image == context.program.image
                        && c.program.address_space == context.program.address_space
                        && c.program.regions.iter().any(|r| r.contains(address))
                }) {
                    panel.navigate(address, cx);
                }
            });
        })
        .detach();
        cx.observe(&panel_hub::hub(cx), |this, _, cx| this.sync(cx))
            .detach();
        let address = context.address();
        table.update(cx, |table, cx| table.show(context.clone(), address, cx));
        Self {
            context,
            view,
            last_seen: address,
            targets_only,
            follow: false,
            closed: false,
            table,
            focus,
        }
    }

    // Shows the selection of `context`, such as when the window is reopened.
    fn retarget(&mut self, context: ProgramContext, cx: &mut Context<Self>) {
        let address = context.address();
        self.last_seen = address;
        self.context = context.clone();
        self.closed = false;
        self.table
            .update(cx, |table, cx| table.show(context, address, cx));
    }

    fn sync(&mut self, cx: &mut Context<Self>) {
        let current = panel_hub::hub(cx)
            .read(cx)
            .contexts
            .get(&self.context.source)
            .cloned()
            .filter(|c| {
                c.program.image == self.context.program.image
                    && c.program.address_space == self.context.program.address_space
            });
        self.closed = current.is_none();
        if let Some(current) = current {
            let moved = current.address() != self.last_seen;
            self.last_seen = current.address();
            let address = if self.follow && moved {
                current.address()
            } else {
                self.table.read(cx).address()
            };
            self.context = current.clone();
            self.table
                .update(cx, |table, cx| table.show(current, address, cx));
        }
        cx.notify();
    }
}
impl Render for References {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let radii = gpui_kit::component::window_corner_radii(window, cx);
        let follow = Checkbox::new("follow-selection")
            .label("Follow selection")
            .checked(self.follow)
            .tooltip("Show references for the program view's selection")
            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                this.follow = *checked;

                if this.follow {
                    let context = this.context.clone();
                    let address = context.address();
                    this.table
                        .update(cx, |table, cx| table.show(context, address, cx));
                }
                cx.notify();
            }))
            .into_any_element();
        let table = self.table.read(cx);
        let note = if self.closed {
            ". Source view closed"
        } else {
            ""
        };
        div()
            .key_context("ReferencesWindow")
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .rounded_tl(radii.top_left)
            .rounded_tr(radii.top_right)
            .rounded_bl(radii.bottom_left)
            .rounded_br(radii.bottom_right)
            .on_action(cx.listener(|_, _: &CloseReferences, window, _| window.remove_window()))
            .child(
                div()
                    .flex()
                    .items_center()
                    .h_8()
                    .px_2()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        div()
                            .id("references-drag")
                            .flex_1()
                            .text_sm()
                            .child(format!(
                                "{}: {}",
                                if self.targets_only {
                                    "Follow target"
                                } else {
                                    "References"
                                },
                                self.context.program.name
                            ))
                            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                                window.start_window_move();
                                cx.stop_propagation();
                            }),
                    )
                    .child(
                        Button::new("close-references")
                            .small()
                            .ghost()
                            .icon(IconName::Close)
                            .tooltip("Close references")
                            .on_click(|_, window, _| window.remove_window()),
                    ),
            )
            .child(table.toolbar(Some(follow), cx))
            .child(table.body(note, cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[core::prelude::v1::test]
    fn sorting_uses_numeric_addresses_and_preserves_reference_identity_through_filtering() {
        let mut rows = Rows {
            context: None,
            compact: false,
            architecture: String::new(),
            rows: [0x100, 0x20, 0x100]
                .into_iter()
                .enumerate()
                .map(|(index, address)| Row {
                    incoming: true,
                    address,
                    kind: if index == 2 { "Read" } else { "Call" }.into(),
                    reference: Default::default(),
                    symbol: "target".into(),
                    instruction: "call target".into(),
                    mnemonic: Some(4),
                    mapped: true,
                })
                .collect(),
            search: Vec::new(),
            visible: Vec::new(),
            sort: Some((2, ColumnSort::Ascending)),
            selected: Some(0),
            restoring_selection: false,
        };
        rows.search = rows.rows.iter().map(Row::search_text).collect();
        rows.filter("");
        assert_eq!(rows.visible, [1, 0, 2]);
        assert_eq!(
            rows.visible
                .iter()
                .position(|id| Some(*id) == rows.selected),
            Some(1)
        );
        rows.sort = Some((2, ColumnSort::Descending));
        rows.filter("0x100");
        assert_eq!(rows.visible, [0, 2]);
        rows.filter("");
        assert_eq!(rows.visible, [0, 2, 1]);
        rows.sort = None;
        rows.sort_visible();
        assert_eq!(rows.visible, [0, 1, 2]);
    }
}
