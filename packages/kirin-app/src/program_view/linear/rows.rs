//! Rows of a program listing, and the spans that stand for runs of rows without
//! materializing one row per byte.

use kirin_core::data::{DataLayout, DataType, Scalar};
use kirin_core::program::{AnalysisObject, DefinedData, Instruction, Instructions};
use std::ops::Range;

//
// MARK: Listing rows
//
/// One row in a program listing.
#[derive(Clone, Debug, PartialEq)]
pub enum Row {
    Function {
        address: u64,
        name: String,
    },
    Instruction {
        address: u64,
        length: u64,
        mnemonic: std::sync::Arc<str>,
        operands: std::sync::Arc<str>,
        target: Option<u64>,
    },
    Data {
        address: u64,
        length: u64,
        label: String,
        display: String,
        /// Value of a pointer item; it may not be a mapped address.
        target: Option<u64>,
    },
    Undefined {
        start: u64,
        end: u64,
    },
    Unmapped {
        start: u64,
        end: u64,
    },

    /// Heads a memory region (`start..end`); it holds no bytes.
    Region {
        start: u64,
        end: u64,
        name: String,
        /// `rwx`, with `-` for a missing permission.
        permissions: String,
    },

    /// Heads a long unclassified run (`start..end`); it holds no bytes.
    Gap {
        start: u64,
        end: u64,
    },

    /// Filler shown as one row until expanded: whole 16-byte lines of one
    /// byte in an unclassified run, or decoded nop/int3/udf between functions.
    Padding {
        start: u64,
        end: u64,
        fill: Fill,
    },

    /// Heads the instruction at `address`, which is a branch target or has a loader label.
    ///
    /// It holds no bytes. Function entries have a [`Row::Function`] heading instead.
    Label {
        address: u64,
    },

    /// Heads an array or a composite item, whose elements or fields follow.
    Item {
        address: u64,
        length: u64,
        kind: ItemKind,
        label: String,

        /// Type of the item, such as `u32[16]` or `struct sensor[3]`.
        title: String,

        /// If true, the item shows as this row alone.
        collapsed: bool,
    },

    /// One line of elements of a scalar array.
    Elements {
        address: u64,
        length: u64,

        /// Index of the first element on the line.
        first: u64,

        /// Number of elements the line covers.
        count: u64,

        /// Number of elements in the array.
        total: u64,

        /// Element values, each padded to one width so that columns line up across lines.
        ///
        /// A repeated run holds its single value.
        values: Vec<String>,

        /// If true, all `count` elements hold the single value in `values`.
        repeated: bool,

        /// Value of a pointer element; it may not be a mapped address.
        target: Option<u64>,
    },

    /// One field of a composite item.
    ///
    /// An array of records also has a field row for each element, whose `path` is `[2]` and
    /// whose `value` summarizes the element.
    Field {
        address: u64,
        length: u64,

        /// Nesting level, 0 for the fields of the item or for its element rows.
        depth: u8,

        /// Field path such as `header.flags` or `[2].next`, empty for a gap.
        path: String,
        type_text: String,

        /// Text of the value read from the bytes. A nested record or array shows a summary of
        /// its first members.
        value: String,

        /// Value of a pointer field; it may not be a mapped address.
        target: Option<u64>,

        /// Field comment from the enclosing type definition.
        comment: String,

        /// Widths in characters of the name and type columns of the item.
        ///
        /// The name width counts two characters of indentation per level.
        columns: (u16, u16),
    },
}

/// Kind of item that a [`Row::Item`] heading introduces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ItemKind {
    Array,
    Structure,
    Union,
}

/// Content of a collapsed padding run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fill {
    /// Unclassified lines of this byte.
    Byte(u8),

    /// Decoded filler instructions outside any function.
    Code { mnemonic: String, count: u64 },
}

impl Row {
    /// Returns the number of bytes the row covers.
    ///
    /// Heading rows, such as functions and regions, cover no bytes.
    pub fn byte_len(&self) -> u64 {
        match self {
            Self::Instruction { length, .. }
            | Self::Data { length, .. }
            | Self::Item { length, .. }
            | Self::Elements { length, .. }
            | Self::Field { length, .. } => *length,
            Self::Undefined { start, end } | Self::Padding { start, end, .. } => end - start,
            Self::Function { .. }
            | Self::Label { .. }
            | Self::Unmapped { .. }
            | Self::Gap { .. }
            | Self::Region { .. } => 0,
        }
    }

    /// Returns `true` if the cursor can rest on the row.
    ///
    /// Function, label, run and region headings and the heading of an expanded item name or
    /// bound the rows below them, and unmapped rows have no bytes, so the cursor passes over
    /// them. A collapsed item heading stands for its item and takes the cursor.
    pub fn takes_cursor(&self) -> bool {
        !matches!(
            self,
            Self::Function { .. }
                | Self::Item {
                    collapsed: false,
                    ..
                }
                | Self::Label { .. }
                | Self::Unmapped { .. }
                | Self::Gap { .. }
                | Self::Region { .. }
        )
    }

    /// Returns the first address of the row.
    pub fn address(&self) -> u64 {
        match self {
            Self::Function { address, .. }
            | Self::Label { address }
            | Self::Instruction { address, .. }
            | Self::Data { address, .. }
            | Self::Item { address, .. }
            | Self::Elements { address, .. }
            | Self::Field { address, .. } => *address,
            Self::Undefined { start, .. }
            | Self::Unmapped { start, .. }
            | Self::Gap { start, .. }
            | Self::Region { start, .. }
            | Self::Padding { start, .. } => *start,
        }
    }
}

/// Consecutive instruction rows, read from the instruction list of the program.
///
/// The listing shares that list instead of copying it, so building a listing allocates
/// nothing per instruction. Full `Row` values exist only for visible rows.
#[derive(Clone, Debug)]
pub(super) struct InstructionRun {
    pub(super) code: Instructions,
    pub(super) range: Range<usize>,
}

impl InstructionRun {
    pub(super) fn instructions(&self) -> &[Instruction] {
        &self.code[self.range.clone()]
    }
}

/// Returns the listing row of `instruction`.
pub(super) fn instruction_row(instruction: &Instruction) -> Row {
    Row::Instruction {
        address: instruction.address,
        length: instruction.bytes.len() as u64,
        mnemonic: instruction.mnemonic.clone(),
        operands: instruction.operands.clone(),
        target: instruction.target,
    }
}

#[derive(Clone, Debug)]
pub(super) enum Span {
    Instructions(InstructionRun),
    Single(Row),
    Undefined {
        start: u64,
        length: u64,
    },

    /// Filler: one `Row::Padding` until expanded, then ordinary
    /// unclassified lines, or the decoded instructions in `code`.
    Padding {
        start: u64,
        end: u64,
        fill: Fill,
        expanded: bool,
        code: Option<std::sync::Arc<[Row]>>,
    },

    /// A scalar array: a heading row, then lines of elements rendered per visible row.
    ///
    /// Collapsed, the whole array is its heading (view state, like padding).
    Array {
        collapsed: bool,
        address: u64,
        label: String,
        element: Scalar,
        count: u64,
        layout: DataLayout,
        bytes: std::sync::Arc<[u8]>,

        rows: ElementRows,

        /// Width that every element value is padded to, from the widest value.
        width: usize,
    },

    /// An item of a user type: a heading row, then for each of `count`
    /// elements an element row (when there are several) and one row per
    /// field line. Field values are read from `bytes` per visible row.
    Composite {
        collapsed: bool,
        address: u64,
        label: String,
        kind: ItemKind,
        /// `struct Entry` or `struct Entry[12]`.
        title: String,
        /// `struct Entry`, for element rows.
        element_title: String,
        count: u64,
        element: u64,
        lines: std::sync::Arc<[kirin_core::types::FieldLine]>,
        layout: DataLayout,
        bytes: std::sync::Arc<[u8]>,
        types: std::sync::Arc<kirin_core::types::TypeTable>,

        /// Name and type column widths, as in [`Row::Field`].
        columns: (u16, u16),
    },
}

/// Part of a listing that folds into one row and unfolds into its contents.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fold {
    pub kind: FoldKind,

    /// Address of the first byte of the fold.
    pub start: u64,

    /// If true, the fold shows its contents.
    pub expanded: bool,
}

/// Kind of listing content that folds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum FoldKind {
    /// A run of padding bytes or padding instructions.
    Padding,

    /// An array or an item of a user type.
    Item,
}

/// Element rows of an expanded scalar array.
///
/// Elements show `per_row` to a line, on line boundaries. A run of one repeated value at
/// least two lines long shows as one row instead, and the lines next to it are cut short
/// at its edges.
#[derive(Clone, Debug)]
pub(super) struct ElementRows {
    count: u64,
    per_row: u64,
    runs: std::sync::Arc<[Run]>,
}

/// Elements of an array that all hold one value and show as one row.
#[derive(Clone, Copy, Debug)]
struct Run {
    /// Element row that shows the run.
    row: u64,

    /// First element of the run.
    first: u64,

    /// Number of elements in the run, at least two lines worth.
    count: u64,
}

impl ElementRows {
    // Finds the runs of `bytes`, an array of `size`-byte elements shown `per_row` to a line.
    pub(super) fn new(bytes: &[u8], size: u64, per_row: u64) -> Self {
        let count = bytes.len() as u64 / size;
        let element = |index: u64| &bytes[(index * size) as usize..((index + 1) * size) as usize];
        let mut runs = Vec::new();
        let mut row = 0;
        let mut next = 0;
        let mut first = 0;

        while first < count {
            let mut end = first + 1;
            while end < count && element(end) == element(first) {
                end += 1;
            }
            if end - first >= 2 * per_row {
                row += Self::gap_rows(next, first, per_row);
                runs.push(Run {
                    row,
                    first,
                    count: end - first,
                });
                row += 1;
                next = end;
            }
            first = end;
        }
        Self {
            count,
            per_row,
            runs: runs.into(),
        }
    }

    // Returns the number of line rows that show the elements from `start` to `end`.
    fn gap_rows(start: u64, end: u64, per_row: u64) -> u64 {
        if end <= start {
            return 0;
        }
        (end - 1) / per_row - start / per_row + 1
    }

    // Returns the first row after `run` and the first element it shows.
    fn after(run: Option<&Run>) -> (u64, u64) {
        run.map_or((0, 0), |run| (run.row + 1, run.first + run.count))
    }

    /// Returns the number of element rows.
    pub(super) fn len(&self) -> u64 {
        let (row, start) = Self::after(self.runs.last());
        row + Self::gap_rows(start, self.count, self.per_row)
    }

    /// Returns the first element, element count and whether the elements are one run, for
    /// the element row `row`.
    pub(super) fn elements(&self, row: u64) -> (u64, u64, bool) {
        let index = self.runs.partition_point(|run| run.row <= row);
        let previous = index.checked_sub(1).map(|index| &self.runs[index]);
        if let Some(run) = previous.filter(|run| run.row == row) {
            return (run.first, run.count, true);
        }
        let (base, start) = Self::after(previous);
        let end = self.runs.get(index).map_or(self.count, |run| run.first);
        let line = start / self.per_row + (row - base);
        let first = (line * self.per_row).max(start);
        let last = ((line + 1) * self.per_row).min(end);
        (first, last - first, false)
    }

    /// Returns the element row that shows the element `index`.
    pub(super) fn row(&self, index: u64) -> u64 {
        let previous = self
            .runs
            .partition_point(|run| run.first <= index)
            .checked_sub(1)
            .map(|position| &self.runs[position]);
        if let Some(run) = previous.filter(|run| index < run.first + run.count) {
            return run.row;
        }
        let (base, start) = Self::after(previous);
        base + index / self.per_row - start / self.per_row
    }
}

// Returns the summary of a record or array: its first member values, such as `{ 1, 0x2, … }`.
//
// `members` starts with the first member line and may run past the last one. Members are
// the lines at `depth` until a line above it.
fn summary(
    members: &[kirin_core::types::FieldLine],
    depth: u8,
    types: &kirin_core::types::TypeTable,
    item: &[u8],
    layout: DataLayout,
) -> String {
    const SHOWN: usize = 4;
    let mut values = members
        .iter()
        .take_while(|line| line.depth >= depth)
        .filter(|line| line.depth == depth && !line.path.is_empty())
        .map(|line| match line.value {
            kirin_core::types::Value::Open => "{…}".to_owned(),
            _ => types.value_text(line, item, layout),
        });
    let shown: Vec<_> = values.by_ref().take(SHOWN).collect();
    let more = if values.next().is_some() { ", …" } else { "" };
    format!("{{ {}{more} }}", shown.join(", "))
}

// Returns the row of a single instruction or data item.
pub(super) fn object_row(object: AnalysisObject, layout: DataLayout) -> Row {
    match object {
        AnalysisObject::Instruction(_, value) => instruction_row(value),
        AnalysisObject::Data(value) => Row::Data {
            address: value.address,
            length: value.bytes.len() as u64,
            label: value.label.clone(),
            display: value.display.clone(),
            target: match value.kind {
                DataType::Scalar(Scalar::Pointer) => Scalar::Pointer.read(&value.bytes, layout),
                _ => None,
            },
        },
    }
}

// Returns the span that shows `data` in the listing.
pub(super) fn data_span(
    data: &DefinedData,
    layout: DataLayout,
    types: &std::sync::Arc<kirin_core::types::TypeTable>,
) -> Span {
    if let DefinedData {
        address,
        bytes,
        label,
        kind: kind @ DataType::Typed { id, count },
        ..
    } = data
        && let Ok(element) = types.def_size(*id, layout)
        && element > 0
        && element * u64::from(*count) == bytes.len() as u64
    {
        let lines = types.lines(*id, layout);
        let element_title = types.reference(*id);
        let several = *count > 1;
        let indent = |depth: u8| 2 * (usize::from(depth) + usize::from(several));
        let name = lines
            .iter()
            .map(|line| indent(line.depth) + line.name().chars().count())
            .chain(several.then(|| format!("[{}]", count - 1).len()))
            .max()
            .unwrap_or(0);
        let type_text = lines
            .iter()
            .map(|line| line.type_text.chars().count())
            .chain(several.then(|| element_title.chars().count()))
            .max()
            .unwrap_or(0);
        let union = matches!(
            types.resolve(&kirin_core::types::TypeExpr::Named(*id)),
            kirin_core::types::TypeExpr::Named(resolved)
                if matches!(
                    types.get(*resolved).map(|def| &def.kind),
                    Some(kirin_core::types::TypeKind::Union { .. })
                )
        );
        return Span::Composite {
            collapsed: false,
            address: *address,
            label: label.clone(),
            kind: match (several, union) {
                (true, _) => ItemKind::Array,
                (false, true) => ItemKind::Union,
                (false, false) => ItemKind::Structure,
            },
            title: kind.spelled(types),
            element_title,
            count: (*count).into(),
            element,
            lines: lines.into(),
            layout,
            bytes: bytes.as_slice().into(),
            types: types.clone(),
            columns: (
                u16::try_from(name).unwrap_or(u16::MAX),
                u16::try_from(type_text).unwrap_or(u16::MAX),
            ),
        };
    }

    match data {
        DefinedData {
            address,
            bytes,
            label,
            kind: DataType::Array { element, count },
            ..
        } => Span::Array {
            collapsed: false,
            address: *address,
            label: label.clone(),
            element: *element,
            count: (*count).into(),
            layout,
            bytes: bytes.as_slice().into(),
            rows: ElementRows::new(bytes, element.size(layout), element.per_row(layout)),
            width: element.column_width(bytes, layout),
        },
        data => Span::Single(object_row(AnalysisObject::Data(data), layout)),
    }
}

// Returns the rows of an unclassified run: one per 16-byte-aligned line it touches.
pub(super) fn undefined_rows(start: u64, length: u64) -> u64 {
    match length {
        0 => 0,
        _ => (start + (length - 1)) / 16 - start / 16 + 1,
    }
}

impl Span {
    pub(super) fn address(&self) -> u64 {
        match self {
            Self::Single(row) => row.address(),
            Self::Instructions(run) => run.instructions()[0].address,
            Self::Undefined { start, .. } | Self::Padding { start, .. } => *start,
            Self::Array { address, .. } | Self::Composite { address, .. } => *address,
        }
    }

    // Returns the rows per element of an expanded composite, element row included.
    pub(super) fn per_element(count: u64, lines: usize) -> u64 {
        lines as u64 + u64::from(count > 1)
    }

    pub(super) fn rows(&self) -> u64 {
        match self {
            Self::Single(_) => 1,
            Self::Instructions(run) => run.range.len() as u64,
            Self::Padding {
                start,
                end,
                expanded,
                code,
                ..
            } => match (expanded, code) {
                (false, _) => 1,
                (true, Some(code)) => code.len() as u64,
                (true, None) => undefined_rows(*start, end - start),
            },
            Self::Undefined { start, length } => undefined_rows(*start, *length),
            Self::Array {
                collapsed: true, ..
            } => 1,
            Self::Array { rows, .. } => 1 + rows.len(),
            Self::Composite {
                collapsed: true, ..
            } => 1,
            Self::Composite { count, lines, .. } => {
                1 + count * Self::per_element(*count, lines.len())
            }
        }
    }

    pub(super) fn row(&self, offset: u64) -> Row {
        match self {
            Self::Single(row) => row.clone(),
            Self::Instructions(run) => instruction_row(&run.instructions()[offset as usize]),
            Self::Padding {
                start,
                end,
                fill,
                expanded: false,
                ..
            } => Row::Padding {
                start: *start,
                end: *end,
                fill: fill.clone(),
            },
            Self::Padding {
                code: Some(code), ..
            } => code[offset as usize].clone(),
            // Byte padding is 16-byte aligned, so each expanded line is whole.
            Self::Padding { start, .. } => Row::Undefined {
                start: start + offset * 16,
                end: start + offset * 16 + 16,
            },
            Self::Array {
                collapsed,
                address,
                label,
                element,
                count,
                layout,
                ..
            } if offset == 0 => Row::Item {
                address: *address,
                length: count * element.size(*layout),
                kind: ItemKind::Array,
                label: label.clone(),
                title: format!("{element}[{count}]"),
                collapsed: *collapsed,
            },
            Self::Array {
                address,
                element,
                count,
                layout,
                bytes,
                rows,
                width,
                ..
            } => {
                let size = element.size(*layout);
                let (first, shown, repeated) = rows.elements(offset - 1);
                let bytes = &bytes[(first * size) as usize..((first + shown) * size) as usize];
                let values = if repeated {
                    vec![element.column_text(bytes, *layout, *width)]
                } else {
                    bytes
                        .chunks_exact(size as usize)
                        .map(|bytes| element.column_text(bytes, *layout, *width))
                        .collect()
                };
                Row::Elements {
                    address: address + first * size,
                    length: shown * size,
                    first,
                    count: shown,
                    total: *count,
                    values,
                    repeated,
                    target: (*element == Scalar::Pointer)
                        .then(|| element.read(bytes, *layout))
                        .flatten(),
                }
            }
            Self::Composite {
                collapsed,
                address,
                label,
                kind,
                title,
                element_title,
                count,
                element,
                lines,
                layout,
                bytes,
                types,
                columns,
            } => {
                if offset == 0 {
                    return Row::Item {
                        address: *address,
                        length: count * element,
                        kind: *kind,
                        label: label.clone(),
                        title: title.clone(),
                        collapsed: *collapsed,
                    };
                }
                let per = Self::per_element(*count, lines.len());
                let index = (offset - 1) / per;
                let mut line = (offset - 1) % per;
                let base = address + index * element;
                let several = *count > 1;
                let start = (index * element) as usize;
                let item = &bytes[start..start + *element as usize];
                if several {
                    if line == 0 {
                        return Row::Field {
                            address: base,
                            length: *element,
                            depth: 0,
                            path: format!("[{index}]"),
                            type_text: element_title.clone(),
                            value: summary(lines, 0, types, item, *layout),
                            target: None,
                            comment: String::new(),
                            columns: *columns,
                        };
                    }
                    line -= 1;
                }
                let field = &lines[line as usize];
                let value = match field.value {
                    kirin_core::types::Value::Open => summary(
                        &lines[line as usize + 1..],
                        field.depth + 1,
                        types,
                        item,
                        *layout,
                    ),
                    _ => types.value_text(field, item, *layout),
                };
                Row::Field {
                    address: base + field.offset,
                    length: field.size,
                    depth: field.depth + u8::from(several),
                    path: match (several, field.path.is_empty()) {
                        (true, false) => format!("[{index}].{}", field.path),
                        _ => field.path.clone(),
                    },
                    type_text: field.type_text.clone(),
                    value,
                    target: field
                        .is_pointer()
                        .then(|| {
                            item.get(field.offset as usize..)
                                .and_then(|b| Scalar::Pointer.read(b, *layout))
                        })
                        .flatten(),
                    comment: field.comment.clone(),
                    columns: *columns,
                }
            }
            Self::Undefined { start, length } => {
                // Rows are aligned to 16 bytes, so a column is an address's low
                // nibble; the first and last rows may be partial.
                let row = if offset == 0 {
                    *start
                } else {
                    (start & !15) + offset * 16
                };
                Row::Undefined {
                    start: row,
                    end: (row & !15)
                        .saturating_add(16)
                        .min(start.saturating_add(*length)),
                }
            }
        }
    }
}
