//! Nonmodal, source-bound reference tables survive navigation in their program view.
use crate::{knowledge_ui, panel_hub, program_panel::ProgramPanel};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    component::{
        ActiveTheme, IconName, Selectable, Sizable, TitleBar,
        button::{Button, ButtonVariants},
        input::{Input, InputEvent, InputState},
        table::{Column, ColumnSort, DataTable, TableDelegate, TableEvent, TableState},
    },
    *,
};
use kirin_application::{
    context::ProgramContext,
    reference_listing::{self, Row},
};
use std::collections::BTreeMap;

actions!(references_window, [CloseReferences]);
#[derive(Default)]
struct Windows(BTreeMap<(u64, bool), (AnyWindowHandle, WeakEntity<References>)>);
impl Global for Windows {}
pub fn init(cx: &mut App) {
    cx.set_global(Windows::default());
    cx.bind_keys([KeyBinding::new(
        "escape",
        CloseReferences,
        Some("ReferencesWindow"),
    )]);
}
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
                this.address = context.address();
                this.last_seen = context.address();
                this.context = context.clone();
                this.view = view.clone();
                this.closed = false;
                this.rebuild(cx);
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
                size(px(980.), px(440.)),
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
            window.set_window_title(&format!("References · {}", context.program.name));
            cx.new(|cx| References::new(context, view, targets_only, window, cx))
        },
    );
    match result {
        Ok((handle, entity)) => {
            cx.global_mut::<Windows>()
                .0
                .insert(key, (handle, entity.downgrade()));
        }
        Err(error) => eprintln!("Could not open references: {error}"),
    }
}
struct Rows {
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
        let (key, label, width) = [
            ("direction", "Direction", 85.),
            ("kind", "Kind", 110.),
            ("address", "Address", 160.),
            ("symbol", "Symbol", 220.),
            ("code", "Instruction", 360.),
        ][i];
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
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .text_sm()
            .text_color(cx.theme().muted_foreground)
            .child(if self.rows.is_empty() {
                "No direct references at this address."
            } else {
                "No matching references."
            })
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
        div()
            .text_sm()
            .when(col >= 2, |d| d.font_family("Noto Sans Mono"))
            .when(col < 3 || !self.rows[self.visible[row]].mapped, |d| {
                d.text_color(cx.theme().muted_foreground)
            })
            .child(self.cell(row, col))
    }
}
struct References {
    context: ProgramContext,
    view: WeakEntity<ProgramPanel>,
    address: u64,
    last_seen: u64,
    targets_only: bool,
    follow: bool,
    closed: bool,
    revision: u64,
    query: Entity<InputState>,
    table: Entity<TableState<Rows>>,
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
        let query = cx.new(|cx| InputState::new(window, cx).placeholder("Filter references…"));
        let table = cx.new(|cx| {
            TableState::new(
                Rows {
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
        window.focus(&table.focus_handle(cx), cx);
        let key = (context.source, targets_only);
        cx.on_release(move |_, cx| {
            cx.global_mut::<Windows>().0.remove(&key);
        })
        .detach();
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
            if let TableEvent::SelectRow(index) = event {
                let restoring = table.update(cx, |table, _| {
                    let rows = table.delegate_mut();
                    rows.selected = rows.visible.get(*index).copied();
                    std::mem::take(&mut rows.restoring_selection)
                });
                if restoring {
                    return;
                }
                let row = table
                    .read(cx)
                    .delegate()
                    .visible
                    .get(*index)
                    .and_then(|i| table.read(cx).delegate().rows.get(*i));
                if let Some(row) = row
                    && row.mapped
                    && !this.closed
                {
                    let address = row.address;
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
                }
            }
        })
        .detach();
        cx.observe(&panel_hub::hub(cx), |this, _, cx| this.sync(cx))
            .detach();
        let address = context.address();
        let mut this = Self {
            context,
            view,
            address,
            last_seen: address,
            targets_only,
            follow: false,
            closed: false,
            revision: 0,
            query,
            table,
            focus,
        };
        this.rebuild(cx);
        this
    }
    fn rebuild(&mut self, cx: &mut Context<Self>) {
        let knowledge = knowledge_ui::snapshot(&self.context.program.image, cx);
        self.revision = knowledge.as_ref().map_or(0, |k| k.revision());
        let rows = reference_listing::rows(
            &self.context.program,
            &self.context.references,
            self.address,
            self.targets_only,
            knowledge.as_deref(),
        );
        let search = rows.iter().map(Row::search_text).collect();
        let mut delegate = Rows {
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
            let changed = !std::sync::Arc::ptr_eq(&current.program, &self.context.program)
                || knowledge_ui::snapshot(&current.program.image, cx)
                    .as_ref()
                    .map_or(0, |k| k.revision())
                    != self.revision;
            if self.follow && moved {
                self.address = current.address();
            }
            self.context = current;
            if changed || (self.follow && moved) {
                self.rebuild(cx);
            }
        }
        cx.notify();
    }
}
impl Render for References {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = self.table.read(cx).delegate();
        let count = format!(
            "{} / {} references{}",
            rows.visible.len(),
            rows.rows.len(),
            if self.closed {
                " · Source view closed"
            } else {
                ""
            }
        );
        let radii = gpui_kit::component::window_corner_radii(window, cx);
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
                                "{} · {}",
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
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .p_2()
                    .child(
                        div()
                            .font_family("Noto Sans Mono")
                            .text_sm()
                            .child(format!("0x{:x}", self.address)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&self.query).small()),
                    )
                    .child(
                        Button::new("follow-selection")
                            .small()
                            .ghost()
                            .label("Follow selection")
                            .selected(self.follow)
                            .tooltip("Track selection in the source program view")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.follow = !this.follow;
                                if this.follow {
                                    this.address = this.context.address();
                                    this.rebuild(cx);
                                }
                                cx.notify();
                            })),
                    ),
            )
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

#[cfg(test)]
mod tests {
    use super::*;

    #[core::prelude::v1::test]
    fn sorting_uses_numeric_addresses_and_preserves_reference_identity_through_filtering() {
        let mut rows = Rows {
            rows: [0x100, 0x20, 0x100]
                .into_iter()
                .enumerate()
                .map(|(index, address)| Row {
                    incoming: true,
                    address,
                    kind: if index == 2 { "Read" } else { "Call" }.into(),
                    symbol: "target".into(),
                    instruction: "call target".into(),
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
