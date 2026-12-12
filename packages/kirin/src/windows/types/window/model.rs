//! Model of a Types window, which keeps its state and makes its edits.
//!
//! Each edit is one project transaction, so project undo reverts it. Data typed with the edited
//! type uses the new definition.

use crate::state::App;
use kirin_app::knowledge::action::Action;
use std::collections::BTreeSet;
use std::sync::Arc;

use crate::state::reactive::Shared;
use kirin_app::context::ProgramContext;
use kirin_app::knowledge::types::TypeEdit;
use kirin_app::types::c;
use kirin_app::types::problems::problem_text;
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

//
// MARK: Window state
//

/// View that the body shows for the selected type.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum View {
    Layout,
    C,
}

/// C text that waits to be imported, with the types that it would define.
#[derive(Clone, PartialEq)]
pub(crate) struct Import {
    /// Origin of the text, for provenance.
    pub source: String,
    /// Types that the text defines, or the error that parsing reported.
    pub preview: Result<c::Parsed, String>,
}

/// Record shrunk past its fields that waits for the user to confirm.
#[derive(Clone, PartialEq)]
pub(crate) struct Truncation {
    pub id: TypeId,
    pub def: TypeDef,
    pub size: u64,
    pub names: Vec<String>,
}

/// Editing state of the layout table in the Layout view.
///
/// Edits typed while a save is still in progress are held in `queued` until it finishes.
#[derive(Clone, Copy)]
pub(crate) struct Grid {
    pub cursor: RwSignal<Option<Cursor>, LocalStorage>,
    pub editing: RwSignal<Option<Cursor>, LocalStorage>,
    pub cell: RwSignal<String, LocalStorage>,
    /// Column in which a row was started before Tab moved along it.
    pub tab_origin: StoredValue<Option<Column>, LocalStorage>,
    pub marks: RwSignal<Marks, LocalStorage>,
    pub queued: StoredValue<Vec<(Cursor, String, Move)>, LocalStorage>,
    /// Type-name completion in the Type cell.
    pub completion: TypeCompletion,
    /// Table element, which has focus while no cell is edited.
    pub focus: NodeRef,
    /// Input of the cell being edited.
    pub field: NodeRef,
    pub viewport: NodeRef,
}

/// State of one Types window. Its sidebar, body, and dialogs use it.
#[derive(Clone, Copy)]
pub(crate) struct Model {
    pub context: StoredValue<ProgramContext, LocalStorage>,
    pub image: StoredValue<String, LocalStorage>,
    pub layout: DataLayout,
    pub selected: RwSignal<Option<TypeId>, LocalStorage>,
    pub view: RwSignal<View, LocalStorage>,
    /// Header input for the name. Each header input saves when Enter is pressed or focus leaves it.
    pub name: RwSignal<String, LocalStorage>,
    pub size: RwSignal<String, LocalStorage>,
    pub comment: RwSignal<String, LocalStorage>,
    /// Target type of a typedef as C text.
    pub target: RwSignal<String, LocalStorage>,
    pub name_field: NodeRef,
    /// Text of the C view. It is kept while another view is shown.
    pub code: StoredValue<Document, LocalStorage>,
    /// Counter increased on every change to `code`. Readers track it so that they run again when
    /// the text changes.
    pub code_revision: RwSignal<u64, LocalStorage>,
    /// Text with which the C view was last loaded or applied. The view compares it with `code` to
    /// see whether the user has edited the text.
    pub code_shown: StoredValue<String, LocalStorage>,
    pub grid: Grid,
    /// Field under the pointer on the layout bar.
    pub bar_hover: RwSignal<Option<usize>, LocalStorage>,
    /// State of the Import C page, or `None` while the page is closed.
    pub import: RwSignal<Option<Import>, LocalStorage>,
    pub import_code: StoredValue<Document, LocalStorage>,
    /// Type definition from which the inputs were last loaded.
    pub loaded: StoredValue<Option<(TypeId, TypeDef)>, LocalStorage>,
    /// Knowledge revision at which the inputs were last loaded.
    pub revision: StoredValue<u64, LocalStorage>,
    /// If true, an edit is being saved.
    pub busy: RwSignal<bool, LocalStorage>,
    /// If true, the name field takes focus once the type being created is saved.
    pub name_next: StoredValue<bool, LocalStorage>,
    /// If true, the name field should take focus.
    ///
    /// The field retries on each update until it has focus. A menu returns focus to its trigger as
    /// it closes, which can happen after the edit is saved.
    pub name_focus: RwSignal<bool, LocalStorage>,
    /// Truncation that waits for confirmation, if any. Header saves wait until it is answered.
    pub truncating: RwSignal<Option<Truncation>, LocalStorage>,
    pub error: RwSignal<Option<String>, LocalStorage>,
    /// Types of the program as the project composes them.
    pub table: Memo<Shared<TypeTable>>,
    /// Every type, sorted by name without regard to case.
    pub sorted: Memo<Shared<Vec<(TypeId, TypeDef)>>>,
    /// Window that shows this model. `close` closes it.
    pub window: StoredValue<Option<WindowHandle>, LocalStorage>,
}

impl Model {
    //
    // MARK: Loading
    //

    pub fn new(context: ProgramContext) -> Self {
        let layout = context.program.layout;
        let image = context.program.image.clone();
        let opened = Arc::clone(&context.program);
        let table = {
            let image = image.clone();
            Memo::new(move |_| {
                let program = project::program(&opened);
                let table = match App::get().hub.knowledge(&image) {
                    Some(document) => document.types(&program),
                    None => opened.types.clone(),
                };
                Shared::new(table)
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

    /// Returns the program for which the window was opened.
    pub fn opened(self) -> Arc<Program> {
        self.context.with_value(|c| Arc::clone(&c.program))
    }

    /// Returns the program over which edits are applied without tracking.
    pub fn program(self) -> Arc<Program> {
        project::program_untracked(&self.opened())
    }

    pub fn table_untracked(self) -> Arc<TypeTable> {
        self.table.with_untracked(|t| Arc::clone(&t.0))
    }

    /// Returns `true` if the project can accept an edit now.
    pub fn ready(self) -> bool {
        crate::project::knowledge::ready(&self.image()) && !self.busy.get()
    }

    fn ready_untracked(self) -> bool {
        crate::project::knowledge::ready_untracked(&self.image()) && !self.busy.get_untracked()
    }

    /// Returns the selected type, or `None` if no type is selected.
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
        crate::project::knowledge::snapshot(&self.image()).map_or(0, |d| d.revision())
    }

    /// Reloads what changed underneath after an undo or an edit in another window.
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
            // Leaving the header saves unsaved header text, as a blur would.
            self.flush_header();
            self.grid.cursor.set(None);
            self.grid.editing.set(None);
            self.grid.tab_origin.set_value(None);
            self.grid.marks.update(Marks::clear);
            self.bar_hover.set(None);
            self.selected.set(id);
            // Clearing `loaded` makes the next load overwrite the inputs with the new selection.
            self.loaded.set_value(None);
        }
        self.error.set(None);
        self.load();
    }

    /// Fills the header and C view from the selected definition.
    ///
    /// Text that the user has typed since the last load is kept, unless the selection has changed.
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

    /// Replaces the text of the C view without an undo step.
    pub fn set_code(self, text: &str) {
        self.code.with_value(|document| {
            if document.text() != text {
                document.write(vec![(0..document.len_bytes(), text.to_owned())]);
            }
        });
        self.code_revision.update(|r| *r += 1);
    }

    /// Returns `true` if the C view has edits that have not been applied.
    pub fn code_changed(self) -> bool {
        self.code_revision.track();
        self.code.with_value(Document::text) != self.code_shown.get_value()
    }

    pub fn fail(self, message: impl Into<String>) {
        self.error.set(Some(message.into()));
    }

    //
    // MARK: Saving
    //

    /// Saves `edits` and then selects `select` once the save finishes.
    ///
    /// The caller places the grid cursor where the edit leaves it before calling.
    pub fn save(self, action: Action, edits: Vec<TypeEdit>, select: Option<TypeId>) {
        if !self.ready_untracked() {
            self.fail(tr!("types-project-busy-or-closed"));
            return;
        }
        // The result is checked before saving so that a problem is reported without writing
        // anything.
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
                    self.fail(problem_text(&problem.kind));
                    return;
                }
            }
        }
        self.busy.set(true);
        self.error.set(None);
        let edit = project::commit(self.program(), action, edits);
        zgui::reactive::spawn_detached(async move {
            let error = edit.await.err();
            // If the window closed while the edit ran, its signals are disposed, and `busy` cannot
            // be set.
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
        // The oldest queued edit is applied next.
        let next = self
            .grid
            .queued
            .try_update_value(|q| (!q.is_empty()).then(|| q.remove(0)));
        if let Some(Some((cursor, text, step))) = next {
            self.apply_edit(cursor, text, step);
        }
    }

    /// Saves the header fields that differ from the loaded values.
    ///
    /// The selection is not changed when the edit is saved.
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

    /// Saves the header. If `reselect` is true, the type is selected again once the edit is saved.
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
            return self.fail(tr!("types-name-invalid", name = name.as_str()));
        }
        let changes = match header_changes(&mut def, name, comment, &size) {
            Ok(changes) => changes,
            Err(message) => return self.fail(message),
        };
        if changes.is_empty() {
            return;
        }
        // Once the user confirms, shrinking a record past its fields removes them (as in Ghidra).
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
        let name = def.name.clone();
        let action = match changes.as_slice() {
            ["rename"] => Action::RenameType { name },
            ["resize"] => Action::ResizeType { name },
            ["comment"] => Action::DescribeType { name },
            _ => Action::EditType { name },
        };
        self.save(action, vec![TypeEdit::Set(id, def)], reselect.then_some(id));
    }

    /// Applies the truncation that the user confirmed.
    pub fn truncate(self) {
        if let Some(t) = self.truncating.get_untracked() {
            self.truncating.set(None);
            let action = Action::TruncateType {
                name: t.def.name.clone(),
            };
            self.save(action, vec![TypeEdit::Set(t.id, t.def)], Some(t.id));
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
                let action = Action::EditType {
                    name: def.name.clone(),
                };
                self.save(action, vec![TypeEdit::Set(id, def)], reselect.then_some(id));
            }
            Err(message) => self.fail(message),
        }
    }

    //
    // MARK: Type edits
    //

    /// Returns the indices of the selected fields or members.
    ///
    /// The selection is the marked rows, or the row of the cursor when no row is marked.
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
        let noun: fn(usize) -> Action = match &mut def.kind {
            TypeKind::Struct { fields, .. } | TypeKind::Union { fields, .. } => {
                for index in selection.iter().rev() {
                    if *index < fields.len() {
                        names.push(fields.remove(*index).name);
                    }
                }
                |count| Action::RemoveFields { count }
            }
            TypeKind::Enum { members, .. } => {
                for index in selection.iter().rev() {
                    if *index < members.len() {
                        names.push(members.remove(*index).name);
                    }
                }
                |count| Action::RemoveMembers { count }
            }
            _ => return,
        };
        let action = match names.as_slice() {
            [] => return,
            [name] => Action::RemoveItem { name: name.clone() },
            names => noun(names.len()),
        };
        self.grid.marks.update(Marks::clear);
        // The cursor stays on the row that moves up into the place of the first removed row.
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
        self.save(action, vec![TypeEdit::Set(id, def)], Some(id));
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
        let name = fields[target as usize].name.clone();
        self.grid.marks.update(Marks::clear);
        self.grid.cursor.update(|cursor| {
            if let Some(cursor) = cursor {
                cursor.key = Key::Item(target as usize);
            }
        });
        self.repack(id, def, Action::MoveField { name });
    }

    /// Lays fields out with C rules in their current order.
    pub fn pack(self) {
        let Some((id, def)) = self.current_untracked() else {
            return;
        };
        let action = Action::PackType {
            name: def.name.clone(),
        };
        self.repack(id, def, action);
    }

    fn repack(self, id: TypeId, mut def: TypeDef, action: Action) {
        let table = self.table_untracked();
        let union = matches!(def.kind, TypeKind::Union { .. });
        if let TypeKind::Struct { size, fields } | TypeKind::Union { size, fields } = &mut def.kind
        {
            *size = table.pack(fields, union, self.layout);
        }
        self.save(action, vec![TypeEdit::Set(id, def)], Some(id));
    }

    pub fn set_flags(self, on: bool) {
        let Some((id, mut def)) = self.current_untracked() else {
            return;
        };
        if let TypeKind::Enum { flags, .. } = &mut def.kind {
            *flags = on;
        }
        self.save(
            Action::EditType {
                name: def.name.clone(),
            },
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
            Action::CreateType { name },
            vec![TypeEdit::Set(id, def)],
            Some(id),
        );
        // The name of the new type is focused once it is saved so that the user names it before
        // adding fields.
        self.name_next.set_value(true);
    }

    pub fn duplicate(self, id: TypeId) {
        let table = self.table_untracked();
        let Some(mut def) = table.get(id).cloned() else {
            return;
        };
        let base = def.name.clone();
        def.name = table.unused_name(&format!("{base}_copy"));
        def.provenance = Provenance::User;
        let id = table.next_id();
        self.save(
            Action::DuplicateType { name: base },
            vec![TypeEdit::Set(id, def)],
            Some(id),
        );
    }

    //
    // MARK: Views and focus
    //

    /// Applies the C view. Each type that the text defines replaces the type of the same name.
    pub fn apply_c(self) {
        let text = self.code.with_value(Document::text);
        let table = self.table_untracked();
        let parsed = match c::parse(&text, &table, self.layout, Provenance::User) {
            Ok(parsed) => parsed,
            Err(error) => return self.fail(error.to_string()),
        };
        if parsed.types.is_empty() {
            return self.fail(tr!("types-text-empty"));
        }
        let selected = self
            .selected
            .get_untracked()
            .filter(|id| parsed.types.iter().any(|(other, _)| other == id))
            .or_else(|| parsed.types.last().map(|(id, _)| *id));
        let action = match parsed.types.as_slice() {
            [(_, def)] => Action::EditTypeAsC {
                name: def.name.clone(),
            },
            types => Action::EditTypesAsC { count: types.len() },
        };
        let edits = parsed
            .types
            .into_iter()
            .map(|(id, def)| TypeEdit::Set(id, def))
            .collect();
        // The applied text is now the shown text, so `code_changed` is false until the next edit.
        self.code_shown.set_value(text);
        self.code_revision.update(|r| *r += 1);
        self.save(action, edits, selected);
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
    /// A multiple selection is cleared first, then the Import page is closed, and then the window.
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

    /// Focuses the name with its text selected so that the user can type a new one.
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

//
// MARK: Definitions
//

/// Returns the texts shown for `entry`.
///
/// The texts are the name, size, comment, typedef target, and C text, in that order. An absent
/// entry produces empty texts.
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

/// Applies the `name`, `comment`, and `size` texts from the header to `def`.
///
/// Returns the parts that changed, among `"rename"`, `"comment"`, and `"resize"`.
///
/// # Errors
///
/// Returns the message to show if `size` is not a size for the kind of `def`.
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
            None => return Err(tr!("types-size-invalid", size = size)),
        },
        TypeKind::Enum { size: old, .. } => match parsed {
            Some(new @ (1 | 2 | 4 | 8)) if new as u8 != *old => {
                changes.push("resize");
                *old = new as u8;
            }
            Some(1 | 2 | 4 | 8) => {}
            _ => return Err(tr!("type-problem-enum-size")),
        },
        TypeKind::Opaque { size: old } => {
            if size.is_empty() || parsed.is_some() {
                let new = if size.is_empty() { None } else { parsed };
                if new != *old {
                    changes.push("resize");
                    *old = new;
                }
            } else {
                return Err(tr!("types-size-invalid", size = size));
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
    let name = table.unused_name(stem);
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
        assert_eq!(def.name, "NewStruct");
        table.insert(id, def);
        assert_eq!(new_type(&table, NewKind::Struct).1.name, "NewStruct_2");
        assert_eq!(new_type(&table, NewKind::Typedef).1.name, "NewType");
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
        // Only the size differs, so the name texts match.
        assert_eq!(before[0], after[0]);
    }
}
