//! Provides the layout table of the Types window, edited in place like a spreadsheet.
//!
//! - A cell cursor moves with the arrow keys and Tab.
//! - Typing, Enter, F2 or a double click edits the cell under the cursor.
//! - Enter commits and moves down, Tab commits and moves right, and Escape cancels.
//!
//! The last row is always blank, and typing into it adds a field or member. Typing into a
//! row of undefined bytes places a field at that offset.

use super::*;
use gpui_kit::component::input::{Escape, IndentInline, MoveDown, MoveUp, OutdentInline};

/// Identity of a table row, stable across a save that only edits a cell.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Key {
    /// Field or member at this index.
    Item(usize),

    /// Undefined bytes starting at this offset.
    Gap(u64),

    /// Blank row that adds a field or member.
    New,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Column {
    /// Offset of a field, or value of an enumeration member.
    Offset,
    Size,
    Type,
    Name,
    Comment,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Cursor {
    pub key: Key,
    pub column: Column,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Move {
    Stay,
    Up,
    Down,
    Left,
    Right,
}

/// Table row with its identity and the text of each column.
#[derive(Clone)]
pub(super) struct Row {
    pub key: Key,
    pub cells: Vec<(Column, String)>,
}

pub(super) fn columns(def: &TypeDef) -> &'static [Column] {
    use Column::*;

    match def.kind {
        TypeKind::Struct { .. } => &[Offset, Size, Type, Name, Comment],
        TypeKind::Union { .. } => &[Size, Type, Name, Comment],
        TypeKind::Enum { .. } => &[Offset, Name, Comment],
        _ => &[],
    }
}

fn editable(def: &TypeDef) -> Vec<Column> {
    columns(def)
        .iter()
        .copied()
        .filter(|c| *c != Column::Size)
        .collect()
}

// Returns the column where a cursor lands when it has no column yet.
fn first_column(def: &TypeDef) -> Column {
    match def.kind {
        TypeKind::Enum { .. } => Column::Name,
        _ => Column::Type,
    }
}
pub(super) fn title(def: &TypeDef, column: Column) -> &'static str {
    match (column, &def.kind) {
        (Column::Offset, TypeKind::Enum { .. }) => "Value",
        (Column::Offset, _) => "Offset",
        (Column::Size, _) => "Size",
        (Column::Type, _) => "Type",
        (Column::Name, _) => "Name",
        (Column::Comment, _) => "Comment",
    }
}

pub(super) fn rows(table: &TypeTable, def: &TypeDef, layout: DataLayout) -> Vec<Row> {
    let mut rows = Vec::new();

    match &def.kind {
        TypeKind::Struct { size, fields } | TypeKind::Union { size, fields } => {
            let union = matches!(def.kind, TypeKind::Union { .. });
            let mut end = 0u64;
            let gap = |offset: u64, length: u64| Row {
                key: Key::Gap(offset),
                cells: vec![
                    (Column::Offset, format!("0x{offset:x}")),
                    (Column::Size, format!("0x{length:x}")),
                    (Column::Type, String::new()),
                    (Column::Name, String::new()),
                    (Column::Comment, String::new()),
                ],
            };

            for (index, field) in fields.iter().enumerate() {
                let length = table.size_of(&field.ty, layout).unwrap_or(1);

                if field.offset > end && !union {
                    rows.push(gap(end, field.offset - end));
                }
                let ty = table.declare(&field.ty, "", Spelling::Short);
                rows.push(Row {
                    key: Key::Item(index),
                    cells: vec![
                        (Column::Offset, format!("0x{:x}", field.offset)),
                        (Column::Size, format!("0x{length:x}")),
                        (
                            Column::Type,
                            match field.bits {
                                Some(bits) => format!("{ty} : {}", bits.width),
                                None => ty,
                            },
                        ),
                        (Column::Name, field.name.clone()),
                        (Column::Comment, field.comment.clone()),
                    ],
                });
                end = end.max(field.offset + length);
            }
            if *size > end && !union {
                rows.push(gap(end, size - end));
            }
        }
        TypeKind::Enum { members, .. } => {
            for (index, member) in members.iter().enumerate() {
                rows.push(Row {
                    key: Key::Item(index),
                    cells: vec![
                        (
                            Column::Offset,
                            if member.value < 1024 {
                                member.value.to_string()
                            } else {
                                format!("0x{:x}", member.value)
                            },
                        ),
                        (Column::Name, member.name.clone()),
                        (Column::Comment, member.comment.clone()),
                    ],
                });
            }
        }
        _ => return rows,
    }
    rows.push(Row {
        key: Key::New,
        cells: Vec::new(),
    });
    rows
}

/// Applies `text` typed into the cell at `cursor` to `def`.
///
/// # Returns
///
/// Returns the new definition, the key of the edited row in it and an undo label. Returns
/// `Ok(None)` when nothing changes.
///
/// # Errors
///
/// Returns a message for the user if the text is not valid for the cell.
pub(super) fn edit_cell(
    table: &TypeTable,
    def: &TypeDef,
    layout: DataLayout,
    cursor: Cursor,
    text: &str,
) -> Result<Option<(TypeDef, Key, String)>, String> {
    let text = text.trim();
    let mut def = def.clone();
    let union = matches!(def.kind, TypeKind::Union { .. });

    match &mut def.kind {
        TypeKind::Struct { size, fields } | TypeKind::Union { size, fields } => {
            let created = !matches!(cursor.key, Key::Item(_));
            let index = match cursor.key {
                Key::Item(index) if index < fields.len() => index,
                Key::Item(_) => return Ok(None),
                _ if text.is_empty() => return Ok(None),
                key => {
                    let offset = match key {
                        Key::Gap(offset) => offset,
                        _ if union => 0,
                        _ => fields
                            .iter()
                            .map(|f| f.offset + table.size_of(&f.ty, layout).unwrap_or(1))
                            .max()
                            .unwrap_or(0),
                    };
                    fields.push(Field {
                        offset,
                        name: format!("field_0x{offset:x}"),
                        ty: TypeExpr::Scalar(kirin_core::data::Scalar::Unsigned(1)),
                        comment: String::new(),
                        bits: None,
                    });
                    fields.len() - 1
                }
            };
            let before = fields[index].clone();
            let field = &mut fields[index];

            match cursor.column {
                Column::Offset if union => return Ok(None),
                Column::Offset => {
                    let offset =
                        parse_number(text).ok_or_else(|| format!("“{text}” is not an offset"))?;
                    if created {
                        field.name = format!("field_0x{offset:x}");
                    }
                    field.offset = offset;
                }
                Column::Type => {
                    if text.is_empty() {
                        return Err("A field needs a type, such as u32 or struct Node *".into());
                    }
                    field.ty = c::parse_type(text, table, layout)?;
                }
                Column::Name => {
                    if text.is_empty() {
                        return Err("A field needs a name".into());
                    }
                    field.name = text.to_owned();
                }
                Column::Comment => field.comment = text.to_owned(),
                Column::Size => return Ok(None),
            }
            if !created && *field == before {
                return Ok(None);
            }
            let field = field.clone();
            let length = table.size_of(&field.ty, layout)?;

            // Grow the record to fit a field that extends past its end.
            *size = (*size).max(field.offset.saturating_add(length));
            fields.sort_by_key(|f| (f.offset, f.bits.map_or(0, |b| b.start)));
            let index = fields.iter().position(|f| *f == field).unwrap_or(0);
            let label = if created {
                format!("Add field {}", field.name)
            } else {
                match cursor.column {
                    Column::Offset => format!("Move field {}", field.name),
                    Column::Type => format!("Change type of field {}", field.name),
                    Column::Name => format!("Rename field to {}", field.name),
                    _ => format!("Comment field {}", field.name),
                }
            };
            Ok(Some((def, Key::Item(index), label)))
        }
        TypeKind::Enum { members, .. } => {
            let created = !matches!(cursor.key, Key::Item(_));
            let index = match cursor.key {
                Key::Item(index) if index < members.len() => index,
                Key::Item(_) => return Ok(None),
                _ if text.is_empty() => return Ok(None),
                _ => {
                    let value = members
                        .iter()
                        .map(|m| m.value)
                        .max()
                        .map_or(0, |v| v.wrapping_add(1));
                    let name = (0..)
                        .map(|n| format!("MEMBER_{}", value.unsigned_abs() + n))
                        .find(|name| !members.iter().any(|m| &m.name == name))
                        .unwrap_or_default();
                    members.push(EnumMember {
                        name,
                        value,
                        comment: String::new(),
                    });
                    members.len() - 1
                }
            };
            let before = members[index].clone();
            let member = &mut members[index];

            match cursor.column {
                Column::Offset => {
                    member.value =
                        parse_signed(text).ok_or_else(|| format!("“{text}” is not a value"))?;
                }
                Column::Name => {
                    if text.is_empty() {
                        return Err("A member needs a name".into());
                    }
                    member.name = text.to_owned();
                }
                Column::Comment => member.comment = text.to_owned(),
                _ => return Ok(None),
            }
            if !created && *member == before {
                return Ok(None);
            }
            let member = member.clone();
            members.sort_by_key(|m| m.value);
            let index = members.iter().position(|m| *m == member).unwrap_or(0);
            let label = if created {
                format!("Add member {}", member.name)
            } else {
                format!("Edit member {}", member.name)
            };
            Ok(Some((def, Key::Item(index), label)))
        }
        _ => Ok(None),
    }
}

// Returns the cursor after moving by `step` in `rows`.
fn stepped(cursor: Option<Cursor>, rows: &[Row], def: &TypeDef, step: Move) -> Option<Cursor> {
    let columns = editable(def);

    if rows.is_empty() || columns.is_empty() {
        return None;
    }
    let cursor = cursor.unwrap_or(Cursor {
        key: rows[0].key,
        column: first_column(def),
    });
    let mut row = rows
        .iter()
        .position(|r| r.key == cursor.key)
        .unwrap_or_else(|| {
            // The row is gone, such as a gap that was filled. Fall back to the blank row, or
            // the first row when there is no blank row.
            match cursor.key {
                Key::Gap(_) | Key::Item(_) => rows
                    .len()
                    .saturating_sub(1)
                    .min(rows.iter().position(|r| r.key == Key::New).unwrap_or(0)),
                Key::New => rows.len() - 1,
            }
        });
    let mut column = columns
        .iter()
        .position(|c| *c == cursor.column)
        .unwrap_or(0);
    match step {
        Move::Stay => {}
        Move::Up => row = row.saturating_sub(1),
        Move::Down => row = (row + 1).min(rows.len() - 1),
        Move::Right if column + 1 < columns.len() => column += 1,
        Move::Right if row + 1 < rows.len() => {
            row += 1;
            column = 0;
        }
        Move::Left if column > 0 => column -= 1,
        Move::Left if row > 0 => {
            row -= 1;
            column = columns.len() - 1;
        }
        Move::Left | Move::Right => {}
    }
    Some(Cursor {
        key: rows[row].key,
        column: columns[column],
    })
}

//
// MARK: Grid interaction
//
impl TypesWindow {
    pub(super) fn item(&self) -> Option<usize> {
        match self.cursor {
            Some(Cursor {
                key: Key::Item(index),
                ..
            }) => Some(index),
            _ => None,
        }
    }

    /// Returns the indices of the selected fields or members.
    ///
    /// These are the marked rows, or otherwise the row under the cursor.
    pub(super) fn selection(&self) -> std::collections::BTreeSet<usize> {
        if self.marked.is_empty() {
            self.item().into_iter().collect()
        } else {
            self.marked.clone()
        }
    }

    fn selected(&self, key: Key) -> bool {
        match key {
            Key::Item(index) => self.selection().contains(&index),
            _ => self.marked.is_empty() && self.cursor.is_some_and(|c| c.key == key),
        }
    }

    // Marks every field or member row from the anchor to the cursor.
    fn extend_to_cursor(&mut self, rows: &[Row]) {
        let (Some(anchor), Some(cursor)) = (self.anchor, self.cursor) else {
            return;
        };
        let at = |key: Key| rows.iter().position(|r| r.key == key);
        let (Some(a), Some(b)) = (at(anchor), at(cursor.key)) else {
            return;
        };
        self.marked = rows[a.min(b)..=a.max(b)]
            .iter()
            .filter_map(|r| match r.key {
                Key::Item(index) => Some(index),
                _ => None,
            })
            .collect();
    }

    // Applies a row click to the selection. Shift extends from the anchor, Ctrl or Cmd toggles a
    // row, and a plain click selects a single row.
    fn click_row(&mut self, key: Key, modifiers: Modifiers, rows: &[Row]) {
        let toggle = modifiers.control || modifiers.platform;
        if modifiers.shift {
            if self.anchor.is_none() {
                self.anchor = self.cursor.map(|c| c.key).or(Some(key));
            }
            if let Some(cursor) = &mut self.cursor {
                cursor.key = key;
            }
            self.extend_to_cursor(rows);
        } else if toggle {
            if self.marked.is_empty() {
                self.marked = self.item().into_iter().collect();
            }
            if let Key::Item(index) = key
                && !self.marked.remove(&index)
            {
                self.marked.insert(index);
            }
            self.anchor = Some(key);
        } else {
            self.marked.clear();
            self.anchor = None;
        }
    }
    pub(super) fn select_all_rows(&mut self, cx: &mut Context<Self>) {
        if let Some((_, rows)) = self.current_rows(cx) {
            self.marked = rows
                .iter()
                .filter_map(|r| match r.key {
                    Key::Item(index) => Some(index),
                    _ => None,
                })
                .collect();
            self.anchor = None;
            cx.notify();
        }
    }

    /// Copies the selected rows as C declarations, with offsets in comments.
    pub(super) fn copy_rows(&self, cx: &mut Context<Self>) {
        let (Some((_, def)), selection) = (self.current(cx), self.selection()) else {
            return;
        };
        let table = self.table(cx);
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
        if !text.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    fn current_rows(&self, cx: &App) -> Option<(TypeDef, Vec<Row>)> {
        let (_, def) = self.current(cx)?;
        let rows = rows(&self.table(cx), &def, self.layout());
        Some((def, rows))
    }

    /// Puts the cursor on the row `key`, in `column` or otherwise in its current column.
    pub(super) fn select_cell(
        &mut self,
        key: Key,
        column: Option<Column>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.editing.is_some() {
            self.commit_edit(Move::Stay, window, cx);
        }
        let Some((def, rows)) = self.current_rows(cx) else {
            return;
        };
        let columns = editable(&def);
        let column = column
            .or(self.cursor.map(|c| c.column))
            .filter(|c| columns.contains(c))
            .unwrap_or_else(|| first_column(&def));
        let modifiers = window.modifiers();

        if self.cursor.is_none() {
            self.cursor = Some(Cursor { key, column });
        }
        self.click_row(key, modifiers, &rows);
        self.cursor = Some(Cursor { key, column });
        self.tab_origin = None;
        self.reveal(&rows);
        self.grid_focus.focus(window, cx);
        cx.notify();
    }

    fn reveal(&self, rows: &[Row]) {
        if let Some(cursor) = self.cursor
            && let Some(index) = rows.iter().position(|r| r.key == cursor.key)
        {
            self.grid_scroll
                .scroll_to_item(index, ScrollStrategy::Nearest);
        }
    }

    fn step(&mut self, step: Move, cx: &mut Context<Self>) {
        let Some((def, rows)) = self.current_rows(cx) else {
            return;
        };
        self.step_in(&rows, &def, step);
        self.reveal(&rows);
        cx.notify();
    }

    // Moves the cursor by `step`. Enter after tabbing across a row returns to the column where
    // the row was started, as in a spreadsheet.
    fn step_in(&mut self, rows: &[Row], def: &TypeDef, step: Move) {
        match step {
            Move::Left | Move::Right => {
                if self.tab_origin.is_none() {
                    self.tab_origin = self.cursor.map(|c| c.column);
                }
            }
            Move::Down => {}
            _ => self.tab_origin = None,
        }

        self.cursor = stepped(self.cursor, rows, def, step);

        if step == Move::Down
            && let (Some(cursor), Some(column)) = (&mut self.cursor, self.tab_origin.take())
        {
            cursor.column = column;
        }
    }

    /// Starts editing the cell under the cursor.
    ///
    /// `initial` is the typed text when typing began the edit. Otherwise the edit starts from
    /// the current cell text.
    pub(super) fn start_edit(
        &mut self,
        initial: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(cursor), Some((def, rows))) = (self.cursor, self.current_rows(cx)) else {
            return;
        };
        if !editable(&def).contains(&cursor.column) {
            return;
        }

        let text = initial.unwrap_or_else(|| {
            let row = rows.iter().find(|r| r.key == cursor.key);

            match (row, cursor.column) {
                // A bit field's width is not part of its type text.
                (Some(row), Column::Type) => row
                    .cells
                    .iter()
                    .find(|(c, _)| *c == Column::Type)
                    .map(|(_, text)| text.split(" : ").next().unwrap_or("").to_owned())
                    .unwrap_or_default(),
                (Some(row), column) if matches!(row.key, Key::Item(_)) => row
                    .cells
                    .iter()
                    .find(|(c, _)| *c == column)
                    .map(|(_, text)| text.clone())
                    .unwrap_or_default(),
                (Some(row), Column::Offset) if matches!(row.key, Key::Gap(_)) => {
                    row.cells[0].1.clone()
                }
                _ => String::new(),
            }
        });

        self.editing = Some(cursor);
        self.marked.clear();
        self.anchor = None;
        self.error = None;

        let end = text.encode_utf16().count() as u32;
        self.cell.update(cx, |input, cx| {
            input.set_value(text, window, cx);
            input.set_cursor_position(
                gpui_kit::component::input::Position::new(0, end),
                window,
                cx,
            );
        });

        cx.notify();
    }

    /// Returns `true` if a Type cell is being edited, so type names are offered.
    pub(super) fn completing(&self) -> bool {
        self.editing.is_some_and(|c| c.column == Column::Type)
    }

    pub(super) fn cancel_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editing.take().is_some() {
            self.error = None;
            self.grid_focus.focus(window, cx);
            cx.notify();
        }
    }

    pub(super) fn commit_edit(&mut self, step: Move, window: &mut Window, cx: &mut Context<Self>) {
        let Some(cursor) = self.editing.take() else {
            return;
        };
        let text = self.cell.read(cx).value().to_string();
        if self.grid_focus.contains_focused(window, cx) || step != Move::Stay {
            self.grid_focus.focus(window, cx);
        }
        if self.busy {
            // The user typed ahead of a save, so apply the edit once the save lands.
            self.queued.push((cursor, text, step));
            cx.notify();
            return;
        }
        self.apply_edit(cursor, text, step, window, cx);
    }

    pub(super) fn apply_edit(
        &mut self,
        cursor: Cursor,
        text: String,
        step: Move,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((id, def)) = self.current(cx) else {
            return;
        };
        let table = self.table(cx);
        let layout = self.layout();

        match edit_cell(&table, &def, layout, cursor, &text) {
            Ok(None) => {
                let rows = rows(&table, &def, layout);
                self.cursor = Some(cursor);
                self.step_in(&rows, &def, step);
                self.reveal(&rows);
                cx.notify();
            }
            Ok(Some((new, key, label))) => {
                let mut after = table.clone();
                after.insert(id, new.clone());
                let rows = rows(&after, &new, layout);
                self.cursor = Some(Cursor {
                    key,
                    column: cursor.column,
                });
                self.step_in(&rows, &new, step);
                self.reveal(&rows);
                self.save(label, vec![TypeEdit::Set(id, new)], Some(id), window, cx);
            }
            Err(message) => {
                // Keep what was typed, so the mistake can be corrected.
                self.queued.clear();
                self.error = Some(message);
                self.cursor = Some(cursor);
                self.editing = Some(cursor);
                self.cell.update(cx, |input, cx| input.focus(window, cx));
                cx.notify();
            }
        }
    }

    pub(super) fn grid_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.editing.is_some() {
            return;
        }
        let keystroke = &event.keystroke;
        let modifiers = keystroke.modifiers;
        let plain = !modifiers.control && !modifiers.alt && !modifiers.platform;

        match keystroke.key.as_str() {
            "up" if modifiers.alt => self.move_item(-1, window, cx),
            "down" if modifiers.alt => self.move_item(1, window, cx),
            "up" | "down" if plain && modifiers.shift => {
                if self.anchor.is_none() {
                    self.anchor = self.cursor.map(|c| c.key);
                }
                self.step(
                    if keystroke.key == "up" {
                        Move::Up
                    } else {
                        Move::Down
                    },
                    cx,
                );

                if let Some((_, rows)) = self.current_rows(cx) {
                    self.extend_to_cursor(&rows);
                }
            }
            "up" if plain => {
                self.marked.clear();
                self.anchor = None;
                self.step(Move::Up, cx)
            }
            "down" if plain => {
                self.marked.clear();
                self.anchor = None;
                self.step(Move::Down, cx)
            }
            "a" if (modifiers.control || modifiers.platform) && !modifiers.alt => {
                self.select_all_rows(cx)
            }
            "c" if (modifiers.control || modifiers.platform) && !modifiers.alt => {
                self.copy_rows(cx)
            }
            "left" if plain => self.step(Move::Left, cx),
            "right" if plain => self.step(Move::Right, cx),
            "tab" if modifiers.shift => self.step(Move::Left, cx),
            "tab" if plain => self.step(Move::Right, cx),
            "enter" | "f2" if plain => self.start_edit(None, window, cx),
            "delete" | "backspace" if plain && !self.selection().is_empty() => {
                self.remove_item(window, cx)
            }
            _ => {
                let Some(text) = keystroke
                    .key_char
                    .clone()
                    .filter(|t| plain && !t.chars().any(char::is_control) && !t.is_empty())
                else {
                    return;
                };

                if self.cursor.is_none() {
                    self.step(Move::Stay, cx);
                }
                self.start_edit(Some(text), window, cx);
            }
        }
        cx.stop_propagation();
    }

    //
    // MARK: Grid rendering
    //
    /// Returns the layout table with its column headings and rows.
    pub(super) fn grid(
        &self,
        table: &TypeTable,
        id: TypeId,
        def: &TypeDef,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let theme = cx.theme().clone();
        let rows = Arc::new(rows(table, def, self.layout()));
        let widths = self.column_widths(def);
        let problems: Vec<usize> = table
            .problems(id, def, self.layout())
            .iter()
            .filter_map(|p| p.field)
            .collect();
        let mut head = div()
            .flex()
            .items_center()
            .h(px(24.))
            .px_2()
            .text_xs()
            .font_weight(FontWeight::MEDIUM)
            .text_color(theme.muted_foreground)
            .border_b_1()
            .border_color(theme.border);
        for (column, width) in &widths {
            head = head.child(cell_box(*width).px_1().child(title(def, *column)));
        }
        let focused = self.grid_focus.contains_focused(window, cx);
        let def = def.clone();
        let list = uniform_list(
            "type-rows",
            rows.len(),
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                range
                    .map(|index| {
                        this.row(&rows[index], index, &def, &widths, &problems, focused, cx)
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&self.grid_scroll)
        .flex_1()
        .min_h_0();

        div()
            .key_context("TypesGrid")
            .track_focus(&self.grid_focus)
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                this.grid_key_down(event, window, cx)
            }))
            .child(head)
            .child(list)
    }

    // Returns fixed widths for every column but the last, which takes the remaining space.
    fn column_widths(&self, def: &TypeDef) -> Vec<(Column, f32)> {
        let room = ((self.widths.1 - 80. - 64. - 160.) / 2.).max(110.);
        columns(def)
            .iter()
            .map(|column| {
                let width = match (column, &def.kind) {
                    (Column::Comment, _) => 0.,
                    (Column::Offset, TypeKind::Enum { .. }) => 120.,
                    (Column::Name, TypeKind::Enum { .. }) => 240.,
                    (Column::Offset, _) => 80.,
                    (Column::Size, _) => 64.,
                    (Column::Type, _) => room.min(240.),
                    (Column::Name, _) => room.min(200.),
                };
                (*column, width)
            })
            .collect()
    }

    #[allow(clippy::too_many_arguments)]
    fn row(
        &self,
        row: &Row,
        index: usize,
        def: &TypeDef,
        widths: &[(Column, f32)],
        problems: &[usize],
        focused: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let key = row.key;
        let on_row = self.selected(key);
        let gap = matches!(key, Key::Gap(_));
        let problem = matches!(key, Key::Item(i) if problems.contains(&i));
        let enumeration = matches!(def.kind, TypeKind::Enum { .. });
        let mut element = div()
            .id(("type-row", index))
            .w_full()
            .flex()
            .items_center()
            .h(px(24.))
            .px_2()
            .text_xs()
            .when(on_row, |row| {
                row.bg(if focused {
                    theme.selection
                } else {
                    theme.selection.opacity(0.5)
                })
            })
            .when(!on_row, |row| {
                row.hover(|row| row.bg(theme.muted.opacity(0.4)))
            });

        for (position, (column, width)) in widths.iter().enumerate() {
            let column = *column;
            let text = row
                .cells
                .iter()
                .find(|(c, _)| *c == column)
                .map(|(_, t)| t.clone())
                .unwrap_or_default();
            let at = self.cursor == Some(Cursor { key, column });
            let editing = self.editing == Some(Cursor { key, column });
            let placeholder = match (key, column) {
                (Key::New, Column::Type) if !enumeration => Some("Add a field…"),
                (Key::New, Column::Name) if enumeration => Some("Add a member…"),
                (Key::Gap(_), Column::Type) => Some("undefined"),
                _ => None,
            };
            let mono = matches!(column, Column::Offset | Column::Size | Column::Type)
                || (column == Column::Name && !enumeration);
            let mut cell = cell_box(*width)
                .id(("type-cell", index * 8 + position))
                .h_full()
                .px_1()
                .flex()
                .items_center()
                .border_1()
                .border_color(if at && (focused || editing) {
                    theme.ring
                } else {
                    gpui_kit::transparent_black()
                })
                .when(gap || column == Column::Size, |cell| {
                    cell.text_color(theme.muted_foreground)
                })
                .when(problem && column == Column::Offset, |cell| {
                    cell.text_color(theme.warning)
                })
                .when(mono, |cell| {
                    cell.font_family(cx.theme().mono_font_family.clone())
                });
            if editing {
                let weak = cx.entity().downgrade();
                let tab = weak.clone();
                let back = weak.clone();
                let up = weak.clone();
                let down = weak.clone();
                cell = cell.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .relative()
                        .on_action(move |_: &Escape, window, cx| {
                            let _ = weak.update(cx, |this, cx| this.cancel_edit(window, cx));
                        })
                        .on_action(move |_: &IndentInline, window, cx| {
                            let _ = tab
                                .update(cx, |this, cx| this.commit_edit(Move::Right, window, cx));
                        })
                        .on_action(move |_: &OutdentInline, window, cx| {
                            let _ = back
                                .update(cx, |this, cx| this.commit_edit(Move::Left, window, cx));
                        })
                        .capture_action(move |_: &MoveUp, window, cx| {
                            // While type names are offered, the arrow keys move in
                            // the completion list.
                            let moved = up
                                .update(cx, |this, cx| {
                                    let listing = this.completing()
                                        && this.cell_types.read(cx).delegate().showing();
                                    if !listing {
                                        this.commit_edit(Move::Up, window, cx);
                                    }
                                    !listing
                                })
                                .unwrap_or(false);
                            if moved {
                                cx.stop_propagation();
                            }
                        })
                        .capture_action(move |_: &MoveDown, window, cx| {
                            // While type names are offered, the arrow keys move in
                            // the completion list.
                            let moved = down
                                .update(cx, |this, cx| {
                                    let listing = this.completing()
                                        && this.cell_types.read(cx).delegate().showing();
                                    if !listing {
                                        this.commit_edit(Move::Down, window, cx);
                                    }
                                    !listing
                                })
                                .unwrap_or(false);
                            if moved {
                                cx.stop_propagation();
                            }
                        })
                        .child({
                            let input = Input::new(&self.cell)
                                .appearance(false)
                                .xsmall()
                                .w_full()
                                .p_0();
                            if self.completing() {
                                input.list(&self.cell_types)
                            } else {
                                input
                            }
                        }),
                );
            } else {
                cell = cell
                    .overflow_hidden()
                    .child(match placeholder {
                        Some(text) => div()
                            .text_color(theme.muted_foreground)
                            .when(key == Key::New, |d| d.italic())
                            .child(text)
                            .into_any_element(),
                        None => div()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .child(text)
                            .into_any_element(),
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                            let again = this.cursor == Some(Cursor { key, column });
                            this.select_cell(key, Some(column), window, cx);

                            if event.click_count >= 2 || (again && key == Key::New) {
                                this.start_edit(None, window, cx);
                            }
                            cx.stop_propagation();
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, _, window, cx| {
                            // A right click inside the selection acts on it.
                            if !this.selected(key) {
                                this.select_cell(key, Some(column), window, cx);
                            }
                        }),
                    );
            }
            element = element.child(cell);
        }
        let weak = cx.entity().downgrade();
        let item = match key {
            Key::Item(i) => Some(i),
            _ => None,
        };
        let record = !enumeration;
        let movable = matches!(def.kind, TypeKind::Struct { .. });
        let noun = if enumeration { "member" } else { "field" };
        element
            .context_menu(move |menu, _, cx| {
                let run = |action: fn(&mut TypesWindow, &mut Window, &mut Context<TypesWindow>)| {
                    let weak = weak.clone();
                    move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                        let _ = weak.update(cx, |this, cx| action(this, window, cx));
                    }
                };
                let count = weak
                    .upgrade()
                    .map_or(0, |this| this.read(cx).selection().len());
                let many = count > 1;
                let mut menu = menu.item(
                    PopupMenuItem::new(if item.is_some() {
                        "Edit cell".to_owned()
                    } else {
                        format!("Add {noun}")
                    })
                    .disabled(many)
                    .on_click(run(|this, window, cx| this.start_edit(None, window, cx))),
                );

                if item.is_some() {
                    if movable {
                        menu = menu
                            .item(
                                PopupMenuItem::new("Move up").disabled(many).on_click(run(
                                    |this, window, cx| this.move_item(-1, window, cx),
                                )),
                            )
                            .item(
                                PopupMenuItem::new("Move down").disabled(many).on_click(run(
                                    |this, window, cx| this.move_item(1, window, cx),
                                )),
                            );
                    }
                    let plural = if many {
                        format!("{count} {noun}s")
                    } else {
                        noun.to_owned()
                    };
                    menu = menu
                        .separator()
                        .item(
                            PopupMenuItem::new(format!("Copy {plural} as C"))
                                .on_click(run(|this, _, cx| this.copy_rows(cx))),
                        )
                        .item(
                            PopupMenuItem::new(format!("Delete {plural}"))
                                .danger()
                                .on_click(run(|this, window, cx| this.remove_item(window, cx))),
                        );
                }
                if record {
                    menu = menu.separator().item(
                        PopupMenuItem::new("Pack fields")
                            .on_click(run(|this, window, cx| this.pack(window, cx))),
                    );
                }
                menu
            })
            .into_any_element()
    }
}

fn cell_box(width: f32) -> Div {
    if width > 0. {
        div().w(px(width)).flex_shrink_0()
    } else {
        div().flex_1().min_w_0()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LP64: DataLayout = DataLayout {
        pointer_bytes: 8,
        big_endian: false,
    };

    fn record() -> TypeDef {
        TypeDef {
            name: "S".into(),
            kind: TypeKind::Struct {
                size: 8,
                fields: vec![Field {
                    offset: 4,
                    name: "b".into(),
                    ty: TypeExpr::Scalar(kirin_core::data::Scalar::Unsigned(4)),
                    comment: String::new(),
                    bits: None,
                }],
            },
            comment: String::new(),
            provenance: Provenance::User,
        }
    }

    #[core::prelude::v1::test]
    fn typing_into_gaps_and_the_blank_row_adds_fields() {
        let table = TypeTable::default();
        let def = record();
        let keys: Vec<_> = rows(&table, &def, LP64).iter().map(|r| r.key).collect();
        assert_eq!(keys, [Key::Gap(0), Key::Item(0), Key::New]);

        // A type typed into the undefined bytes at 0 makes a field there.
        let cursor = Cursor {
            key: Key::Gap(0),
            column: Column::Type,
        };
        let (def, key, label) = edit_cell(&table, &def, LP64, cursor, "u16")
            .unwrap()
            .unwrap();
        assert_eq!(key, Key::Item(0));
        assert_eq!(label, "Add field field_0x0");
        assert_eq!(def.kind.fields()[0].offset, 0);

        // The blank row appends after the last field and grows the record.
        let cursor = Cursor {
            key: Key::New,
            column: Column::Type,
        };
        let (def, key, _) = edit_cell(&table, &def, LP64, cursor, "u64")
            .unwrap()
            .unwrap();
        assert_eq!(key, Key::Item(2));
        assert!(matches!(def.kind, TypeKind::Struct { size: 16, .. }));

        // Then its name; an unchanged cell is no edit.
        let cursor = Cursor {
            key,
            column: Column::Name,
        };
        let (def, _, label) = edit_cell(&table, &def, LP64, cursor, "count")
            .unwrap()
            .unwrap();
        assert_eq!(label, "Rename field to count");
        assert!(
            edit_cell(&table, &def, LP64, cursor, "count")
                .unwrap()
                .is_none()
        );
        assert!(
            edit_cell(
                &table,
                &def,
                LP64,
                Cursor {
                    key: Key::New,
                    column: Column::Name
                },
                " "
            )
            .unwrap()
            .is_none()
        );
        assert!(
            edit_cell(
                &table,
                &def,
                LP64,
                Cursor {
                    key: Key::Item(0),
                    column: Column::Type
                },
                "nonsense_t"
            )
            .is_err()
        );
    }

    #[core::prelude::v1::test]
    fn enter_after_tabbing_returns_to_the_starting_column() {
        let table = TypeTable::default();
        let def = record();
        let rows = rows(&table, &def, LP64);
        let start = Some(Cursor {
            key: Key::Item(0),
            column: Column::Type,
        });
        let right = stepped(start, &rows, &def, Move::Right).unwrap();
        assert_eq!(right.column, Column::Name);
        let wrapped = stepped(
            Some(Cursor {
                key: Key::Item(0),
                column: Column::Comment,
            }),
            &rows,
            &def,
            Move::Right,
        )
        .unwrap();
        assert_eq!(
            wrapped,
            Cursor {
                key: Key::New,
                column: Column::Offset
            }
        );
        let down = stepped(start, &rows, &def, Move::Down).unwrap();
        assert_eq!(down.key, Key::New);
    }
}
