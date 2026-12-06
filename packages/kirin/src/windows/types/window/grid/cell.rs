//! The cell cursor of the layout table and editing a cell in place.

use kirin_app::knowledge::types::TypeEdit;
use kirin_core::types::{Spelling, TypeDef, TypeKind};
use zgui::prelude::*;

use super::super::model::Model;
use super::{
    Column, Cursor, Key, Marks, Move, Row, edit_cell, editable, first_column, rows, stepped,
};

/// Height of a table row in CSS pixels.
pub(crate) const ROW: f32 = 24.0;

impl Model {
    /// Returns the selected type and its table rows.
    pub(crate) fn current_rows(self) -> Option<(TypeDef, Vec<Row>)> {
        let (_, def) = self.current_untracked()?;
        let rows = rows(&self.table_untracked(), &def, self.layout);
        Some((def, rows))
    }

    /// Puts the cursor on `key`, in `column` or in the column it is already in.
    ///
    /// `shift` and `toggle` are the click's modifiers.
    pub(crate) fn select_cell(self, key: Key, column: Option<Column>, shift: bool, toggle: bool) {
        if self.grid.editing.get_untracked().is_some() {
            self.commit_edit(Move::Stay);
        }
        let Some((def, rows)) = self.current_rows() else {
            return;
        };
        let columns = editable(&def);
        let cursor = self.grid.cursor.get_untracked();
        let column = column
            .or(cursor.map(|c| c.column))
            .filter(|c| columns.contains(c))
            .unwrap_or_else(|| first_column(&def));
        let before = cursor.or(Some(Cursor { key, column }));
        self.grid
            .marks
            .update(|marks| marks.click(key, shift, toggle, before, &rows));
        self.grid.cursor.set(Some(Cursor { key, column }));
        self.grid.tab_origin.set_value(None);
        self.reveal(&rows);
        self.grid.focus.focus();
    }

    fn reveal(self, rows: &[Row]) {
        if let Some(cursor) = self.grid.cursor.get_untracked()
            && let Some(index) = rows.iter().position(|r| r.key == cursor.key)
        {
            crate::widgets::scroll::reveal_row(self.grid.viewport, index, ROW);
        }
    }

    pub(crate) fn step(self, step: Move) {
        let Some((def, rows)) = self.current_rows() else {
            return;
        };
        self.step_in(&rows, &def, step);
        self.reveal(&rows);
    }

    /// Moves the cursor.
    ///
    /// After the user tabs across a row, Enter returns to the column where the row was started, as
    /// in a spreadsheet.
    fn step_in(self, rows: &[Row], def: &TypeDef, step: Move) {
        match step {
            Move::Left | Move::Right => {
                if self.grid.tab_origin.get_value().is_none() {
                    self.grid
                        .tab_origin
                        .set_value(self.grid.cursor.get_untracked().map(|c| c.column));
                }
            }
            Move::Down => {}
            _ => self.grid.tab_origin.set_value(None),
        }
        let mut cursor = stepped(self.grid.cursor.get_untracked(), rows, def, step);
        if step == Move::Down
            && let (Some(cursor), Some(column)) = (&mut cursor, self.grid.tab_origin.get_value())
        {
            cursor.column = column;
            self.grid.tab_origin.set_value(None);
        }
        self.grid.cursor.set(cursor);
    }

    /// Extends the marked rows from the anchor to the cursor after Shift+Up or Down.
    pub(crate) fn extend_marks(self) {
        if let Some((_, rows)) = self.current_rows() {
            let cursor = self.grid.cursor.get_untracked();
            self.grid
                .marks
                .update(|marks| marks.extend_to(cursor, &rows));
        }
    }

    pub(crate) fn select_all_rows(self) {
        if let Some((_, rows)) = self.current_rows() {
            self.grid.marks.update(|marks| marks.all(&rows));
        }
    }

    /// Copies the selected rows as C declarations, with offsets in comments.
    pub(crate) fn copy_rows(self) {
        let (Some((_, def)), selection) = (self.current_untracked(), self.selection()) else {
            return;
        };
        let table = self.table_untracked();
        let mut text = String::new();
        match &def.kind {
            TypeKind::Struct { fields, .. } | TypeKind::Union { fields, .. } => {
                for field in selection.iter().filter_map(|i| fields.get(*i)) {
                    let mut line = format!(
                        "/* 0x{:02x} */ {}",
                        field.offset,
                        table.declare(&field.ty, &field.name, Spelling::C)
                    );
                    if let Some(bits) = field.bits {
                        line.push_str(&format!(" : {}", bits.width));
                    }
                    line.push(';');
                    if !field.comment.is_empty() {
                        line.push_str(&format!(" // {}", field.comment.replace('\n', " ")));
                    }
                    text.push_str(&line);
                    text.push('\n');
                }
            }
            TypeKind::Enum { members, .. } => {
                for member in selection.iter().filter_map(|i| members.get(*i)) {
                    text.push_str(&format!("{} = {},", member.name, member.value));
                    if !member.comment.is_empty() {
                        text.push_str(&format!(" // {}", member.comment.replace('\n', " ")));
                    }
                    text.push('\n');
                }
            }
            _ => {}
        }
        if !text.is_empty()
            && let Some(clipboard) = try_use_clipboard()
        {
            clipboard.set_text(ClipboardKind::Standard, text);
        }
    }

    /// Edits the cell under the cursor, starting from `initial` when typing began the edit.
    pub(crate) fn start_edit(self, initial: Option<String>) {
        let (Some(cursor), Some((def, rows))) =
            (self.grid.cursor.get_untracked(), self.current_rows())
        else {
            return;
        };
        if !editable(&def).contains(&cursor.column) {
            return;
        }
        let text = initial.unwrap_or_else(|| {
            let row = rows.iter().find(|r| r.key == cursor.key);
            let cell = |row: &Row, column: Column| {
                row.cells
                    .iter()
                    .find(|(c, _)| *c == column)
                    .map(|(_, text)| text.clone())
                    .unwrap_or_default()
            };
            match (row, cursor.column) {
                // A bit field's width is not part of its type text.
                (Some(row), Column::Type) => cell(row, Column::Type)
                    .split(" : ")
                    .next()
                    .unwrap_or("")
                    .to_owned(),
                (Some(row), column) if matches!(row.key, Key::Item(_)) => cell(row, column),
                (Some(row), Column::Offset) if matches!(row.key, Key::Gap(_)) => {
                    row.cells[0].1.clone()
                }
                _ => String::new(),
            }
        });
        self.grid.marks.update(Marks::clear);
        self.error.set(None);
        self.grid.cell.set(text);
        self.grid.completion.close();
        self.grid.editing.set(Some(cursor));
    }

    pub(crate) fn cancel_edit(self) {
        if self.grid.editing.get_untracked().is_some() {
            self.grid.editing.set(None);
            self.error.set(None);
            self.grid.focus.focus();
        }
    }

    pub(crate) fn commit_edit(self, step: Move) {
        let Some(cursor) = self.grid.editing.get_untracked() else {
            return;
        };
        self.grid.editing.set(None);
        let text = self.grid.cell.get_untracked();
        if step != Move::Stay {
            self.grid.focus.focus();
        }
        if self.busy.get_untracked() {
            // Typing ahead of a save: applied once it lands.
            self.grid
                .queued
                .update_value(|q| q.push((cursor, text, step)));
            return;
        }
        self.apply_edit(cursor, text, step);
    }

    pub(crate) fn apply_edit(self, cursor: Cursor, text: String, step: Move) {
        let Some((id, def)) = self.current_untracked() else {
            return;
        };
        let table = self.table_untracked();
        match edit_cell(&table, &def, self.layout, cursor, &text) {
            Ok(None) => {
                let rows = rows(&table, &def, self.layout);
                self.grid.cursor.set(Some(cursor));
                self.step_in(&rows, &def, step);
                self.reveal(&rows);
            }
            Ok(Some((new, key, label))) => {
                let mut after = (*table).clone();
                after.insert(id, new.clone());
                let rows = rows(&after, &new, self.layout);
                self.grid.cursor.set(Some(Cursor {
                    key,
                    column: cursor.column,
                }));
                self.step_in(&rows, &new, step);
                self.reveal(&rows);
                self.save(label, vec![TypeEdit::Set(id, new)], Some(id));
            }
            Err(message) => {
                // Keep what was typed, so the mistake can be corrected.
                self.grid.queued.set_value(Vec::new());
                self.error.set(Some(message));
                self.grid.cursor.set(Some(cursor));
                self.grid.cell.set(text);
                self.grid.editing.set(Some(cursor));
                self.grid.field.focus();
            }
        }
    }
}
