//! State of a Types window and the edits it makes.
//!
//! Every edit is one project transaction, so project undo covers it and data typed with the edited
//! type updates too.

use std::collections::BTreeSet;
use std::sync::Arc;

use crate::state::App;
use crate::state::reactive::Shared;
use kirin_app::context::ProgramContext;
use kirin_app::knowledge::types::TypeEdit;
use kirin_app::types::c;
use kirin_core::{
    data::DataLayout,
    program::Program,
    types::{Provenance, Spelling, TypeDef, TypeExpr, TypeId, TypeKind, TypeTable, identifier},
};
use zgui::prelude::*;
use zgui_editor::Document;

use super::grid::{self, Column, Cursor, Key, Marks, Move};
use super::numbers::{overflowing, parse_number};
use crate::widgets::type_input::TypeCompletion;
use crate::windows::types::NewKind;
use crate::windows::types::project;

/// The view that the body shows for the selected type.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum View {
    Layout,
    C,
}

/// Pasted or opened C to import, with what it would define.
#[derive(Clone, PartialEq)]
pub(crate) struct Import {
    /// Where the text came from, for provenance.
    pub source: String,
    pub preview: Result<c::Parsed, String>,
}

/// A record shrunk past its fields, waiting for the user to confirm.
#[derive(Clone, PartialEq)]
pub(crate) struct Truncation {
    pub id: TypeId,
    pub def: TypeDef,
    pub size: u64,
    pub names: Vec<String>,
}

/// The state of the layout table.
///
/// It holds the cursor, the cell being edited and its text, and edits typed while a save was
/// still landing.
#[derive(Clone, Copy)]
pub(crate) struct Grid {
    pub cursor: RwSignal<Option<Cursor>, LocalStorage>,
    pub editing: RwSignal<Option<Cursor>, LocalStorage>,
    pub cell: RwSignal<String, LocalStorage>,
    /// The column a row was started in before Tab moved along it.
    pub tab_origin: StoredValue<Option<Column>, LocalStorage>,
    pub marks: RwSignal<Marks, LocalStorage>,
    pub queued: StoredValue<Vec<(Cursor, String, Move)>, LocalStorage>,
    /// Type-name completion in the Type cell.
    pub completion: TypeCompletion,
    /// The table, which holds focus while no cell is edited.
    pub focus: NodeRef,
    /// The field of the cell being edited.
    pub field: NodeRef,
    pub viewport: NodeRef,
}

#[derive(Clone, Copy)]
pub(crate) struct Model {
    pub app: App,
    pub context: StoredValue<ProgramContext, LocalStorage>,
    pub image: StoredValue<String, LocalStorage>,
    pub layout: DataLayout,
    pub selected: RwSignal<Option<TypeId>, LocalStorage>,
    pub view: RwSignal<View, LocalStorage>,
    /// Header inputs: they save on Enter and when focus leaves them.
    pub name: RwSignal<String, LocalStorage>,
    pub size: RwSignal<String, LocalStorage>,
    pub comment: RwSignal<String, LocalStorage>,
    /// A typedef's target type.
    pub target: RwSignal<String, LocalStorage>,
    pub name_field: NodeRef,
    /// The C view's text, kept while the view is switched away.
    pub code: StoredValue<Document, LocalStorage>,
    /// Bumped on every change to `code`, so whether it changed is tracked.
    pub code_revision: RwSignal<u64, LocalStorage>,
    /// The text the C view was loaded with, to tell edits from a reload.
    pub code_shown: StoredValue<String, LocalStorage>,
    pub grid: Grid,
    /// The field under the pointer on the layout bar.
    pub bar_hover: RwSignal<Option<usize>, LocalStorage>,
    /// The Import C page, while open, and its text.
    pub import: RwSignal<Option<Import>, LocalStorage>,
    pub import_code: StoredValue<Document, LocalStorage>,
    /// The definition the inputs were loaded from.
    pub loaded: StoredValue<Option<(TypeId, TypeDef)>, LocalStorage>,
    pub revision: StoredValue<u64, LocalStorage>,
    pub busy: RwSignal<bool, LocalStorage>,
    /// Select the name for typing once the type being created lands.
    pub name_next: StoredValue<bool, LocalStorage>,
    /// If true, the name field should take focus, and it keeps asking until it has it.
    ///
    /// A menu that created the type gives focus back to its button as it closes, after the edit
    /// landed.
    pub name_focus: RwSignal<bool, LocalStorage>,
    /// A truncation waiting for confirmation. Leaving a header field waits until it is answered.
    pub truncating: RwSignal<Option<Truncation>, LocalStorage>,
    pub error: RwSignal<Option<String>, LocalStorage>,
    /// The program's types as the project composes them.
    pub table: Memo<Shared<TypeTable>>,
    /// Every type, sorted by name.
    pub sorted: Memo<Shared<Vec<(TypeId, TypeDef)>>>,
    /// The window, to close it.
    pub window: StoredValue<Option<WindowHandle>, LocalStorage>,
}

impl Model {
    pub fn new(app: App, context: ProgramContext) -> Self {
        let layout = context.program.layout;
        let image = context.program.image.clone();
        let opened = Arc::clone(&context.program);
        let table = {
            let image = image.clone();
            Memo::new(move |_| {
                let program = project::program(app, &opened);
                let table = match project::snapshot(app, &image) {
                    Some(document) => document.types(&program),
                    None => (*opened.types).clone(),
                };
                Shared::new(Arc::new(table))
            })
        };
        let sorted = Memo::new(move |_| {
            let mut types: Vec<_> = table.with(|t| {
                t.iter()
                    .map(|(id, def)| (id, def.clone()))
                    .collect::<Vec<_>>()
            });
            types.sort_by_key(|(_, def)| def.name.to_lowercase());
            Shared::new(Arc::new(types))
        });
        Self {
            app,
            context: StoredValue::new_local(context),
            image: StoredValue::new_local(image),
            layout,
            selected: RwSignal::new_local(None),
            view: RwSignal::new_local(View::Layout),
            name: RwSignal::new_local(String::new()),
            size: RwSignal::new_local(String::new()),
            comment: RwSignal::new_local(String::new()),
            target: RwSignal::new_local(String::new()),
            name_field: NodeRef::new(),
            code: StoredValue::new_local(Document::new("")),
            code_revision: RwSignal::new_local(0),
            code_shown: StoredValue::new_local(String::new()),
            grid: Grid {
                cursor: RwSignal::new_local(None),
                editing: RwSignal::new_local(None),
                cell: RwSignal::new_local(String::new()),
                tab_origin: StoredValue::new_local(None),
                marks: RwSignal::new_local(Marks::default()),
                queued: StoredValue::new_local(Vec::new()),
                completion: TypeCompletion::new(),
                focus: NodeRef::new(),
                field: NodeRef::new(),
                viewport: NodeRef::new(),
            },
            bar_hover: RwSignal::new_local(None),
            import: RwSignal::new_local(None),
            import_code: StoredValue::new_local(Document::new("")),
            loaded: StoredValue::new_local(None),
            revision: StoredValue::new_local(0),
            busy: RwSignal::new_local(false),
            name_next: StoredValue::new_local(false),
            name_focus: RwSignal::new_local(false),
            truncating: RwSignal::new_local(None),
            error: RwSignal::new_local(None),
            table,
            sorted,
            window: StoredValue::new_local(None),
        }
    }

    pub fn image(self) -> String {
        self.image.get_value()
    }

    /// Returns the program that the window was opened for.
    pub fn opened(self) -> Arc<Program> {
        self.context.with_value(|c| Arc::clone(&c.program))
    }

    /// Returns the program that edits are applied over, without tracking.
    pub fn program(self) -> Arc<Program> {
        project::program_untracked(self.app, &self.opened())
    }

    pub fn table_untracked(self) -> Arc<TypeTable> {
        self.table.with_untracked(|t| Arc::clone(&t.0))
    }

    /// Returns true if the project can accept an edit now.
    pub fn ready(self) -> bool {
        project::ready(&self.image()) && !self.busy.get()
    }

    fn ready_untracked(self) -> bool {
        project::ready_now(&self.image()) && !self.busy.get_untracked()
    }

    /// Returns the selected type.
    pub fn current(self) -> Option<(TypeId, TypeDef)> {
        let id = self.selected.get()?;
        self.table.with(|t| t.get(id).map(|def| (id, def.clone())))
    }

    pub fn current_untracked(self) -> Option<(TypeId, TypeDef)> {
        let id = self.selected.get_untracked()?;
        self.table
            .with_untracked(|t| t.get(id).map(|def| (id, def.clone())))
    }

    fn knowledge_revision(self) -> u64 {
        project::snapshot_untracked(&self.image()).map_or(0, |d| d.revision())
    }

    /// Reloads what changed underneath after an undo or another window's edit.
    pub fn reload(self) {
        self.revision.set_value(self.knowledge_revision());
        let current = self.current_untracked();
        if current.is_none() && self.selected.get_untracked().is_some() {
            self.selected.set(None);
            self.grid.cursor.set(None);
            self.grid.editing.set(None);
        }
        if current != self.loaded.get_value() {
            self.load();
        }
    }

    pub fn select(self, id: Option<TypeId>) {
        if self.selected.get_untracked() != id {
            if self.grid.editing.get_untracked().is_some() {
                self.commit_edit(Move::Stay);
            }
            // A header field typed into and not yet saved is saved as it leaves, as a blur would.
            self.flush_header();
            self.grid.cursor.set(None);
            self.grid.editing.set(None);
            self.grid.tab_origin.set_value(None);
            self.grid.marks.update(Marks::clear);
            self.bar_hover.set(None);
            self.selected.set(id);
            // A new selection shows fresh values, whatever the inputs held.
            self.loaded.set_value(None);
        }
        self.error.set(None);
        self.load();
    }

    /// Fills the header and C view from the selected definition.
    ///
    /// An input the user has changed since the last load keeps its text.
    pub fn load(self) {
        self.revision.set_value(self.knowledge_revision());
        let current = self.current_untracked();
        let table = self.table_untracked();
        let loaded = self.loaded.get_value();
        let before = values(&table, self.layout, loaded.as_ref());
        let after = values(&table, self.layout, current.as_ref());
        let fresh = loaded.as_ref().map(|(id, _)| *id) != self.selected.get_untracked();
        for (index, input) in [self.name, self.size, self.comment, self.target]
            .into_iter()
            .enumerate()
        {
            let value = input.get_untracked();
            if (fresh || value == before[index]) && value != after[index] {
                input.set(after[index].clone());
            }
        }
        let code = after[4].clone();
        let shown = self.code.with_value(Document::text);
        if fresh || shown == self.code_shown.get_value() {
            self.set_code(&code);
            self.code_shown.set_value(code);
        }
        self.loaded.set_value(current);
    }

    /// Replaces the C view's text without an undo step.
    pub fn set_code(self, text: &str) {
        self.code.with_value(|document| {
            if document.text() != text {
                document.write(vec![(0..document.len_bytes(), text.to_owned())]);
            }
        });
        self.code_revision.update(|r| *r += 1);
    }

    /// Returns true if the C view holds edits that have not been applied.
    pub fn code_changed(self) -> bool {
        self.code_revision.track();
        self.code.with_value(Document::text) != self.code_shown.get_value()
    }

    pub fn fail(self, message: impl Into<String>) {
        self.error.set(Some(message.into()));
    }

    /// Saves `edits`, then selects `select`. The grid's cursor was already placed where the edit
    /// leaves it.
    pub fn save(self, label: String, edits: Vec<TypeEdit>, select: Option<TypeId>) {
        if !self.ready_untracked() {
            self.fail("The project is busy or its program is closed.");
            return;
        }
        // Checked here first, so a problem names the field and keeps the edit.
        let mut table = (*self.table_untracked()).clone();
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
                if let Some(problem) = others.problems(*id, def, self.layout).first() {
                    self.grid.queued.set_value(Vec::new());
                    self.fail(problem.message.clone());
                    return;
                }
            }
        }
        self.busy.set(true);
        self.error.set(None);
        let edit = project::commit(self.program(), label, edits);
        zgui::reactive::spawn_detached(async move {
            let error = edit.await.err();
            // The window may have closed while the edit ran.
            if self.busy.try_set(false).is_some() {
                return;
            }
            self.landed(error, select);
        });
    }

    fn landed(self, error: Option<String>, select: Option<TypeId>) {
        let failed = error.is_some();
        self.error.set(error);
        if failed {
            self.grid.queued.set_value(Vec::new());
        } else if let Some(id) = select
            && self.selected.get_untracked() != Some(id)
        {
            self.select(Some(id));
        }
        self.load();
        if self.name_next.get_value() && !failed {
            self.focus_name();
        }
        self.name_next.set_value(false);
        // Edits typed while this one saved go next, in order.
        let next = self
            .grid
            .queued
            .try_update_value(|q| (!q.is_empty()).then(|| q.remove(0)));
        if let Some(Some((cursor, text, step))) = next {
            self.apply_edit(cursor, text, step);
        }
    }

    /// Saves the header fields that differ from what they were loaded with.
    ///
    /// The selection stays on whatever is selected when the edit lands.
    fn flush_header(self) {
        let Some(loaded) = self.loaded.get_value() else {
            return;
        };
        let shown = values(&self.table_untracked(), self.layout, Some(&loaded));
        let edited = |input: RwSignal<String, LocalStorage>, index: usize| {
            input.with_untracked(|text| *text != shown[index])
        };
        if edited(self.name, 0) || edited(self.size, 1) || edited(self.comment, 2) {
            self.save_header_then(false);
        }
        if edited(self.target, 3) {
            self.save_target_then(false);
        }
    }

    pub fn save_header(self) {
        self.save_header_then(true);
    }

    /// Saves the header. When `reselect` is true, the type is selected again once the edit lands.
    fn save_header_then(self, reselect: bool) {
        if self.truncating.get_untracked().is_some() {
            return;
        }
        let Some((id, mut def)) = self.current_untracked() else {
            return;
        };
        let name = self.name.get_untracked().trim().to_owned();
        let comment = self.comment.get_untracked().trim().to_owned();
        let size = self.size.get_untracked().trim().to_owned();
        if !identifier(&name) {
            return self.fail(format!("“{name}” is not a valid type name"));
        }
        let changes = match header_changes(&mut def, name, comment, &size) {
            Ok(changes) => changes,
            Err(message) => return self.fail(message),
        };
        if changes.is_empty() {
            return;
        }
        // Shrinking past fields removes them, as Ghidra does, once confirmed.
        if let TypeKind::Struct { size, fields } | TypeKind::Union { size, fields } = &mut def.kind
        {
            let dropped = overflowing(&self.table_untracked(), fields, *size, self.layout);
            if !dropped.is_empty() {
                let names = dropped
                    .iter()
                    .map(|&i| match fields[i].name.as_str() {
                        "" => format!("0x{:x}", fields[i].offset),
                        name => name.to_owned(),
                    })
                    .collect();
                for &i in dropped.iter().rev() {
                    fields.remove(i);
                }
                let size = *size;
                self.truncating.set(Some(Truncation {
                    id,
                    def,
                    size,
                    names,
                }));
                return;
            }
        }
        let label = match changes.as_slice() {
            ["rename"] => format!("Rename type to {}", def.name),
            ["resize"] => format!("Resize {}", def.name),
            ["comment"] => format!("Describe {}", def.name),
            _ => format!("Edit type {}", def.name),
        };
        self.save(label, vec![TypeEdit::Set(id, def)], reselect.then_some(id));
    }

    /// Applies the truncation, which the user confirmed.
    pub fn truncate(self) {
        if let Some(t) = self.truncating.get_untracked() {
            self.truncating.set(None);
            let label = format!("Truncate {}", t.def.name);
            self.save(label, vec![TypeEdit::Set(t.id, t.def)], Some(t.id));
        }
    }

    /// Cancels the truncation and shows the stored size again.
    pub fn keep_size(self) {
        if self.truncating.get_untracked().is_none() {
            return;
        }
        self.truncating.set(None);
        if let Some((_, def)) = self.current_untracked()
            && let TypeKind::Struct { size, .. } | TypeKind::Union { size, .. } = def.kind
        {
            self.size.set(format!("0x{size:x}"));
        }
    }

    pub fn save_target(self) {
        self.save_target_then(true);
    }

    fn save_target_then(self, reselect: bool) {
        let Some((id, mut def)) = self.current_untracked() else {
            return;
        };
        let TypeKind::Typedef(target) = &mut def.kind else {
            return;
        };
        let text = self.target.get_untracked().trim().to_owned();
        match c::parse_type(&text, &self.table_untracked(), self.layout) {
            Ok(ty) if ty == *target => {}
            Ok(ty) => {
                *target = ty;
                let label = format!("Edit {}", def.name);
                self.save(label, vec![TypeEdit::Set(id, def)], reselect.then_some(id));
            }
            Err(message) => self.fail(message),
        }
    }

    /// Returns the selected fields or members.
    ///
    /// These are the marked rows, or the cursor's row when no row is marked.
    pub fn selection(self) -> BTreeSet<usize> {
        let cursor = self.grid.cursor.get_untracked();
        self.grid.marks.with_untracked(|m| m.selection(cursor))
    }

    /// Removes the selected fields or members.
    pub fn remove_item(self) {
        let Some((id, mut def)) = self.current_untracked() else {
            return;
        };
        let selection = self.selection();
        let Some(&first) = selection.first() else {
            return;
        };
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
        self.grid.marks.update(Marks::clear);
        // The cursor stays on the row that takes the first one's place.
        let rows = grid::rows(&self.table_untracked(), &def, self.layout);
        self.grid.cursor.update(|cursor| {
            if let Some(cursor) = cursor {
                cursor.key = if rows.iter().any(|r| r.key == Key::Item(first)) {
                    Key::Item(first)
                } else {
                    rows.last().map_or(Key::New, |r| r.key)
                };
            }
        });
        self.save(label, vec![TypeEdit::Set(id, def)], Some(id));
    }

    pub fn move_item(self, by: isize) {
        let index = grid::marks::item(self.grid.cursor.get_untracked());
        let (Some((id, mut def)), Some(index)) = (self.current_untracked(), index) else {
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
        self.grid.marks.update(Marks::clear);
        self.grid.cursor.update(|cursor| {
            if let Some(cursor) = cursor {
                cursor.key = Key::Item(target as usize);
            }
        });
        self.repack(id, def, "Move field".into());
    }

    /// Lays fields out with C rules, in their current order.
    pub fn pack(self) {
        let Some((id, def)) = self.current_untracked() else {
            return;
        };
        let label = format!("Pack {}", def.name);
        self.repack(id, def, label);
    }

    fn repack(self, id: TypeId, mut def: TypeDef, label: String) {
        let table = self.table_untracked();
        let union = matches!(def.kind, TypeKind::Union { .. });
        if let TypeKind::Struct { size, fields } | TypeKind::Union { size, fields } = &mut def.kind
        {
            *size = table.pack(fields, union, self.layout);
        }
        self.save(label, vec![TypeEdit::Set(id, def)], Some(id));
    }

    pub fn set_flags(self, on: bool) {
        let Some((id, mut def)) = self.current_untracked() else {
            return;
        };
        if let TypeKind::Enum { flags, .. } = &mut def.kind {
            *flags = on;
        }
        self.save(
            format!("Edit {}", def.name),
            vec![TypeEdit::Set(id, def)],
            Some(id),
        );
    }

    pub fn create(self, kind: NewKind) {
        let table = self.table_untracked();
        let (id, def) = new_type(&table, kind);
        let name = def.name.clone();
        self.view.set(View::Layout);
        self.import.set(None);
        self.save(
            format!("Create type {name}"),
            vec![TypeEdit::Set(id, def)],
            Some(id),
        );
        // Name it first, once it exists; the blank row then takes fields.
        self.name_next.set_value(true);
    }

    pub fn duplicate(self, id: TypeId) {
        let table = self.table_untracked();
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
            .unwrap_or_default();
        def.provenance = Provenance::User;
        let id = table.next_id();
        self.save(
            format!("Duplicate {base}"),
            vec![TypeEdit::Set(id, def)],
            Some(id),
        );
    }

    /// Applies the C view: every type it defines replaces the one of that name.
    pub fn apply_c(self) {
        let text = self.code.with_value(Document::text);
        let table = self.table_untracked();
        let parsed = match c::parse(&text, &table, self.layout, Provenance::User) {
            Ok(parsed) => parsed,
            Err(error) => return self.fail(error.to_string()),
        };
        if parsed.types.is_empty() {
            return self.fail("The text defines no types");
        }
        let selected = self
            .selected
            .get_untracked()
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
        // The applied text is what the view now shows.
        self.code_shown.set_value(text);
        self.code_revision.update(|r| *r += 1);
        self.save(label, edits, selected);
    }

    /// Reverts the C view to the stored definition.
    pub fn revert_c(self) {
        self.error.set(None);
        self.code_shown.set_value(String::new());
        self.loaded.set_value(None);
        self.load();
    }

    /// Switches between Layout and C.
    pub fn show(self, view: View) {
        if self.view.get_untracked() != view {
            if self.grid.editing.get_untracked().is_some() {
                self.commit_edit(Move::Stay);
            }
            self.view.set(view);
            self.error.set(None);
            self.load();
        }
    }

    /// Handles Escape by undoing the nearest thing first.
    ///
    /// That is a multiple selection first, then the Import page, and then the window.
    pub fn escape(self) {
        if self.grid.marks.with_untracked(|m| !m.marked.is_empty()) {
            self.grid.marks.update(Marks::clear);
        } else if self.import.get_untracked().is_some() {
            self.import.set(None);
            self.error.set(None);
        } else {
            self.close();
        }
    }

    /// Focuses the name with its text selected, for typing a new one.
    pub fn focus_name(self) {
        self.name_focus.set(true);
        self.name_field.focus();
        self.name_field.select_all();
    }

    pub fn close(self) {
        if let Some(window) = self.window.get_value() {
            window.close();
        }
    }
}

/// Returns the text of the header fields and the C view for `entry`.
///
/// The five values are the name, size, comment, typedef target and C text.
fn values(table: &TypeTable, layout: DataLayout, entry: Option<&(TypeId, TypeDef)>) -> [String; 5] {
    let Some((id, def)) = entry else {
        return Default::default();
    };
    [
        def.name.clone(),
        match &def.kind {
            TypeKind::Struct { size, .. } | TypeKind::Union { size, .. } => format!("0x{size:x}"),
            TypeKind::Enum { size, .. } => size.to_string(),
            TypeKind::Opaque { size } => size.map_or(String::new(), |s| format!("0x{s:x}")),
            _ => String::new(),
        },
        def.comment.clone(),
        match &def.kind {
            TypeKind::Typedef(target) => table.declare(target, "", Spelling::Short),
            _ => String::new(),
        },
        table.to_c(*id, layout, true),
    ]
}

/// Applies the `name`, `comment` and `size` texts from the header to `def`.
///
/// Returns which of rename, comment and resize changed, or the reason the size was refused.
fn header_changes(
    def: &mut TypeDef,
    name: String,
    comment: String,
    size: &str,
) -> Result<Vec<&'static str>, String> {
    let mut changes = Vec::new();
    if name != def.name {
        changes.push("rename");
        def.name = name;
    }
    if comment != def.comment {
        changes.push("comment");
        def.comment = comment;
    }
    let parsed = parse_number(size);
    match &mut def.kind {
        TypeKind::Struct { size: old, .. } | TypeKind::Union { size: old, .. } => match parsed {
            Some(new) if new != *old => {
                changes.push("resize");
                *old = new;
            }
            Some(_) => {}
            None => return Err(format!("“{size}” is not a size")),
        },
        TypeKind::Enum { size: old, .. } => match parsed {
            Some(new @ (1 | 2 | 4 | 8)) if new as u8 != *old => {
                changes.push("resize");
                *old = new as u8;
            }
            Some(1 | 2 | 4 | 8) => {}
            _ => return Err("Enumerations are 1, 2, 4 or 8 bytes".into()),
        },
        TypeKind::Opaque { size: old } => {
            if size.is_empty() || parsed.is_some() {
                let new = if size.is_empty() { None } else { parsed };
                if new != *old {
                    changes.push("resize");
                    *old = new;
                }
            } else {
                return Err(format!("“{size}” is not a size"));
            }
        }
        _ => {}
    }
    Ok(changes)
}

/// Creates a new type of `kind`, named after its kind and numbered past the names in use.
pub(crate) fn new_type(table: &TypeTable, kind: NewKind) -> (TypeId, TypeDef) {
    let stem = match kind {
        NewKind::Struct => "NewStruct",
        NewKind::Union => "NewUnion",
        NewKind::Enum => "NewEnum",
        NewKind::Typedef => "NewType",
    };
    let name = (1..)
        .map(|n| format!("{stem}{n}"))
        .find(|name| table.by_name(name).is_none())
        .unwrap_or_default();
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
    let def = TypeDef {
        name,
        kind,
        comment: String::new(),
        provenance: Provenance::User,
    };
    (table.next_id(), def)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(size: u64) -> TypeDef {
        TypeDef {
            name: "S".into(),
            kind: TypeKind::Struct {
                size,
                fields: Vec::new(),
            },
            comment: String::new(),
            provenance: Provenance::User,
        }
    }

    #[core::prelude::v1::test]
    fn header_edits_name_what_changed() {
        let mut def = record(8);
        let changes = header_changes(&mut def, "S".into(), String::new(), "0x10").unwrap();
        assert_eq!(changes, ["resize"]);
        let changes = header_changes(&mut def, "T".into(), "x".into(), "16").unwrap();
        assert_eq!(changes, ["rename", "comment"]);
        assert!(header_changes(&mut def, "T".into(), "x".into(), "big").is_err());
    }

    #[core::prelude::v1::test]
    fn new_types_are_numbered_past_names_in_use() {
        let mut table = TypeTable::default();
        let (id, def) = new_type(&table, NewKind::Struct);
        assert_eq!(def.name, "NewStruct1");
        table.insert(id, def);
        assert_eq!(new_type(&table, NewKind::Struct).1.name, "NewStruct2");
        assert_eq!(new_type(&table, NewKind::Typedef).1.name, "NewType1");
    }

    #[core::prelude::v1::test]
    fn an_input_the_user_changed_keeps_its_text_on_reload() {
        let table = TypeTable::default();
        let layout = DataLayout::default();
        let old = (TypeId(1), record(8));
        let mut new = old.clone();
        if let TypeKind::Struct { size, .. } = &mut new.1.kind {
            *size = 16;
        }
        let before = values(&table, layout, Some(&old));
        let after = values(&table, layout, Some(&new));
        assert_eq!((before[1].as_str(), after[1].as_str()), ("0x8", "0x10"));
        // The name is untouched, so it follows; a size the user typed stays.
        assert_eq!(before[0], after[0]);
    }
}
