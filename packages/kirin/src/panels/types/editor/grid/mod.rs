//! Layout table of a record, edited like a spreadsheet.
//!
//! The arrow keys and Tab move the cursor. Typing, Enter, F2, or a double click starts editing a
//! cell. Enter commits and moves down, Tab commits and moves right, and Escape cancels the edit.
//! The last row is always blank, and typing into it adds a field or member. Typing into undefined
//! bytes creates a field at that offset.

mod cell;
mod keys;
pub(crate) mod marks;
mod menu;
mod row;
mod view;

pub(super) use marks::Marks;
pub(super) use view::GridProps;

use kirin_app::knowledge::action::Action;
use kirin_app::types::c;
use kirin_app::types::problems::size_error_text;
use kirin_core::{
    data::DataLayout,
    types::{EnumMember, Field, Spelling, TypeDef, TypeExpr, TypeKind, TypeTable},
};

use super::numbers::{parse_number, parse_signed};

/// Key of a row of the layout table for the cursor and selection.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) enum Key {
    /// Field or member, by index.
    Item(usize),
    /// Undefined bytes that start at an offset.
    Gap(u64),
    /// Blank row that adds a field or member.
    New,
}

/// Column of the layout table.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) enum Column {
    /// Offset of a field, or the value of an enumeration member.
    Offset,
    Size,
    Type,
    Name,
    Comment,
}

/// Cell on which the cursor is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Cursor {
    pub key: Key,
    pub column: Column,
}

/// Step of the cursor, or `Stay` to leave it where it is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Move {
    Stay,
    Up,
    Down,
    Left,
    Right,
}

/// Row of the layout table with the text shown in each of its columns.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Row {
    pub key: Key,
    pub cells: Vec<(Column, String)>,
}

/// Returns the columns that the rows of `def` show.
///
/// Returns no columns for a kind that has no table. The columns are:
///
/// - A structure: offset, size, type, name, and comment.
/// - A union: size, type, name, and comment.
/// - An enumeration: offset, name, and comment. Its offset column shows the value of the member.
pub(crate) fn columns(def: &TypeDef) -> &'static [Column] {
    use Column::*;
    match def.kind {
        TypeKind::Struct { .. } => &[Offset, Size, Type, Name, Comment],
        TypeKind::Union { .. } => &[Size, Type, Name, Comment],
        TypeKind::Enum { .. } => &[Offset, Name, Comment],
        _ => &[],
    }
}

/// Returns the columns that the user can edit, which excludes the computed size.
pub(crate) fn editable(def: &TypeDef) -> Vec<Column> {
    columns(def)
        .iter()
        .copied()
        .filter(|c| *c != Column::Size)
        .collect()
}

/// Returns the column in which the cursor starts when it has no column yet.
///
/// An enumeration has no type column, so its cursor starts in the name column.
pub(crate) fn first_column(def: &TypeDef) -> Column {
    match def.kind {
        TypeKind::Enum { .. } => Column::Name,
        _ => Column::Type,
    }
}

/// Returns the heading of `column` in the table of `def`.
///
/// The offset column of an enumeration is headed "Value".
pub(crate) fn title(def: &TypeDef, column: Column) -> String {
    match (column, &def.kind) {
        (Column::Offset, TypeKind::Enum { .. }) => tr!("column-value"),
        (Column::Offset, _) => tr!("column-offset"),
        (Column::Size, _) => tr!("column-size"),
        (Column::Type, _) => tr!("column-type"),
        (Column::Name, _) => tr!("column-name"),
        (Column::Comment, _) => tr!("column-comment"),
    }
}

/// Returns the rows of the layout table for `def`.
///
/// Each field or member has a row. A structure also has a gap row for each run of undefined bytes.
/// The blank row that adds a field or member comes last. A kind without a table has no rows.
pub(crate) fn rows(table: &TypeTable, def: &TypeDef, layout: DataLayout) -> Vec<Row> {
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

/// Returns the edit that `text` makes to the cell at `cursor` in `def`.
///
/// # Returns
///
/// - Returns `Ok(None)` if the edit changes nothing. That happens when the text equals the value of
///   the cell, when the text is empty on a gap or the blank row, and for a column that cannot be
///   edited (e.g. the offset of a union).
/// - Otherwise, returns the new definition, the key of the edited row in it, and the undo step.
///
/// # Errors
///
/// Returns a message for the user if `text` is not valid for the cell (e.g. an offset that is not a
/// number or a type that the table does not know).
pub(crate) fn edit_cell(
    table: &TypeTable,
    def: &TypeDef,
    layout: DataLayout,
    cursor: Cursor,
    text: &str,
) -> Result<Option<(TypeDef, Key, Action)>, String> {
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
                    let offset = parse_number(text)
                        .ok_or_else(|| tr!("types-offset-invalid", text = text))?;
                    if created {
                        field.name = format!("field_0x{offset:x}");
                    }
                    field.offset = offset;
                }
                Column::Type => {
                    if text.is_empty() {
                        return Err(tr!("types-field-needs-type"));
                    }
                    field.ty = c::parse_type(text, table, layout)?;
                }
                Column::Name => {
                    if text.is_empty() {
                        return Err(tr!("types-field-needs-name"));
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
            let length = table
                .size_of(&field.ty, layout)
                .map_err(|error| size_error_text(&error))?;
            // The record grows to fit, as in a layout editor when a field passes the end.
            *size = (*size).max(field.offset.saturating_add(length));
            fields.sort_by_key(|f| (f.offset, f.bits.map_or(0, |b| b.start)));
            let index = fields.iter().position(|f| *f == field).unwrap_or(0);
            let name = field.name.clone();
            let action = if created {
                Action::AddField { name }
            } else {
                match cursor.column {
                    Column::Offset => Action::MoveField { name },
                    Column::Type => Action::RetypeField { name },
                    Column::Name => Action::RenameField {
                        from: before.name.clone(),
                        to: name,
                    },
                    _ => Action::CommentField { name },
                }
            };
            Ok(Some((def, Key::Item(index), action)))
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
                    member.value = parse_signed(text)
                        .ok_or_else(|| tr!("types-value-invalid", text = text))?;
                }
                Column::Name => {
                    if text.is_empty() {
                        return Err(tr!("types-member-needs-name"));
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
            let name = member.name.clone();
            let action = if created {
                Action::AddMember { name }
            } else {
                Action::EditMember { name }
            };
            Ok(Some((def, Key::Item(index), action)))
        }
        _ => Ok(None),
    }
}

/// Returns the cursor after `step` in `rows`.
///
/// Starts from the first row and column if `cursor` is `None`. Returns `None` if `rows` is empty or
/// `def` has no editable column.
pub(crate) fn stepped(
    cursor: Option<Cursor>,
    rows: &[Row],
    def: &TypeDef,
    step: Move,
) -> Option<Cursor> {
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
            // If the row is gone (e.g. a gap that a new field filled), the cursor moves to
            // the blank row.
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

#[cfg(test)]
mod tests {
    use super::*;
    use kirin_core::types::Provenance;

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
        // A type typed into the undefined bytes at 0 creates a field there.
        let cursor = Cursor {
            key: Key::Gap(0),
            column: Column::Type,
        };
        let (def, key, label) = edit_cell(&table, &def, LP64, cursor, "u16")
            .unwrap()
            .unwrap();
        assert_eq!(key, Key::Item(0));
        assert_eq!(label.text(), "add field field_0x0");
        assert_eq!(def.kind.fields()[0].offset, 0);
        // The blank row appends a field after the last one. The record grows to fit it.
        let cursor = Cursor {
            key: Key::New,
            column: Column::Type,
        };
        let (def, key, _) = edit_cell(&table, &def, LP64, cursor, "u64")
            .unwrap()
            .unwrap();
        assert_eq!(key, Key::Item(2));
        assert!(matches!(def.kind, TypeKind::Struct { size: 16, .. }));
        // The name follows. An unchanged cell makes no edit.
        let cursor = Cursor {
            key,
            column: Column::Name,
        };
        let (def, _, label) = edit_cell(&table, &def, LP64, cursor, "count")
            .unwrap()
            .unwrap();
        assert_eq!(label.text(), "rename field field_0x8 to count");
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
