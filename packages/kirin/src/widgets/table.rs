//! Sortable table of fixed-height rows.
//!
//! The references and strings tables use it.
//!
//! Only the rows in view are built. One row is selected at a time, and each row has a context menu.
//!
//! The table is one tab stop, and its keys are:
//!
//! - Up and Down move the selection.
//! - Page Up and Page Down move the selection by a screenful.
//! - Home and End jump to either end.
//! - Enter activates the selected row, just like a double-click.

use std::rc::Rc;

use crate::widgets::{IconProps, icons};
use zgui::geom::{Device, DevicePx, Point};
use zgui::prelude::*;
use zgui::reactive::UnsyncCallback;
use zgui_ui::data_table::ColumnResizerProps;
use zgui_ui::prelude::*;
use zgui_ui::virtualize::Virtualize;

use crate::widgets::location_menu::LocationMenuItemsProps;
use crate::widgets::panel_state::EmptyStateProps;
use kirin_app::context::ProgramContext;

/// Height of every row in CSS pixels. The stylesheet uses the same value.
pub const ROW: f32 = 24.;
/// Height of the column headings, which stick to the top.
const HEAD: f32 = 26.;

/// Direction of a column sort.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Sort {
    Ascending,
    Descending,
}

/// Column of the table. The user can resize the column from its starting width.
#[derive(Clone)]
pub struct Column {
    pub label: String,
    pub width: f32,
}

/// Empty-state content shown when the table has no rows, or `None` to show nothing.
pub type Empty = Option<(&'static str, String, String)>;

/// Function that builds the cell at a visible row position and a column index.
///
/// The returned view should have the `kirin-table__td` class.
pub type Cell = Rc<dyn Fn(usize, usize) -> AnyView>;
/// Function returning the program view and address for a row's context menu.
pub type Menu = Rc<dyn Fn(usize) -> Option<(ProgramContext, u64)>>;

/// State of the table. The code that fills the table owns it.
#[derive(Copy, Clone)]
pub struct TableState {
    /// Sorted column and its direction, or `None` to keep the rows in their own order.
    pub sort: RwSignal<Option<(usize, Sort)>, LocalStorage>,
    /// Visible position of the selected row.
    pub selected: RwSignal<Option<usize>, LocalStorage>,
    pub widths: RwSignal<Vec<f32>, LocalStorage>,
    /// Scroll container. It also takes focus.
    pub port: NodeRef,
    /// Row whose context menu is currently open.
    menu_row: RwSignal<Option<usize>, LocalStorage>,
    /// Number of rows shown as the table last reported it.
    rows: StoredValue<usize, LocalStorage>,
}

impl TableState {
    pub fn new(columns: &[Column]) -> Self {
        Self {
            sort: RwSignal::new_local(None),
            selected: RwSignal::new_local(None),
            widths: RwSignal::new_local(columns.iter().map(|c| c.width).collect()),
            port: NodeRef::new(),
            menu_row: RwSignal::new_local(None),
            rows: StoredValue::new_local(0),
        }
    }

    /// Scrolls row `position` into view.
    pub fn reveal(self, position: usize) {
        let scale = self.port.scale();
        let scale = if scale > 0. { scale } else { 1. };
        let scroll = self.port.scroll_position();
        let top = scroll.offset.y.0 / scale;
        let port = scroll.scrollport.height.0 / scale;
        // A list too long for the scroll range of its container is compressed, so the scroll
        // position maps onto the rows.
        let rows = self.rows.try_get_value().unwrap_or(0).max(position + 1);
        let row = zgui_ui::virtualize::window(rows, ROW, port, 0., 0).offset_of(position);
        let wanted = if row < top {
            Some(row)
        } else if row + ROW + HEAD > top + port {
            Some(row + ROW + HEAD - port)
        } else {
            None
        };
        if let Some(y) = wanted {
            self.port.scroll_to(
                ScrollTarget::Offset(Point::<DevicePx, Device>::new(
                    DevicePx(scroll.offset.x.0),
                    DevicePx(y.max(0.) * scale),
                )),
                ScrollBehavior::Instant,
            );
        }
    }

    /// Scrolls back to the first row.
    pub fn scroll_to_top(self) {
        self.port.scroll_to(
            ScrollTarget::Offset(Point::<DevicePx, Device>::new(DevicePx(0.), DevicePx(0.))),
            ScrollBehavior::Instant,
        );
    }
}

#[allow(clippy::too_many_arguments)]
#[component]
pub fn Table(
    state: TableState,
    columns: Vec<Column>,
    /// Number of rows shown.
    #[prop(into)]
    count: Signal<usize, LocalStorage>,
    /// Counter incremented whenever the rows or their order change so that the rows on screen are
    /// built again.
    #[prop(into)]
    generation: Signal<u64, LocalStorage>,
    cell: Cell,
    menu: Menu,
    #[prop(into)] empty: Signal<Empty, LocalStorage>,
    /// Callback called when the user moves the selection to a row.
    #[prop(optional)]
    on_select: Option<UnsyncCallback<usize>>,
    /// Callback called when the user presses Enter or double-clicks a row.
    #[prop(optional)]
    on_activate: Option<UnsyncCallback<usize>>,
    /// Callback notified whenever the visible virtualized row range `(start, count)` changes.
    #[prop(optional)]
    on_window: Option<UnsyncCallback<(usize, usize)>>,
    #[prop(into)] label: String,
) -> impl IntoView {
    install_stylesheet("kirin-table", include_str!("table.css"));
    let port = state.port;
    let seen = Virtualize::new(port, count, ROW, 4);
    let counting = zgui::reactive::RenderEffect::new(move |_| state.rows.set_value(count.get()));
    on_cleanup_local(move || drop(counting));
    let window = Signal::derive_local(move || seen.window());
    if let Some(on_window) = on_window {
        let last = StoredValue::new_local(None::<(usize, usize)>);
        let notify = zgui::reactive::RenderEffect::new(move |_| {
            let shown = window.get();
            let total = count.get();
            let first = shown.first.min(total);
            let len = shown.end().min(total).saturating_sub(first);
            let next = (first, len);
            if last.try_get_value().flatten() != Some(next) {
                last.set_value(Some(next));
                on_window.run(next);
            }
        });
        on_cleanup_local(move || drop(notify));
    }
    let tracks = move || {
        Some(state.widths.with(|widths| {
            widths
                .iter()
                .enumerate()
                .map(|(i, width)| {
                    // The last column fills the remaining width.
                    if i + 1 == widths.len() {
                        format!("minmax({width}px, 1fr)")
                    } else {
                        format!("{width}px")
                    }
                })
                .collect::<Vec<_>>()
                .join(" ")
        }))
    };
    let min_width = move || {
        Some(format!(
            "{}px",
            state.widths.with(|w| w.iter().sum::<f32>())
        ))
    };
    let select = move |position: usize, user: bool| {
        state.selected.set(Some(position));
        state.reveal(position);
        if user && let Some(on_select) = on_select {
            on_select.run(position);
        }
    };
    let step = move |delta: isize| {
        let total = count.get_untracked();
        if total == 0 {
            return;
        }
        let current = state.selected.get_untracked();
        let next = match (current, delta) {
            (None, d) if d < 0 => total - 1,
            (None, _) => 0,
            (Some(at), d) => (at as isize).saturating_add(d).clamp(0, total as isize - 1) as usize,
        };
        select(next, true);
    };
    let page = move || {
        let scale = port.scale();
        let height =
            port.scroll_position().scrollport.height.0 / if scale > 0. { scale } else { 1. };
        (((height - HEAD) / ROW).floor() as isize).max(1)
    };
    let on_key = move |ev: &mut EventCx<'_, events::KeyDown>| {
        if !ev.modifiers.is_empty() {
            return;
        }
        match &ev.key {
            Key::Named(NamedKey::ArrowUp) => step(-1),
            Key::Named(NamedKey::ArrowDown) => step(1),
            Key::Named(NamedKey::PageUp) => step(-page()),
            Key::Named(NamedKey::PageDown) => step(page()),
            Key::Named(NamedKey::Home) => step(isize::MIN / 2),
            Key::Named(NamedKey::End) => step(isize::MAX / 2),
            Key::Named(NamedKey::Enter) => match (state.selected.get_untracked(), on_activate) {
                (Some(row), Some(activate)) => activate.run(row),
                _ => return,
            },
            _ => return,
        }
        ev.prevent_default();
        ev.stop_propagation();
    };
    let cell = Rc::new(cell);
    let headings: Vec<AnyView> = columns
        .iter()
        .enumerate()
        .map(|(index, column)| AnyView::new(heading(state, index, column)))
        .collect();
    let column_count = columns.len();
    let menu_items = move || {
        state
            .menu_row
            .get()
            .and_then(|row| menu(row))
            .map(|(context, address)| {
                AnyView::new(view! { LocationMenuItems(context = context, address = address) })
            })
    };

    view! {
        box(class = "kirin-table", var:--kirin-table-cols = tracks) {
            ContextMenu {
                ContextMenuTrigger(class = "kirin-table__area") {
                    scroll(
                        node_ref = port,
                        class = "kirin-table__port",
                        tabindex = Focus::Sequential,
                        a11y:role = Role::Grid,
                        a11y:label = label.clone(),
                        on:key_down = on_key
                    ) {
                        row(
                            class = "kirin-table__head",
                            style:grid-template-columns = tracks,
                            style:min-width = min_width,
                            a11y:role = Role::Row
                        ) {
                            {headings}
                        }
                        column(
                            class = "kirin-table__pane",
                            style:min-width = min_width,
                            style:padding-top = move || Some(format!("{}px", window.get().lead.max(0.))),
                            style:padding-bottom = move || Some(format!("{}px", window.get().trail.max(0.))),
                            style:margin-top = move || Some(format!("{}px", window.get().lead.min(0.))),
                            style:margin-bottom = move || Some(format!("{}px", window.get().trail.min(0.)))
                        ) {
                            for key in move || {
                                let generation = generation.get();
                                let shown = window.get();
                                let end = shown.end().min(count.get());
                                (shown.first.min(end)..end).map(|i| (generation, i)).collect::<Vec<_>>()
                            }, key = |key: &(u64, usize)| *key {
                                TableRow(
                                    state = state,
                                    position = key.1,
                                    columns = column_count,
                                    cell = Rc::clone(&cell),
                                    tracks = Signal::derive_local(move || tracks().unwrap_or_default()),
                                    on_press = UnsyncCallback::new(move |position: usize| select(position, true)),
                                    on_activate = on_activate
                                )
                            }
                        }
                    }
                }
                ContextMenuContent {
                    {menu_items.clone()}
                }
            }
            {move || empty.get().map(|(icon, title, detail)| view! {
                box(class = "kirin-table__empty") {
                    EmptyState(icon = icon, title = title, detail = Signal::stored_local(detail))
                }
            })}
        }
    }
}

/// Shows a column heading. Pressing it sorts ascending, then descending, and then not at all.
fn heading(state: TableState, index: usize, column: &Column) -> impl IntoView {
    let cell = NodeRef::new();
    let sorted = move || {
        state
            .sort
            .get()
            .filter(|(column, _)| *column == index)
            .map(|(_, s)| s)
    };
    let resize = UnsyncCallback::new(move |width: f32| {
        state.widths.update(|w| {
            if let Some(slot) = w.get_mut(index) {
                *slot = width;
            }
        });
    });
    let default_width = column.width;
    let reset = UnsyncCallback::new(move |()| {
        state.widths.update(|w| {
            if let Some(slot) = w.get_mut(index) {
                *slot = default_width;
            }
        });
    });
    let label = column.label.clone();
    let name = label.clone();
    view! {
        control(
            node_ref = cell,
            class = "kirin-table__th",
            a11y:role = Role::ColumnHeader,
            a11y:label = label.clone(),
            on:click = move |_| state.sort.update(|sort| {
                *sort = match *sort {
                    Some((column, Sort::Ascending)) if column == index => Some((index, Sort::Descending)),
                    Some((column, Sort::Descending)) if column == index => None,
                    _ => Some((index, Sort::Ascending)),
                };
            })
        ) {
            text(class = "kirin-ellipsis") {{label}}
            {move || sorted().map(|sort| AnyView::new(view! {
                Icon(icon = if sort == Sort::Ascending { icons::CHEVRON_UP } else { icons::CHEVRON_DOWN })
            }))}
            ColumnResizer(
                header = cell,
                label = name,
                class = "kirin-table__grip",
                on_resize = resize,
                on_reset = reset
            )
        }
    }
}

/// Shows one row, built once for its position in the current generation of rows.
#[component]
fn TableRow(
    state: TableState,
    position: usize,
    columns: usize,
    cell: Rc<Cell>,
    tracks: Signal<String, LocalStorage>,
    on_press: UnsyncCallback<usize>,
    #[prop(optional)] on_activate: Option<UnsyncCallback<usize>>,
) -> impl IntoView {
    let selected = move || state.selected.get() == Some(position);
    let cells: Vec<AnyView> = (0..columns).map(|column| cell(position, column)).collect();
    view! {
        row(
            class = "kirin-list-row kirin-table__row",
            style:grid-template-columns = move || Some(tracks.get()),
            a11y:role = Role::Row,
            a11y:selected = selected,
            attr:data-selected = move || selected().then(String::new),
            on:pointer_down = move |ev| match ev.button {
                Some(PointerButton::Primary) => {
                    ev.prevent_default();
                    state.port.focus();
                    on_press.run(position);
                }
                Some(PointerButton::Secondary) => state.menu_row.set(Some(position)),
                _ => {}
            },
            on:double_click = move |_| {
                if let Some(activate) = on_activate {
                    activate.run(position);
                }
            }
        ) {
            {cells}
        }
    }
}
