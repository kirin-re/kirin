//! Shows the Types window, which edits the user types of a program.
//!
//! Types are edited as a layout, with fields at offsets, a layout bar and enumeration members,
//! or as C. Every edit is a single project transaction, so project undo covers it and data
//! typed with the type follows.

mod bar;
mod grid;
mod import;
mod view;

use crate::{
    panel_hub,
    project::knowledge,
    widgets::{alerts, type_completion::TypeList},
};
use gpui_kit::component::list::ListState;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    component::{
        ActiveTheme, Disableable, IconName, Selectable, Sizable, TitleBar,
        button::{Button, ButtonVariants},
        checkbox::Checkbox,
        input::{Editor, EditorState, Input, InputEvent, InputState},
        menu::{ContextMenuExt, DropdownMenu, PopupMenuItem},
        tab::{Tab, TabBar},
    },
    *,
};
use kirin_app::{context::ProgramContext, knowledge::types::TypeEdit, types::c};
use kirin_core::{
    data::DataLayout,
    program::Program,
    types::{
        EnumMember, Field, Provenance, Spelling, TypeDef, TypeExpr, TypeId, TypeKind, TypeTable,
        identifier,
    },
};
use std::{collections::BTreeMap, sync::Arc};

actions!(types_window, [CloseTypes, ApplyCode]);
#[derive(Default)]
struct Windows(BTreeMap<String, (AnyWindowHandle, WeakEntity<TypesWindow>)>);
impl Global for Windows {}

/// Installs the open-window state and its keys.
pub fn init(cx: &mut App) {
    cx.set_global(Windows::default());
    let apply = crate::keybindings::fixed("secondary-s", ApplyCode, Some("TypesCode"), cx);
    cx.bind_keys([
        KeyBinding::new("escape", CloseTypes, Some("TypesWindow")),
        apply,
    ]);
}

/// Opens or raises the Types window of a program and selects `select` if given.
pub fn open(context: ProgramContext, select: Option<TypeId>, cx: &mut App) {
    let image = context.program.image.clone();

    if let Some((handle, view)) = cx.global::<Windows>().0.get(&image).cloned()
        && handle
            .update(cx, |_, window, cx| {
                window.activate_window();

                if let Some(id) = select {
                    let _ = view.update(cx, |this, cx| this.select(Some(id), window, cx));
                }
            })
            .is_ok()
    {
        return;
    }
    let title = format!("Types: {}", context.program.name);
    let result = gpui_kit::open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(1020.), px(640.)),
                cx,
            ))),
            window_min_size: Some(size(px(640.), px(400.))),
            kind: WindowKind::Floating,
            focus: true,
            is_minimizable: false,
            titlebar: None,
            window_decorations: Some(WindowDecorations::Client),
            window_background: WindowBackgroundAppearance::Transparent,
            ..TitleBar::window_options()
        },
        cx,
        |window, cx| {
            window.set_window_title(&title);
            cx.new(|cx| TypesWindow::new(title, context, select, window, cx))
        },
    );

    match result {
        Ok((handle, view)) => {
            cx.global_mut::<Windows>()
                .0
                .insert(image, (handle, view.downgrade()));
        }
        Err(error) => log::warn!(target: "kirin::ui", "Could not open the Types window: {error}"),
    }
}

/// Copies the type `id` as C to the clipboard.
pub fn copy_as_c(program: &Program, id: TypeId, cx: &mut App) {
    if let Some(text) = c_text(program, id, cx) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }
}

fn c_text(program: &Program, id: TypeId, cx: &App) -> Option<String> {
    let document = knowledge::snapshot(&program.image, cx)?;
    let table = document.types(program);
    table.get(id)?;
    Some(table.to_c(id, program.layout, true))
}

/// Deletes the type `id` and untypes the data typed with it.
///
/// Refuses with a warning toast if another type uses `id`.
pub fn delete(context: ProgramContext, id: TypeId, window: &mut Window, cx: &mut App) {
    let Some(document) = knowledge::snapshot(&context.program.image, cx) else {
        return;
    };
    let table = document.types(&context.program);
    let Some(def) = table.get(id) else {
        return;
    };
    let name = def.name.clone();
    let uses = document.type_uses(&context.program, id).unwrap_or_default();

    if let Some(user) = uses.types.first() {
        let user = table.get(*user).map_or("another type", |d| d.name.as_str());
        alerts::toast(
            window,
            alerts::Tone::Warning,
            format!("{name} is used by {user}; change or delete that first."),
            cx,
        );
        return;
    }
    let label = if uses.data.is_empty() {
        format!("Delete type {name}")
    } else {
        format!("Delete type {name} and untype {} items", uses.data.len())
    };
    commit(
        context,
        label,
        vec![TypeEdit::Remove(id)],
        window,
        cx,
        |_, _, _| {},
    );
}

/// Applies `edits` as a single transaction on the project of the image in `context`.
///
/// `done` receives the error, if any.
pub fn commit(
    context: ProgramContext,
    label: String,
    edits: Vec<TypeEdit>,
    window: &mut Window,
    cx: &mut App,
    done: impl FnOnce(Option<String>, &mut Window, &mut App) + 'static,
) {
    let image = context.program.image.clone();
    let baseline = panel_hub::hub(cx)
        .read(cx)
        .expanded
        .get(&image)
        .map(|entry| entry.0.program.clone());
    let (Some(baseline), Some(document), true) = (
        baseline,
        knowledge::snapshot(&image, cx),
        knowledge::ready(&image, cx),
    ) else {
        done(
            Some("The project is busy or its program is closed.".into()),
            window,
            cx,
        );
        return;
    };
    let revision = document.revision();
    panel_hub::hub(cx).update(cx, |hub, cx| {
        if let Some(state) = hub.knowledge.get_mut(&image) {
            state.busy = true;
        }
        cx.notify();
    });
    let work = cx
        .background_executor()
        .spawn(async move { document.edit_types(revision, &baseline, &label, &edits) });
    window
        .spawn(cx, async move |cx| {
            let result = work.await;
            let _ = cx.update(|window, cx| {
                let error = knowledge::finish(&image, result, false, cx);
                done(error, window, cx);
            });
        })
        .detach();
}

// C source to import, pasted or opened from a file, with a preview of what it defines.
struct Import {
    code: Entity<EditorState>,

    /// Origin of the text, recorded as provenance.
    source: String,
    preview: Result<c::Parsed, String>,
    _subscription: Subscription,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum View {
    Layout,
    C,
}

/// Kind of type that New creates.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum NewKind {
    Struct,
    Union,
    Enum,
    Typedef,
}
impl NewKind {
    /// Lists every kind with its menu label.
    pub const ALL: [(NewKind, &'static str); 4] = [
        (NewKind::Struct, "Structure"),
        (NewKind::Union, "Union"),
        (NewKind::Enum, "Enumeration"),
        (NewKind::Typedef, "Typedef"),
    ];
}

/// Opens the Types window of a program and creates a type of `kind` in it.
pub fn create(context: ProgramContext, kind: NewKind, cx: &mut App) {
    let image = context.program.image.clone();
    open(context, None, cx);
    let Some((handle, view)) = cx.global::<Windows>().0.get(&image).cloned() else {
        return;
    };

    // Create the type after the first frame of the window, so its inputs can take focus.
    cx.defer(move |cx| {
        let _ = handle.update(cx, |_, window, cx| {
            let _ = view.update(cx, |this, cx| this.create(kind, window, cx));
        });
    });
}

//
// MARK: Window
//
struct TypesWindow {
    title: String,
    image: String,
    context: ProgramContext,
    focus: FocusHandle,
    selected: Option<TypeId>,
    view: View,
    name: Entity<InputState>,
    size: Entity<InputState>,
    comment: Entity<InputState>,

    /// Input for the target type of a typedef.
    target: Entity<InputState>,
    code: Entity<EditorState>,

    /// Cell cursor of the layout table.
    cursor: Option<grid::Cursor>,

    /// Layout table cell being edited, if any.
    editing: Option<grid::Cursor>,

    /// Input for the layout table cell being edited.
    cell: Entity<InputState>,
    tab_origin: Option<grid::Column>,

    /// Indices of the fields or members selected in addition to the cursor row.
    marked: std::collections::BTreeSet<usize>,

    /// Row where a Shift range selection started.
    anchor: Option<grid::Key>,

    /// Cell edits typed while a save was still landing, applied in order afterwards.
    queued: Vec<(grid::Cursor, String, grid::Move)>,

    /// Type-name completion for the Type cell.
    cell_types: Entity<ListState<TypeList>>,

    /// Type-name completion for the typedef target.
    target_types: Entity<ListState<TypeList>>,
    grid_focus: FocusHandle,
    grid_scroll: UniformListScrollHandle,

    /// Bounds of the layout bar.
    bar_bounds: Bounds<Pixels>,

    /// Index of the field under the pointer in the layout bar.
    bar_hover: Option<usize>,

    /// Sidebar width and the width left for the editor, derived from the window size.
    widths: (f32, f32),

    /// Import C page, or `None` while it is closed.
    import: Option<Import>,

    /// Text the C view last showed, used to tell user edits from a reload.
    code_shown: String,

    /// Definition that the inputs were loaded from.
    loaded: Option<(TypeId, TypeDef)>,
    revision: u64,
    busy: bool,

    /// If true, the project changed underneath and the window reloads on the next frame.
    stale: bool,

    /// If true, the name input is selected for typing once the type being created is saved.
    name_next: bool,

    /// If true, a truncation awaits confirmation, and header inputs do not save on blur.
    truncating: bool,
    error: Option<String>,
    _subscriptions: Vec<Subscription>,
}

impl TypesWindow {
    fn new(
        title: String,
        context: ProgramContext,
        select: Option<TypeId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let input = |placeholder: &str, window: &mut Window, cx: &mut Context<Self>| {
            let placeholder = placeholder.to_owned();
            cx.new(|cx| InputState::new(window, cx).placeholder(placeholder))
        };
        let name = input("Name", window, cx);
        let size = input("Size", window, cx);
        let comment = input("Add a description", window, cx);
        let target = input("Type, such as u32 or struct Node *", window, cx);
        let cell = input("", window, cx);
        let code = cx.new(|cx| EditorState::new(window, cx).language("c"));
        let types = {
            let weak = cx.weak_entity();
            let fallback = context.program.types.clone();
            std::rc::Rc::new(move |cx: &App| {
                weak.upgrade()
                    .map_or_else(|| (*fallback).clone(), |this| this.read(cx).table(cx))
            }) as crate::widgets::type_completion::Source
        };
        let layout = context.program.layout;
        let cell_types = crate::widgets::type_completion::list(
            &cell,
            Default::default(),
            layout,
            types.clone(),
            window,
            cx,
        );
        let target_types = crate::widgets::type_completion::list(
            &target,
            Default::default(),
            layout,
            types,
            window,
            cx,
        );
        let mut subscriptions = vec![cx.observe(&panel_hub::hub(cx), |this: &mut Self, _, cx| {
            this.pending_refresh(cx);
            cx.notify();
        })];

        // Header inputs save on Enter and when focus leaves them.
        for input in [&name, &size, &comment] {
            subscriptions.push(cx.subscribe_in(
                input,
                window,
                |this, _, event: &InputEvent, window, cx| {
                    if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                        this.save_header(window, cx);
                    }
                },
            ));
        }
        subscriptions.push(cx.subscribe_in(
            &target,
            window,
            |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                    this.save_target(window, cx);
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &cell,
            window,
            |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { shift, .. } => this.commit_edit(
                    if *shift {
                        grid::Move::Up
                    } else {
                        grid::Move::Down
                    },
                    window,
                    cx,
                ),
                // Clicking elsewhere saves what was typed.
                InputEvent::Blur => this.commit_edit(grid::Move::Stay, window, cx),
                _ => {}
            },
        ));
        let image = context.program.image.clone();
        let mut this = Self {
            title,
            image,
            context,
            focus,
            selected: None,
            view: View::Layout,
            name,
            size,
            comment,
            target,
            code,
            cursor: None,
            editing: None,
            cell,
            tab_origin: None,
            marked: Default::default(),
            anchor: None,
            queued: Vec::new(),
            cell_types,
            target_types,
            grid_focus: cx.focus_handle(),
            grid_scroll: UniformListScrollHandle::new(),
            bar_bounds: Bounds::default(),
            bar_hover: None,
            widths: (280., 1000.),
            import: None,
            code_shown: String::new(),
            loaded: None,
            revision: 0,
            busy: false,
            stale: false,
            name_next: false,
            truncating: false,
            error: None,
            _subscriptions: subscriptions,
        };
        let first = select.or_else(|| this.sorted(cx).first().map(|(id, _)| *id));
        this.select(first, window, cx);
        this
    }

    fn program(&self, cx: &App) -> Option<Arc<Program>> {
        panel_hub::hub(cx)
            .read(cx)
            .expanded
            .get(&self.image)
            .map(|entry| entry.0.program.clone())
    }

    fn layout(&self) -> DataLayout {
        self.context.program.layout
    }

    fn table(&self, cx: &App) -> TypeTable {
        match (knowledge::snapshot(&self.image, cx), self.program(cx)) {
            (Some(document), Some(program)) => document.types(&program),
            _ => (*self.context.program.types).clone(),
        }
    }

    fn sorted(&self, cx: &App) -> Vec<(TypeId, TypeDef)> {
        let mut types: Vec<_> = self
            .table(cx)
            .iter()
            .map(|(id, def)| (id, def.clone()))
            .collect();
        types.sort_by_key(|(_, def)| def.name.to_lowercase());
        types
    }

    fn ready(&self, cx: &App) -> bool {
        knowledge::ready(&self.image, cx) && self.program(cx).is_some() && !self.busy
    }

    fn current(&self, cx: &App) -> Option<(TypeId, TypeDef)> {
        let id = self.selected?;
        self.table(cx).get(id).map(|def| (id, def.clone()))
    }

    // Marks the window stale when undo or another window changed the project revision.
    fn pending_refresh(&mut self, cx: &mut Context<Self>) {
        let revision = knowledge::snapshot(&self.image, cx).map_or(0, |d| d.revision());
        if revision != self.revision && !self.busy {
            self.stale = true;
        }
    }

    fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.revision = knowledge::snapshot(&self.image, cx).map_or(0, |d| d.revision());
        let current = self.current(cx);
        if current.is_none() && self.selected.is_some() {
            self.selected = None;
            self.cursor = None;
            self.editing = None;
        }
        if current != self.loaded {
            self.load(window, cx);
        }
        cx.notify();
    }

    fn select(&mut self, id: Option<TypeId>, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected != id {
            if self.editing.is_some() {
                self.commit_edit(grid::Move::Stay, window, cx);
            }
            self.cursor = None;
            self.editing = None;
            self.tab_origin = None;
            self.marked.clear();
            self.anchor = None;
            self.bar_hover = None;
            self.selected = id;

            // A new selection shows fresh values, whatever the inputs held.
            self.loaded = None;
        }
        self.error = None;
        self.load(window, cx);
        cx.notify();
    }

    // Fills the header and the C view from the selected definition. An input that the user
    // changed since the last load keeps its text.
    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.revision = knowledge::snapshot(&self.image, cx).map_or(0, |d| d.revision());
        let current = self.current(cx);
        let table = self.table(cx);
        let layout = self.layout();
        let values = |entry: Option<&(TypeId, TypeDef)>| -> [String; 5] {
            match entry {
                Some((id, def)) => [
                    def.name.clone(),
                    match &def.kind {
                        TypeKind::Struct { size, .. } | TypeKind::Union { size, .. } => {
                            format!("0x{size:x}")
                        }
                        TypeKind::Enum { size, .. } => size.to_string(),
                        TypeKind::Opaque { size } => {
                            size.map_or(String::new(), |s| format!("0x{s:x}"))
                        }
                        _ => String::new(),
                    },
                    def.comment.clone(),
                    match &def.kind {
                        TypeKind::Typedef(target) => table.declare(target, "", Spelling::Short),
                        _ => String::new(),
                    },
                    table.to_c(*id, layout, true),
                ],
                None => Default::default(),
            }
        };
        let before = values(self.loaded.as_ref());
        let after = values(current.as_ref());
        let fresh = self.loaded.as_ref().map(|(id, _)| *id) != self.selected;

        for (index, input) in [&self.name, &self.size, &self.comment, &self.target]
            .into_iter()
            .enumerate()
        {
            let untouched = fresh || input.read(cx).value().as_ref() == before[index];

            if untouched && input.read(cx).value().as_ref() != after[index] {
                let value = after[index].clone();
                input.update(cx, |input, cx| input.set_value(value, window, cx));
            }
        }
        let code = after[4].clone();

        if fresh || self.code.read(cx).value().as_ref() == self.code_shown {
            let text = code.clone();
            self.code
                .update(cx, |state, cx| state.set_value(text, window, cx));
            self.code_shown = code;
        }
        self.loaded = current;
    }

    // Saves `edits`, then selects `select`. The caller has already placed the grid cursor
    // where the edit leaves it.
    fn save(
        &mut self,
        label: String,
        edits: Vec<TypeEdit>,
        select: Option<TypeId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.ready(cx) {
            self.error = Some("The project is busy or its program is closed.".into());
            cx.notify();
            return;
        }

        // Validate here first, so a problem names the field and the edit is kept.
        let mut table = self.table(cx);

        for edit in &edits {
            match edit {
                TypeEdit::Set(id, def) => table.insert(*id, def.clone()),
                TypeEdit::Remove(id) => {
                    table.remove(*id);
                }
                TypeEdit::Apply(..) => {}
            }
        }
        for edit in &edits {
            if let TypeEdit::Set(id, def) = edit {
                let mut others = table.clone();
                others.remove(*id);

                if let Some(problem) = others.problems(*id, def, self.layout()).first() {
                    self.queued.clear();
                    self.error = Some(problem.message.clone());
                    cx.notify();
                    return;
                }
            }
        }
        self.busy = true;
        self.error = None;
        let weak = cx.entity().downgrade();
        commit(
            self.context.clone(),
            label,
            edits,
            window,
            cx,
            move |error, window, cx| {
                let _ = weak.update(cx, |this, cx| {
                    this.busy = false;
                    this.error = error;

                    if this.error.is_none() {
                        if let Some(id) = select
                            && this.selected != Some(id)
                        {
                            this.select(Some(id), window, cx);
                        }
                    } else {
                        this.queued.clear();
                    }
                    this.load(window, cx);

                    if std::mem::take(&mut this.name_next) && this.error.is_none() {
                        this.name.update(cx, |input, cx| {
                            input.focus(window, cx);
                            input.select_all(window, cx);
                        });
                    }

                    // Apply the edits typed while this one was saving, in order.
                    if !this.queued.is_empty() {
                        let (cursor, text, step) = this.queued.remove(0);
                        this.apply_edit(cursor, text, step, window, cx);
                    }
                    cx.notify();
                });
            },
        );
        cx.notify();
    }

    fn save_header(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.truncating {
            return;
        }
        let Some((id, mut def)) = self.current(cx) else {
            return;
        };
        let name = self.name.read(cx).value().trim().to_owned();
        let comment = self.comment.read(cx).value().trim().to_owned();
        let size = self.size.read(cx).value().trim().to_owned();

        if !identifier(&name) {
            return self.fail(format!("“{name}” is not a valid type name"), cx);
        }
        let mut changes = Vec::new();

        if name != def.name {
            changes.push("rename");
            def.name = name;
        }
        if comment != def.comment {
            changes.push("comment");
            def.comment = comment;
        }
        let parsed = parse_number(&size);

        match &mut def.kind {
            TypeKind::Struct { size: old, .. } | TypeKind::Union { size: old, .. } => {
                match parsed {
                    Some(new) if new != *old => {
                        changes.push("resize");
                        *old = new;
                    }
                    Some(_) => {}
                    None => return self.fail(format!("“{size}” is not a size"), cx),
                }
            }
            TypeKind::Enum { size: old, .. } => match parsed {
                Some(new @ (1 | 2 | 4 | 8)) if new as u8 != *old => {
                    changes.push("resize");
                    *old = new as u8;
                }
                Some(1 | 2 | 4 | 8) => {}
                _ => return self.fail("Enumerations are 1, 2, 4 or 8 bytes".into(), cx),
            },
            TypeKind::Opaque { size: old } => {
                let new = if size.is_empty() { None } else { parsed };

                if size.is_empty() || parsed.is_some() {
                    if new != *old {
                        changes.push("resize");
                        *old = new;
                    }
                } else {
                    return self.fail(format!("“{size}” is not a size"), cx);
                }
            }
            _ => {}
        }
        if changes.is_empty() {
            return;
        }

        // Shrinking past fields removes them once the user confirms.
        if let TypeKind::Struct { size, fields } | TypeKind::Union { size, fields } = &mut def.kind
        {
            let table = self.table(cx);
            let dropped = overflowing(&table, fields, *size, self.layout());

            if !dropped.is_empty() {
                let names: Vec<String> = dropped
                    .iter()
                    .map(|&i| match fields[i].name.as_str() {
                        "" => format!("0x{:x}", fields[i].offset),
                        name => name.to_owned(),
                    })
                    .collect();
                for &i in dropped.iter().rev() {
                    fields.remove(i);
                }
                let new_size = *size;
                return self.confirm_truncate(id, def, new_size, names, window, cx);
            }
        }
        let label = match changes.as_slice() {
            ["rename"] => format!("Rename type to {}", def.name),
            ["resize"] => format!("Resize {}", def.name),
            ["comment"] => format!("Describe {}", def.name),
            _ => format!("Edit type {}", def.name),
        };
        self.save(label, vec![TypeEdit::Set(id, def)], Some(id), window, cx);
    }

    fn confirm_truncate(
        &mut self,
        id: TypeId,
        def: TypeDef,
        size: u64,
        names: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.truncating = true;
        let count = names.len();
        let listed = if count <= 4 {
            names.join(", ")
        } else {
            format!("{}, and {} more", names[..3].join(", "), count - 3)
        };
        let description = format!(
            "{} no longer fit{} in 0x{size:x} bytes and will be removed: {listed}. You can undo this.",
            if count == 1 {
                "One field"
            } else {
                "These fields"
            },
            if count == 1 { "s" } else { "" },
        );
        let title = format!("Truncate {} to 0x{size:x} bytes?", def.name);
        let label = format!("Truncate {}", def.name);
        let weak = cx.entity().downgrade();
        gpui_kit::component::WindowExt::open_alert_dialog(window, cx, move |alert, _, _| {
            let (ok, close) = (weak.clone(), weak.clone());
            let (def, label) = (def.clone(), label.clone());
            alert
                .title(title.clone())
                .description(description.clone())
                .ok_text(if count == 1 {
                    "Remove field".to_owned()
                } else {
                    format!("Remove {count} fields")
                })
                .show_cancel(true)
                .on_ok(move |_, window, cx| {
                    let _ = ok.update(cx, |this, cx| {
                        this.truncating = false;
                        let edits = vec![TypeEdit::Set(id, def.clone())];
                        this.save(label.clone(), edits, Some(id), window, cx);
                    });
                    true
                })
                .on_close(move |_, window, cx| {
                    // The truncation was cancelled, so show the stored size again.
                    let _ = close.update(cx, |this, cx| {
                        if !this.truncating {
                            return;
                        }
                        this.truncating = false;

                        if let Some((_, def)) = this.current(cx) {
                            let size = match def.kind {
                                TypeKind::Struct { size, .. } | TypeKind::Union { size, .. } => {
                                    size
                                }
                                _ => return,
                            };
                            this.size.update(cx, |input, cx| {
                                input.set_value(format!("0x{size:x}"), window, cx)
                            });
                        }
                        cx.notify();
                    });
                })
        });
    }

    fn save_target(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((id, mut def)) = self.current(cx) else {
            return;
        };
        let TypeKind::Typedef(target) = &mut def.kind else {
            return;
        };
        let text = self.target.read(cx).value().trim().to_owned();

        match c::parse_type(&text, &self.table(cx), self.layout()) {
            Ok(ty) if ty == *target => {}
            Ok(ty) => {
                *target = ty;
                let label = format!("Edit {}", def.name);
                self.save(label, vec![TypeEdit::Set(id, def)], Some(id), window, cx);
            }
            Err(message) => self.fail(message, cx),
        }
    }

    fn fail(&mut self, message: String, cx: &mut Context<Self>) {
        self.error = Some(message);
        cx.notify();
    }

    // Removes the selected fields or members.
    fn remove_item(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((id, mut def)) = self.current(cx) else {
            return;
        };
        let selection = self.selection();

        if selection.is_empty() {
            return;
        }
        let mut names = Vec::new();
        let noun = match &mut def.kind {
            TypeKind::Struct { fields, .. } | TypeKind::Union { fields, .. } => {
                for index in selection.iter().rev() {
                    if *index < fields.len() {
                        names.push(fields.remove(*index).name);
                    }
                }
                "fields"
            }
            TypeKind::Enum { members, .. } => {
                for index in selection.iter().rev() {
                    if *index < members.len() {
                        names.push(members.remove(*index).name);
                    }
                }
                "members"
            }
            _ => return,
        };
        let label = match names.as_slice() {
            [] => return,
            [name] => format!("Remove {name}"),
            names => format!("Remove {} {noun}", names.len()),
        };
        self.marked.clear();
        self.anchor = None;

        // The cursor stays on the row that takes the place of the first removed row.
        let first = *selection.first().unwrap();
        let rows = grid::rows(&self.table(cx), &def, self.layout());

        if let Some(cursor) = &mut self.cursor {
            cursor.key = if rows.iter().any(|r| r.key == grid::Key::Item(first)) {
                grid::Key::Item(first)
            } else {
                rows.last().map_or(grid::Key::New, |r| r.key)
            };
        }
        self.save(label, vec![TypeEdit::Set(id, def)], Some(id), window, cx);
    }

    fn move_item(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        let (Some((id, mut def)), Some(index)) = (self.current(cx), self.item()) else {
            return;
        };
        let TypeKind::Struct { fields, .. } = &mut def.kind else {
            return;
        };
        let target = index as isize + by;
        if target < 0 || target as usize >= fields.len() {
            return;
        }
        fields.swap(index, target as usize);
        self.marked.clear();
        self.anchor = None;
        if let Some(cursor) = &mut self.cursor {
            cursor.key = grid::Key::Item(target as usize);
        }
        self.repack(id, def, "Move field".into(), window, cx);
    }

    // Lays out the fields with C rules, in their current order.
    fn pack(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((id, def)) = self.current(cx) else {
            return;
        };
        let label = format!("Pack {}", def.name);
        self.repack(id, def, label, window, cx);
    }

    fn repack(
        &mut self,
        id: TypeId,
        mut def: TypeDef,
        label: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let table = self.table(cx);
        let layout = self.layout();
        let union = matches!(def.kind, TypeKind::Union { .. });
        if let TypeKind::Struct { size, fields } | TypeKind::Union { size, fields } = &mut def.kind
        {
            *size = table.pack(fields, union, layout);
        }
        self.save(label, vec![TypeEdit::Set(id, def)], Some(id), window, cx);
    }

    fn set_flags(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some((id, mut def)) = self.current(cx) else {
            return;
        };
        if let TypeKind::Enum { flags, .. } = &mut def.kind {
            *flags = on;
        }
        self.save(
            format!("Edit {}", def.name),
            vec![TypeEdit::Set(id, def)],
            Some(id),
            window,
            cx,
        );
    }

    fn create(&mut self, kind: NewKind, window: &mut Window, cx: &mut Context<Self>) {
        let table = self.table(cx);
        let stem = match kind {
            NewKind::Struct => "NewStruct",
            NewKind::Union => "NewUnion",
            NewKind::Enum => "NewEnum",
            NewKind::Typedef => "NewType",
        };
        let name = (1..)
            .map(|n| format!("{stem}{n}"))
            .find(|name| table.by_name(name).is_none())
            .unwrap();
        let kind = match kind {
            NewKind::Struct => TypeKind::Struct {
                size: 1,
                fields: Vec::new(),
            },
            NewKind::Union => TypeKind::Union {
                size: 1,
                fields: Vec::new(),
            },
            NewKind::Enum => TypeKind::Enum {
                size: 4,
                signed: false,
                flags: false,
                members: Vec::new(),
            },
            NewKind::Typedef => {
                TypeKind::Typedef(TypeExpr::Scalar(kirin_core::data::Scalar::Unsigned(4)))
            }
        };
        let id = table.next_id();
        let def = TypeDef {
            name: name.clone(),
            kind,
            comment: String::new(),
            provenance: Provenance::User,
        };
        self.view = View::Layout;
        self.import = None;
        self.save(
            format!("Create type {name}"),
            vec![TypeEdit::Set(id, def)],
            Some(id),
            window,
            cx,
        );

        // Select the name for typing once the type exists. The blank row then takes fields.
        self.name_next = true;
    }

    fn duplicate(&mut self, id: TypeId, window: &mut Window, cx: &mut Context<Self>) {
        let table = self.table(cx);
        let Some(mut def) = table.get(id).cloned() else {
            return;
        };
        let base = def.name.clone();
        def.name = (1..)
            .map(|n| {
                format!(
                    "{base}_copy{}",
                    if n == 1 { String::new() } else { n.to_string() }
                )
            })
            .find(|name| table.by_name(name).is_none())
            .unwrap();
        def.provenance = Provenance::User;
        let id = table.next_id();
        self.save(
            format!("Duplicate {base}"),
            vec![TypeEdit::Set(id, def)],
            Some(id),
            window,
            cx,
        );
    }

    // Applies the C view. Every type it defines replaces the existing type of that name.
    fn apply_c(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.code.read(cx).value().to_string();
        let table = self.table(cx);
        let parsed = match c::parse(&text, &table, self.layout(), Provenance::User) {
            Ok(parsed) => parsed,
            Err(error) => return self.fail(error.to_string(), cx),
        };

        if parsed.types.is_empty() {
            return self.fail("The text defines no types".into(), cx);
        }
        let selected = self
            .selected
            .filter(|id| parsed.types.iter().any(|(other, _)| other == id))
            .or_else(|| parsed.types.last().map(|(id, _)| *id));
        let label = match parsed.types.as_slice() {
            [(_, def)] => format!("Edit {} as C", def.name),
            types => format!("Edit {} types as C", types.len()),
        };
        let edits = parsed
            .types
            .into_iter()
            .map(|(id, def)| TypeEdit::Set(id, def))
            .collect();
        // Record the applied text as the text the view shows.
        self.code_shown = text;
        self.save(label, edits, selected, window, cx);
    }
}

//
// MARK: Helpers
//

fn parse_number(text: &str) -> Option<u64> {
    let text = text.trim();
    if let Some(hex) = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
        u64::from_str_radix(hex, 16).ok()
    } else {
        text.parse().ok()
    }
}

fn parse_signed(text: &str) -> Option<i64> {
    let text = text.trim();

    match text.strip_prefix('-') {
        Some(rest) => parse_number(rest)
            .and_then(|v| i64::try_from(v).ok())
            .map(|v| -v),
        None => parse_number(text).map(|v| v as i64),
    }
}

fn kind_label(def: &TypeDef) -> &'static str {
    match def.kind {
        TypeKind::Struct { .. } => "struct",
        TypeKind::Union { .. } => "union",
        TypeKind::Enum { .. } => "enum",
        TypeKind::Typedef(_) => "typedef",
        TypeKind::Function(_) => "function",
        TypeKind::Opaque { .. } => "opaque",
    }
}

fn count(n: usize, noun: &str) -> String {
    if n == 1 {
        format!("1 {noun}")
    } else {
        format!("{n} {noun}s")
    }
}

// Returns the indices of the fields that do not fit in `size` bytes, in order.
fn overflowing(
    table: &TypeTable,
    fields: &[kirin_core::types::Field],
    size: u64,
    layout: DataLayout,
) -> Vec<usize> {
    fields
        .iter()
        .enumerate()
        .filter(|(_, f)| {
            let length = table.size_of(&f.ty, layout).unwrap_or(1).max(1);
            f.offset.saturating_add(length) > size
        })
        .map(|(i, _)| i)
        .collect()
}

#[cfg(test)]
mod truncate_tests {
    use super::*;
    use kirin_core::types::Field;

    #[core::prelude::v1::test]
    fn fields_reaching_past_the_new_size_are_dropped() {
        let field = |offset, ty: &str| Field {
            offset,
            name: String::new(),
            ty: c::parse_type(ty, &TypeTable::default(), DataLayout::default()).unwrap(),
            comment: String::new(),
            bits: None,
        };
        let fields = [
            field(0, "u64"),
            field(8, "u32"),
            field(0xc, "u32"),
            field(0x10, "u8"),
        ];
        let table = TypeTable::default();
        let layout = DataLayout::default();

        // A field straddling the new end goes too.
        assert_eq!(overflowing(&table, &fields, 0xe, layout), [2, 3]);
        assert_eq!(overflowing(&table, &fields, 0x10, layout), [3]);
        assert!(overflowing(&table, &fields, 0x11, layout).is_empty());
    }
}
