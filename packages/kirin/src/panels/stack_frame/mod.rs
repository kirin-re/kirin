//! Stack frame layout panel for the followed program view's current function.
//!
//! Displays a proportional [`LayoutBar`] of stack-allocated variables and parameters alongside a
//! sortable [`Table`] of their offsets, sizes, types, and names. Type and Name cells can be edited
//! inline and saved to project knowledge.

mod rows;

use std::rc::Rc;
use std::sync::Arc;

use kirin_app::commands;
use kirin_app::context::ProgramContext;
use kirin_app::decompile::{self, DecompileRequest, LocalRename, LocalRetype};
use kirin_core::decompiler::DecompilerOutput;
use kirin_core::types::TypeTable;
use zgui::prelude::*;
use zgui::reactive::{RenderEffect, UnsyncCallback};

use self::rows::{FrameLayout, format_offset};
use crate::Boxed;
use crate::panels::bound::{self, Bound, BoundToggleProps, Kind, actions};
use crate::state::App;
use crate::state::panels::{PanelKind, Placement};
use crate::widgets::cell_editor::{CellEditorProps, KeyHandler, TypeCell};
use crate::widgets::icons;
use crate::widgets::layout_bar::LayoutBarProps;
use crate::widgets::notifications::Tone;
use crate::widgets::table::{Column, Empty, Sort, TableProps, TableState};
use crate::widgets::type_input::{TypeCompletion, TypeSource};

/// Kind of the Stack frame panel.
pub const KIND: PanelKind = "stack-frame";

/// Returns the description of the Stack frame panel kind.
pub fn kind() -> Kind<StackFrame> {
    Kind {
        id: KIND,
        title: Rc::new(|| tr!("panel-stack-frame")),
        placement: Placement::Detached(520.0, 420.0),
        create: Rc::new(|_, _| StackFrame::new()),
        view: Rc::new(|model, bound| {
            AnyView::new(view! { StackFrameView(model = model, bound = bound) })
        }),
        state: None,
    }
}

/// Registers the Stack frame panel kind and the command that opens one.
pub fn register() {
    bound::register(kind());
    App::get()
        .commands
        .register(&commands::STACK_FRAME, |invocation| {
            bound::add(&kind(), invocation.window);
        });
}

fn columns() -> Vec<Column> {
    vec![
        Column {
            label: tr!("stack-frame-col-offset"),
            width: 80.0,
        },
        Column {
            label: tr!("stack-frame-col-size"),
            width: 64.0,
        },
        Column {
            label: tr!("stack-frame-col-type"),
            width: 150.0,
        },
        Column {
            label: tr!("stack-frame-col-name"),
            width: 140.0,
        },
    ]
}

/// State for a Stack frame panel, preserved across view rebuilds.
#[derive(Clone, Copy)]
pub struct StackFrame {
    context: RwSignal<Option<ProgramContext>, LocalStorage>,
    function: RwSignal<Option<(String, u64)>, LocalStorage>,
    baseline: RwSignal<Option<Arc<DecompilerOutput>>, LocalStorage>,
    display: RwSignal<Option<Arc<DecompilerOutput>>, LocalStorage>,
    layout: RwSignal<Option<FrameLayout>, LocalStorage>,
    loading: RwSignal<bool, LocalStorage>,
    error: RwSignal<Option<String>, LocalStorage>,
    no_source: RwSignal<bool, LocalStorage>,
    bar_hover: RwSignal<Option<usize>, LocalStorage>,
    generation: RwSignal<u64, LocalStorage>,
    table: TableState,
    order: StoredValue<Vec<usize>, LocalStorage>,
    request: StoredValue<Option<DecompileRequest>, LocalStorage>,
    built: StoredValue<Option<(String, u64, u64, u64)>, LocalStorage>,
    editing: RwSignal<Option<(usize, usize)>, LocalStorage>,
    draft: RwSignal<String, LocalStorage>,
    field: NodeRef,
    completion: TypeCompletion,
}

impl Default for StackFrame {
    fn default() -> Self {
        Self::new()
    }
}

impl StackFrame {
    /// Creates a Stack frame panel state.
    pub fn new() -> Self {
        let cols = columns();
        let table = TableState::new(&cols);
        table.sort.set(Some((0, Sort::Ascending)));
        let this = Self {
            context: RwSignal::new_local(None),
            function: RwSignal::new_local(None),
            baseline: RwSignal::new_local(None),
            display: RwSignal::new_local(None),
            layout: RwSignal::new_local(None),
            loading: RwSignal::new_local(false),
            error: RwSignal::new_local(None),
            no_source: RwSignal::new_local(false),
            bar_hover: RwSignal::new_local(None),
            generation: RwSignal::new_local(0),
            table,
            order: StoredValue::new_local(Vec::new()),
            request: StoredValue::new_local(None),
            built: StoredValue::new_local(None),
            editing: RwSignal::new_local(None),
            draft: RwSignal::new_local(String::new()),
            field: NodeRef::new(),
            completion: TypeCompletion::default(),
        };
        let sorting = RenderEffect::new(move |_| {
            let sort = this.table.sort.get();
            let selected_slot = this
                .table
                .selected
                .get_untracked()
                .and_then(|pos| this.order.with_value(|o| o.get(pos).copied()));
            this.rebuild_order(sort);
            if let Some(slot_index) = selected_slot {
                let next_pos = this
                    .order
                    .with_value(|o| o.iter().position(|&idx| idx == slot_index));
                this.table.selected.set(next_pos);
                if let Some(pos) = next_pos {
                    this.table.reveal(pos);
                }
            }
            this.generation.update(|g| *g += 1);
        });
        on_cleanup_local(move || {
            if let Some(request) = this.request.try_update_value(Option::take).flatten() {
                request.cancel();
            }
            drop(sorting);
        });
        this
    }

    fn rebuild_order(self, sort: Option<(usize, Sort)>) {
        let next = self.layout.with_untracked(|layout| {
            let Some(layout) = layout.as_ref() else {
                return Vec::new();
            };
            let mut order: Vec<usize> = (0..layout.slots.len()).collect();
            if let Some((column, dir)) = sort {
                order.sort_by(|&a, &b| {
                    let (sa, sb) = (&layout.slots[a], &layout.slots[b]);
                    let ord = match column {
                        0 => sa.offset.cmp(&sb.offset),
                        1 => sa.size.cmp(&sb.size),
                        2 => sa.ty.cmp(&sb.ty),
                        3 => sa.name.cmp(&sb.name),
                        _ => std::cmp::Ordering::Equal,
                    }
                    .then_with(|| sa.offset.cmp(&sb.offset))
                    .then_with(|| sa.name.cmp(&sb.name));
                    match dir {
                        Sort::Ascending => ord,
                        Sort::Descending => ord.reverse(),
                    }
                });
            }
            order
        });
        self.order.set_value(next);
    }

    fn slot_at(self, position: usize) -> Option<(usize, rows::StackSlot)> {
        let index = self.order.with_value(|o| o.get(position).copied())?;
        let slot = self
            .layout
            .with_untracked(|l| l.as_ref().and_then(|l| l.slots.get(index).cloned()))?;
        Some((index, slot))
    }

    fn start_edit(self, slot_index: usize, column: usize) {
        if !matches!(column, 2 | 3) {
            return;
        }
        let current = self.layout.with_untracked(|l| {
            let slot = l.as_ref()?.slots.get(slot_index)?;
            Some(if column == 2 {
                slot.ty.clone()
            } else {
                slot.name.clone()
            })
        });
        let Some(current) = current else {
            return;
        };
        self.draft.set(current);
        self.editing.set(Some((slot_index, column)));
    }

    fn cancel_edit(self) {
        if self.editing.get_untracked().is_some() {
            self.editing.set(None);
            self.table.port.focus();
        }
    }

    fn commit_edit(self) {
        let Some((slot_index, column)) = self.editing.get_untracked() else {
            return;
        };
        self.editing.set(None);
        let value = self.draft.get_untracked();
        let trimmed = value.trim().to_owned();
        let Some(slot) = self
            .layout
            .with_untracked(|l| l.as_ref().and_then(|l| l.slots.get(slot_index).cloned()))
        else {
            return;
        };
        let unchanged = if column == 2 {
            trimmed == slot.ty.trim()
        } else {
            trimmed == slot.name
        };
        if unchanged {
            self.table.port.focus();
            return;
        }
        let Some(context) = self.context.get_untracked() else {
            return;
        };
        let window = App::get()
            .hub
            .window_of(context.source)
            .and_then(|key| {
                crate::workspace::dock::workspaces::Workspaces::get().workspace_untracked(key)
            })
            .and_then(|w| w.frame.window_id());
        let Some(source) = crate::panels::program::source(context.source) else {
            App::get()
                .notifications
                .show(window, Tone::Error, tr!("stack-frame-no-source"));
            return;
        };
        let (Some(baseline), Some(display)) =
            (self.baseline.get_untracked(), self.display.get_untracked())
        else {
            return;
        };
        let (variable, selector) =
            match decompile::fields::original_variable(&baseline, &display, slot.var_index) {
                Ok(found) => found,
                Err(error) => {
                    App::get().notifications.show(window, Tone::Error, error);
                    return;
                }
            };
        let image = context.program.id.clone();
        let program = context.program.clone();
        let func_start = baseline.function.virtual_address;
        let request = DecompileRequest::default();
        self.loading.set(true);
        spawn_local(async move {
            let worker_image = image.clone();
            let saved = crate::project::knowledge::edit(&image, move || {
                let Some(knowledge) = crate::project::knowledge::snapshot(&worker_image) else {
                    return Err(tr!("stack-frame-no-program"));
                };
                let result = if column == 2 {
                    request.retype_local(
                        &source,
                        &program,
                        &knowledge,
                        LocalRetype {
                            baseline: &baseline,
                            variable: &variable,
                            selector: &selector,
                            ty: &trimmed,
                        },
                    )
                } else {
                    request.rename_local(
                        &source,
                        &program,
                        &knowledge,
                        LocalRename {
                            baseline: &baseline,
                            variable: &variable,
                            selector: &selector,
                            name: &trimmed,
                        },
                    )
                };
                result.map(|(knowledge, output)| (Arc::new(knowledge), output))
            })
            .await;
            let _zone = zgui::reactive::enter_non_reactive_zone();
            if self.loading.try_get_untracked().is_none() {
                return;
            }
            self.loading.set(false);
            match saved {
                Ok(output) => {
                    let rev = App::get()
                        .hub
                        .knowledge(&context.program.id)
                        .map_or(0, |k| k.revision());
                    let frame = FrameLayout::from_variables(&output.display.variables);
                    self.built.set_value(Some((
                        context.program.id.clone(),
                        context.program.revision,
                        func_start,
                        rev,
                    )));
                    self.baseline.set(Some(Arc::new(output.baseline)));
                    self.display.set(Some(Arc::new(output.display)));
                    self.layout.set(Some(frame));
                    self.bar_hover.set(None);
                    self.rebuild_order(self.table.sort.get_untracked());
                    self.generation.update(|g| *g += 1);
                    self.table.port.focus();
                }
                Err(error) => {
                    App::get().notifications.show(window, Tone::Error, error);
                }
            }
        });
    }

    fn clear_output(self) {
        self.cancel_request();
        self.built.set_value(None);
        self.function.set(None);
        self.baseline.set(None);
        self.display.set(None);
        self.layout.set(None);
        self.editing.set(None);
        self.loading.set(false);
        self.error.set(None);
        self.no_source.set(false);
        self.table.selected.set(None);
        self.rebuild_order(self.table.sort.get_untracked());
        self.generation.update(|g| *g += 1);
    }

    fn refresh(self, context: Option<ProgramContext>) {
        self.context.set(context.clone());
        let Some(context) = context else {
            self.clear_output();
            return;
        };
        let app = App::get();
        let func_start =
            decompile::function_for_address(&context.program, context.address(), None, false);
        let Some(func_start) = func_start else {
            self.clear_output();
            return;
        };
        let knowledge = app.hub.knowledge(&context.program.id);
        let knowledge_rev = knowledge.as_ref().map_or(0, |k| k.revision());
        let key = (
            context.program.id.clone(),
            context.program.revision,
            func_start,
            knowledge_rev,
        );
        if self.built.with_value(|b| b.as_ref() == Some(&key)) {
            return;
        }
        self.built.set_value(Some(key.clone()));
        let func_name = context
            .program
            .function_at(func_start)
            .map_or_else(|| format!("sub_{func_start:x}"), |f| f.name.clone());
        self.function.set(Some((func_name, func_start)));
        self.editing.set(None);
        self.cancel_request();
        let Some(source) = crate::panels::program::source(context.source) else {
            self.baseline.set(None);
            self.display.set(None);
            self.layout.set(None);
            self.loading.set(false);
            self.error.set(None);
            self.no_source.set(true);
            self.table.selected.set(None);
            self.rebuild_order(self.table.sort.get_untracked());
            self.generation.update(|g| *g += 1);
            return;
        };
        self.no_source.set(false);
        self.error.set(None);
        self.loading.set(true);
        let request = DecompileRequest::default();
        self.request.set_value(Some(request.clone()));
        let program = context.program.clone();
        spawn_local(async move {
            let result = zgui::reactive::blocking(move || {
                request.run_with_knowledge(&source, &program, func_start, knowledge.as_deref())
            })
            .await;
            let _zone = zgui::reactive::enter_non_reactive_zone();
            if self.built.with_value(|b| b.as_ref() != Some(&key)) {
                return;
            }
            self.loading.set(false);
            match result {
                Ok(output) => {
                    let frame = FrameLayout::from_variables(&output.display.variables);
                    self.baseline.set(Some(Arc::new(output.baseline)));
                    self.display.set(Some(Arc::new(output.display)));
                    self.layout.set(Some(frame));
                    self.table.selected.set(None);
                    self.bar_hover.set(None);
                    self.rebuild_order(self.table.sort.get_untracked());
                    self.generation.update(|g| *g += 1);
                }
                Err(error) => {
                    self.baseline.set(None);
                    self.display.set(None);
                    self.layout.set(None);
                    self.error.set(Some(error));
                    self.table.selected.set(None);
                    self.rebuild_order(self.table.sort.get_untracked());
                    self.generation.update(|g| *g += 1);
                }
            }
        });
    }

    fn cancel_request(self) {
        if let Some(request) = self.request.try_update_value(Option::take).flatten() {
            request.cancel();
        }
    }
}

#[component]
fn StackFrameView(model: StackFrame, bound: Bound) -> impl IntoView {
    let app = App::get();
    let sync = RenderEffect::new(move |_| {
        let context = bound.retained.get();
        if let Some(c) = &context {
            let _ = app.hub.knowledge(&c.program.id).map(|k| k.revision());
        }
        model.refresh(context);
    });
    on_cleanup_local(move || drop(sync));

    let count = Signal::derive_local(move || {
        model
            .layout
            .with(|l| l.as_ref().map_or(0, |l| l.slots.len()))
    });
    let empty: Signal<Empty, LocalStorage> = Signal::derive_local(move || {
        if model.context.with(Option::is_none) {
            return Some((
                icons::LAYERS,
                tr!("stack-frame-no-program"),
                tr!("stack-frame-no-program-detail"),
            ));
        }
        if model.function.with(Option::is_none) {
            return Some((
                icons::LAYERS,
                tr!("stack-frame-no-function"),
                tr!("stack-frame-no-function-detail"),
            ));
        }
        if model.no_source.get() {
            return Some((
                icons::LAYERS,
                tr!("stack-frame-no-source"),
                tr!("stack-frame-no-source-detail"),
            ));
        }
        if model.loading.get() && model.layout.with(Option::is_none) {
            return Some((icons::LAYERS, tr!("stack-frame-loading"), String::new()));
        }
        if let Some(error) = model.error.get() {
            return Some((icons::TRIANGLE_ALERT, tr!("stack-frame-failed"), error));
        }
        if count.get() == 0 {
            return Some((
                icons::LAYERS,
                tr!("stack-frame-empty"),
                tr!("stack-frame-empty-detail"),
            ));
        }
        None
    });

    let total = Signal::derive_local(move || {
        model
            .layout
            .with(|l| l.as_ref().map_or(1, |l| l.total_size.max(1)))
    });
    let spans = Signal::derive_local(move || {
        model
            .layout
            .with(|l| l.as_ref().map_or_else(Vec::new, |l| l.spans.clone()))
    });
    let selected_slots = Signal::derive_local(move || {
        let Some(pos) = model.table.selected.get() else {
            return Vec::new();
        };
        model
            .order
            .with_value(|o| o.get(pos).copied())
            .into_iter()
            .collect()
    });
    let detail = Signal::derive_local(move || {
        let hover = model.bar_hover.get();
        let selected = model
            .table
            .selected
            .get()
            .and_then(|pos| model.order.with_value(|o| o.get(pos).copied()));
        let index = hover.or(selected);
        model
            .layout
            .with(|l| {
                let slot = l.as_ref()?.slots.get(index?)?;
                let ty = if slot.ty.is_empty() {
                    String::new()
                } else {
                    format!("  ·  {}", slot.ty)
                };
                Some(format!(
                    "{}{ty}  ·  {} ({:#x} B)",
                    slot.name,
                    format_offset(slot.offset),
                    slot.size
                ))
            })
            .unwrap_or_else(|| tr!("stack-frame-bar-hover"))
    });
    let summary = Signal::derive_local(move || {
        model
            .layout
            .with(|l| {
                let l = l.as_ref()?;
                Some(tr!(
                    "stack-frame-bar-summary",
                    size = format!("{:#x}", l.total_size),
                    slots = l.slots.len()
                ))
            })
            .unwrap_or_default()
    });
    let on_bar_select = UnsyncCallback::new(move |(slot_index, _): (usize, Modifiers)| {
        let pos = model
            .order
            .with_value(|o| o.iter().position(|&idx| idx == slot_index));
        if let Some(pos) = pos {
            model.table.selected.set(Some(pos));
            model.table.reveal(pos);
        }
    });

    let cell = Rc::new(move |position: usize, column: usize| cell(model, position, column));
    let menu = Rc::new(move |position: usize| {
        let context = model.context.get_untracked()?;
        let (_, slot) = model.slot_at(position)?;
        Some((context, slot.address?))
    });
    let activate = UnsyncCallback::new(move |position: usize| {
        if let Some(context) = model.context.get_untracked()
            && let Some((_, slot)) = model.slot_at(position)
            && let Some(address) = slot.address
        {
            actions::go(&context, address, false);
        }
    });

    view! {
        column(class = "kirin-table", style = "flex: 1; min-height: 0;") {
            row(class = "kirin-table__toolbar") {
                text(class = "kirin-table__address kirin-ellipsis", style = "flex: 1; min-width: 0;") {{move || {
                    model.function.with(|f| match f {
                        Some((name, start)) => format!("{name} (0x{start:x})"),
                        None => tr!("panel-stack-frame"),
                    })
                }}}
                BoundToggle(bound = bound)
            }
            if move || count.get() > 0 {
                LayoutBar(
                    total = total,
                    spans = spans,
                    selected = selected_slots,
                    detail = detail,
                    summary = summary,
                    hover = model.bar_hover,
                    on_select = on_bar_select
                )
            } else {}
            Table(
                state = model.table,
                columns = columns(),
                count = count,
                generation = model.generation,
                cell = cell,
                menu = menu,
                empty = empty,
                on_activate = activate,
                label = tr!("panel-stack-frame")
            )
            row(class = "kirin-table__footer") {
                text {{move || tr!("stack-frame-footer-count", count = count.get())}}
            }
        }
    }
}

fn cell(model: StackFrame, position: usize, column: usize) -> AnyView {
    let Some((slot_index, slot)) = model.slot_at(position) else {
        return view! { text(class = "kirin-table__td kirin-ellipsis") {""} }.boxed();
    };
    let editable = matches!(column, 2 | 3);
    if !editable {
        let (text, tone) = match column {
            0 => (format_offset(slot.offset), Some("muted")),
            1 => (format!("{:#x}", slot.size), Some("muted")),
            _ => (String::new(), None),
        };
        return view! {
            text(
                class = "kirin-table__td kirin-ellipsis",
                attr:data-tone = tone.map(str::to_owned),
                attr:data-mono = String::new()
            ) {{text}}
        }
        .boxed();
    }
    let text = if column == 2 { slot.ty } else { slot.name };
    let is_editing = move || model.editing.get() == Some((slot_index, column));
    view! {
        box(
            class = "kirin-table__td",
            class:kirin-cell-editing = is_editing,
            style = "display: flex; align-items: center; min-width: 0;",
            on:double_click = move |ev| {
                ev.stop_propagation();
                model.start_edit(slot_index, column);
            }
        ) {
            if move || is_editing() {
                SlotEditor(model = model, column = column)
            } else {
                text(class = "kirin-ellipsis", style = "width: 100%;", attr:data-mono = String::new()) {{text.clone()}}
            }
        }
    }
    .boxed()
}

#[component]
fn SlotEditor(model: StackFrame, column: usize) -> impl IntoView {
    let on_key: KeyHandler = Rc::new(move |ev| {
        if column == 2 && model.completion.showing_untracked() {
            return;
        }
        match &ev.key {
            Key::Named(NamedKey::Enter) => {
                ev.prevent_default();
                ev.stop_propagation();
                model.commit_edit();
            }
            Key::Named(NamedKey::Escape) => {
                ev.prevent_default();
                ev.stop_propagation();
                model.cancel_edit();
            }
            _ => {}
        }
    });
    let on_blur = UnsyncCallback::new(move |()| {
        if column == 2 && model.completion.showing_untracked() {
            return;
        }
        model.commit_edit();
    });

    if column == 2 {
        let context = model.context.get_untracked();
        let layout = context
            .as_ref()
            .map_or_else(kirin_core::data::DataLayout::default, |c| c.program.layout);
        let types: TypeSource = Rc::new(move || {
            let Some(context) = model.context.get_untracked() else {
                return Arc::new(TypeTable::default());
            };
            App::get()
                .hub
                .knowledge(&context.program.id)
                .map_or_else(
                    || Arc::new(TypeTable::default()),
                    |k| k.types(&context.program),
                )
        });
        let type_cell = TypeCell {
            types,
            layout,
            completion: model.completion,
            on_submit: Some(UnsyncCallback::new(move |()| model.commit_edit())),
        };
        view! {
            CellEditor(
                value = model.draft,
                field = model.field,
                label = tr!("stack-frame-col-type"),
                type_cell = type_cell,
                on_key = on_key,
                on_blur = on_blur
            )
        }
        .boxed()
    } else {
        view! {
            CellEditor(
                value = model.draft,
                field = model.field,
                label = tr!("stack-frame-col-name"),
                on_key = on_key,
                on_blur = on_blur
            )
        }
        .boxed()
    }
}
