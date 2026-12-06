//! Shows the Strings window, which lists every string the program defines.
//!
//! The table can be filtered and sorted. Each program view has at most one nonmodal Strings
//! window. Selecting a row navigates that view, and the table rebuilds when analysis or
//! knowledge changes.

use crate::{panel_hub, panels::program::ProgramPanel, project::knowledge};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    component::{
        ActiveTheme, IconName, Sizable, TitleBar,
        button::{Button, ButtonVariants},
        input::{Input, InputEvent, InputState},
        menu::PopupMenu,
        table::{Column, ColumnSort, DataTable, TableDelegate, TableEvent, TableState},
    },
    *,
};
use kirin_app::{
    context::ProgramContext,
    strings::{self, Row},
};
use std::{collections::BTreeMap, sync::Arc};

actions!(strings_window, [CloseStrings]);

#[derive(Default)]
struct Windows(BTreeMap<u64, (AnyWindowHandle, WeakEntity<Strings>)>);
impl Global for Windows {}

/// Installs the open-window state and its close key.
pub fn init(cx: &mut App) {
    cx.set_global(Windows::default());
    cx.bind_keys([KeyBinding::new(
        "escape",
        CloseStrings,
        Some("StringsWindow"),
    )]);
}

/// Opens or raises the Strings window for the program view of `context`.
pub fn open(context: ProgramContext, view: WeakEntity<ProgramPanel>, cx: &mut App) {
    let key = context.source;

    if let Some((handle, entity)) = cx.global::<Windows>().0.get(&key).cloned()
        && entity
            .update(cx, |this, cx| {
                this.view = view.clone();
                this.show(context.clone(), cx);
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
                size(px(900.), px(600.)),
                cx,
            ))),
            window_min_size: Some(size(px(480.), px(300.))),
            kind: WindowKind::Floating,
            focus: true,
            titlebar: None,
            window_decorations: Some(WindowDecorations::Client),
            window_background: WindowBackgroundAppearance::Transparent,
            ..TitleBar::window_options()
        },
        cx,
        |window, cx| {
            window.set_window_title(&format!("Strings: {}", context.program.name));
            cx.new(|cx| Strings::new(context, view, window, cx))
        },
    );

    match result {
        Ok((handle, entity)) => {
            cx.global_mut::<Windows>()
                .0
                .insert(key, (handle, entity.downgrade()));
        }
        Err(error) => log::warn!(target: "kirin::ui", "Could not open strings: {error}"),
    }
}

const COLUMNS: [(&str, &str, f32); 6] = [
    ("address", "Address", 120.),
    ("name", "Name", 150.),
    ("region", "Region", 90.),
    ("length", "Length", 76.),
    ("references", "Xrefs", 72.),
    ("string", "String", 560.),
];
const STRING: usize = 5;

struct Rows {
    context: Option<ProgramContext>,
    rows: Vec<Row>,
    search: Vec<String>,
    visible: Vec<usize>,
    sort: Option<(usize, ColumnSort)>,

    /// Address of the selected string, kept through sorting and rebuilds.
    selected: Option<u64>,
    restoring_selection: bool,
}

impl Rows {
    fn filter(&mut self, query: &str) {
        let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
        self.visible = self
            .search
            .iter()
            .enumerate()
            .filter_map(|(i, text)| words.iter().all(|word| text.contains(word)).then_some(i))
            .collect();
        self.sort_visible();
    }

    fn sort_visible(&mut self) {
        let rows = &self.rows;
        let Some((column, direction)) = self.sort.filter(|(_, d)| *d != ColumnSort::Default) else {
            self.visible.sort_unstable();
            return;
        };
        self.visible.sort_unstable_by(|&a, &b| {
            let (left, right) = (&rows[a], &rows[b]);
            let order = match column {
                0 => left.address.cmp(&right.address),
                1 => left.label.cmp(&right.label),
                2 => left.region.cmp(&right.region),
                3 => left.length.cmp(&right.length),
                4 => left.references.cmp(&right.references),
                _ => left.text.cmp(&right.text),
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
            0 => format!("0x{:x}", row.address),
            1 => row.label.clone(),
            2 => row.region.clone(),
            3 => row.length.to_string(),
            4 => row.references.to_string(),
            _ => match row.encoding {
                kirin_core::data::Encoding::Ascii => row.text.clone(),
                _ => format!("{} ({})", row.text, row.encoding_label()),
            },
        }
    }

    fn position(&self, address: u64) -> Option<usize> {
        self.visible
            .iter()
            .position(|&index| self.rows[index].address == address)
    }
}

impl TableDelegate for Rows {
    fn columns_count(&self, _: &App) -> usize {
        COLUMNS.len()
    }

    fn rows_count(&self, _: &App) -> usize {
        self.visible.len()
    }

    fn column(&self, i: usize, _: &App) -> Column {
        let (key, label, width) = COLUMNS[i];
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
            let rows = table.delegate();
            if let Some(row) = rows.selected.and_then(|address| rows.position(address)) {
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
                "No strings",
                Some("Analysis found no strings, and none are defined. Press A at an address to define one.".into()),
                cx,
            )
        } else {
            crate::widgets::panel_state::empty(
                IconName::Search,
                crate::widgets::panel_state::Tone::Neutral,
                "No matching strings",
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
        let theme = cx.theme();
        let syntax = |name: &str| theme.highlight_theme.style(name).and_then(|s| s.color);
        let unreferenced = col == 4 && self.rows[self.visible[row]].references == 0;
        let color = match col {
            _ if unreferenced => Some(theme.muted_foreground),
            0 | 3 | 4 => syntax("number"),
            1 => syntax("variable"),
            2 => Some(theme.muted_foreground),
            _ => syntax("string"),
        };
        div()
            .text_sm()
            .when(col != 2, |d| {
                d.font_family(cx.theme().mono_font_family.clone())
            })
            .when(col == STRING, |d| d.whitespace_nowrap().text_ellipsis())
            .when_some(color, |d, color| d.text_color(color))
            .child(self.cell(row, col))
    }
}

struct Strings {
    context: ProgramContext,
    view: WeakEntity<ProgramPanel>,

    /// Program and knowledge revision that the rows were built from.
    built: Option<(Arc<kirin_core::program::Program>, u64)>,
    closed: bool,
    query: Entity<InputState>,
    table: Entity<TableState<Rows>>,
    focus: FocusHandle,
}

impl Strings {
    fn new(
        context: ProgramContext,
        view: WeakEntity<ProgramPanel>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        let query = cx.new(|cx| InputState::new(window, cx).placeholder("Filter strings…"));
        let table = cx.new(|cx| {
            TableState::new(
                Rows {
                    context: None,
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
        window.focus(&query.focus_handle(cx), cx);
        let key = context.source;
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
        cx.subscribe(&table, |this, table, event: &TableEvent, cx| match event {
            TableEvent::ClearSelection => {
                table.update(cx, |table, _| table.delegate_mut().selected = None);
            }
            TableEvent::SelectRow(index) | TableEvent::DoubleClickedRow(index) => {
                let (address, restoring) = table.update(cx, |table, _| {
                    let rows = table.delegate_mut();
                    let address = rows.visible.get(*index).map(|&i| rows.rows[i].address);
                    rows.selected = address;
                    (address, std::mem::take(&mut rows.restoring_selection))
                });

                if let Some(address) = address.filter(|_| !restoring) {
                    this.navigate(address, cx);
                }
            }
            _ => {}
        })
        .detach();
        cx.observe(&panel_hub::hub(cx), |this, _, cx| this.sync(cx))
            .detach();
        let mut this = Self {
            context: context.clone(),
            view,
            built: None,
            closed: false,
            query,
            table,
            focus,
        };
        this.show(context, cx);
        this
    }

    fn navigate(&mut self, address: u64, cx: &mut Context<Self>) {
        if self.closed {
            return;
        }
        let _ = self
            .view
            .update(cx, |panel, cx| panel.navigate(address, cx));
    }

    // Follows the latest program of the program view as analysis or knowledge changes it.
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
            self.show(current, cx);
        }
        cx.notify();
    }

    fn show(&mut self, context: ProgramContext, cx: &mut Context<Self>) {
        self.closed = false;
        let revision = knowledge::snapshot(&context.program.image, cx)
            .as_ref()
            .map_or(0, |k| k.revision());
        let unchanged = self.built.as_ref().is_some_and(|(program, built)| {
            Arc::ptr_eq(program, &context.program) && *built == revision
        });
        self.context = context.clone();

        if unchanged {
            return;
        }
        self.built = Some((context.program.clone(), revision));
        let knowledge = knowledge::snapshot(&context.program.image, cx);
        let rows = strings::rows(&context.program, &context.references, knowledge.as_deref());
        let search = rows.iter().map(Row::search_text).collect();
        let query = self.query.read(cx).value();
        self.table.update(cx, |table, cx| {
            let previous = table.delegate();
            let mut delegate = Rows {
                context: Some(context),
                rows,
                search,
                visible: Vec::new(),
                sort: previous.sort,
                selected: previous.selected,
                restoring_selection: false,
            };
            delegate.filter(&query);
            let selected = delegate
                .selected
                .and_then(|address| delegate.position(address));
            *table.delegate_mut() = delegate;

            match selected {
                Some(row) => {
                    table.delegate_mut().restoring_selection = true;
                    table.set_selected_row(row, cx);
                }
                None => {
                    table.delegate_mut().selected = None;
                    table.clear_selection(cx);
                }
            }
            table.refresh(cx);
            cx.notify();
        });
        cx.notify();
    }

    fn footer(&self, cx: &App) -> String {
        let rows = self.table.read(cx).delegate();
        let total = rows.rows.len();
        let mut text = if rows.visible.len() == total {
            format!("{total} strings")
        } else {
            format!("{} of {total} strings", rows.visible.len())
        };
        if self.closed {
            text.push_str(". Program view closed");
        }
        text
    }
}

impl Render for Strings {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let radii = gpui_kit::component::window_corner_radii(window, cx);
        let theme = cx.theme();
        div()
            .key_context("StringsWindow")
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.background)
            .text_color(theme.foreground)
            .rounded_tl(radii.top_left)
            .rounded_tr(radii.top_right)
            .rounded_bl(radii.bottom_left)
            .rounded_br(radii.bottom_right)
            .on_action(cx.listener(|_, _: &CloseStrings, window, _| window.remove_window()))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                // Down in the filter field moves focus into the table.
                if event.keystroke.key == "down"
                    && this.query.focus_handle(cx).is_focused(window)
                    && !this.table.read(cx).delegate().visible.is_empty()
                {
                    let focus = this.table.focus_handle(cx);
                    window.focus(&focus, cx);
                    this.table
                        .update(cx, |table, cx| table.set_selected_row(0, cx));
                    cx.stop_propagation();
                }
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .h_8()
                    .px_2()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(
                        div()
                            .id("strings-drag")
                            .flex_1()
                            .text_sm()
                            .child(format!("Strings: {}", self.context.program.name))
                            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                                window.start_window_move();
                                cx.stop_propagation();
                            }),
                    )
                    .child(
                        Button::new("close-strings")
                            .small()
                            .ghost()
                            .icon(IconName::Close)
                            .tooltip("Close strings")
                            .on_click(|_, window, _| window.remove_window()),
                    ),
            )
            .child(div().p_2().child(Input::new(&self.query).small()))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .child(DataTable::new(&self.table).bordered(false).small()),
            )
            .child(
                div()
                    .px_2()
                    .py_1()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .border_t_1()
                    .border_color(theme.border)
                    .child(self.footer(cx)),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kirin_core::data::Encoding;

    fn row(address: u64, text: &str, references: usize) -> Row {
        Row {
            address,
            length: text.len() as u64 + 1,
            encoding: Encoding::Ascii,
            text: text.into(),
            label: format!("s_{address:x}"),
            region: ".rodata".into(),
            references,
        }
    }

    #[core::prelude::v1::test]
    fn filter_matches_every_word_and_sorting_keeps_the_selected_string() {
        let rows = vec![
            row(0x30, "usage: %s", 2),
            row(0x10, "error: %s", 5),
            row(0x20, "no such file", 0),
        ];
        let mut table = Rows {
            context: None,
            search: rows.iter().map(Row::search_text).collect(),
            rows,
            visible: Vec::new(),
            sort: Some((4, ColumnSort::Descending)),
            selected: Some(0x30),
            restoring_selection: false,
        };
        table.filter("");
        assert_eq!(table.visible, [1, 0, 2]);
        assert_eq!(table.position(0x30), Some(1));
        table.filter("%s ERR");
        assert_eq!(table.visible, [1]);
        table.sort = Some((0, ColumnSort::Ascending));
        table.filter("");
        assert_eq!(table.visible, [1, 2, 0]);
    }
}
