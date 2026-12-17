//! Rows of a program listing and the spans they are built from.
//!
//! A span is a run of rows (e.g. the instructions of a function or the lines of an array),
//! so the listing has no row for each byte. Rows are built from a span only when they are shown.

use kirin_core::data::{DataLayout, DataType, Scalar};
use kirin_core::program::{AnalysisObject, DefinedData, Instruction, Instructions};
use std::ops::Range;

//
// MARK: Listing rows
//
/// One row in a program listing.
#[derive(Clone, Debug, PartialEq)]
pub enum Row {
    /// Heading of a function, at its entry address.
    Function {
        /// Entry address of the function.
        address: u64,
        /// Name of the function in the program before any user name is applied.
        name: String,
    },
    /// One instruction.
    Instruction {
        /// First byte address of the instruction.
        address: u64,
        /// Number of bytes in the instruction.
        length: u64,
        /// Mnemonic of the instruction.
        ///
        /// The `Arc` is shared with the instruction so that the listing does not copy the text.
        mnemonic: std::sync::Arc<str>,
        /// Operand text. The `Arc` is shared with the instruction in the same way.
        operands: std::sync::Arc<str>,
        /// Address that the instruction refers to, or `None` if there is none.
        target: Option<u64>,
    },
    /// One P-code operation belonging to an instruction.
    Pcode {
        /// First byte address of the instruction.
        address: u64,
        /// Number of bytes in the instruction.
        length: u64,
        /// Index of this P-code operation within the instruction.
        op_index: usize,
    },
    /// Data item shown on one line (e.g. a scalar or a pointer).
    Data {
        /// First byte address of the item.
        address: u64,
        /// Number of bytes in the item.
        length: u64,
        /// Name of the item.
        label: String,
        /// Text of the value as formatted for the listing.
        display: String,
        /// Pointer value of the item. It need not be a mapped address.
        target: Option<u64>,
    },
    /// Unclassified bytes from `start` to `end` within one 16-byte line.
    Undefined {
        /// Address of the first unclassified byte.
        start: u64,
        /// Address after the last unclassified byte.
        end: u64,
    },
    /// Range of addresses that no memory region maps. The row has no bytes.
    Unmapped {
        /// First unmapped address.
        start: u64,
        /// Address after the unmapped range.
        end: u64,
    },

    /// Heading of a memory region from `start` to `end`. The row has no bytes.
    Region {
        /// First address of the region.
        start: u64,
        /// Address after the region's last byte.
        end: u64,
        /// Name that the loader gave the region.
        name: String,
        /// Permissions as `rwx`, with `-` for a missing permission.
        permissions: String,
    },

    /// Heading of a long unclassified run from `start` to `end`. The row has no bytes.
    Gap {
        /// First address of the run.
        start: u64,
        /// Address after the run.
        end: u64,
    },

    /// Filler shown as one row until it is expanded.
    ///
    /// Filler is either whole 16-byte lines of a repeated byte in an unclassified run, or a run of
    /// filler instructions outside any function (e.g. `nop` or `int3`).
    Padding {
        /// First address of the filler.
        start: u64,
        /// Address after the filler.
        end: u64,
        /// Content of the filler.
        fill: Fill,
    },

    /// Heading of the instruction at `address` when it is a branch target or has a label.
    ///
    /// The row has no bytes. Function entries have a [`Row::Function`] heading instead.
    Label {
        /// Address of the labeled instruction.
        address: u64,
    },

    /// Heading of an array or a composite item. The elements or fields follow it.
    Item {
        /// First byte address of the item.
        address: u64,
        /// Number of bytes in the item.
        length: u64,
        /// Kind of the item. It selects the tag shown in the listing.
        kind: ItemKind,
        /// Name of the item.
        label: String,

        /// Type of the item (e.g. `u32[16]` or `struct sensor[3]`).
        title: String,

        /// If true, only this heading is shown. Its elements and fields are hidden.
        collapsed: bool,
    },

    /// One line of scalar array elements.
    Elements {
        /// First byte address for the elements on this line.
        address: u64,
        /// Number of bytes on the line.
        length: u64,

        /// Index of the first element on the line.
        first: u64,

        /// Number of elements on the line.
        count: u64,

        /// Number of elements in the array.
        total: u64,

        /// Element values, each padded to the same width so that columns line up across lines.
        ///
        /// If `repeated` is true, this contains the single value of the run.
        values: Vec<String>,

        /// If true, all `count` elements have the single value in `values`.
        repeated: bool,

        /// Pointer value of the first element on the line. It is `None` unless the elements are
        /// pointers.
        target: Option<u64>,
    },

    /// Field of a composite item.
    ///
    /// An array of records also has one field row per element. The `path` of such a row is `[2]`,
    /// and its `value` summarizes the element.
    Field {
        /// First byte address of the field.
        address: u64,
        /// Number of bytes in the field.
        length: u64,

        /// Nesting level (0 for top-level fields and element rows).
        depth: u8,

        /// Field path (e.g. `header.flags` or `[2].next`). It is empty for a gap.
        path: String,
        /// Type of the field as text.
        type_text: String,

        /// Text of the value read from the bytes. A nested record or array shows a summary of its
        /// first members.
        value: String,

        /// Pointer value of the field.
        ///
        /// It is `None` unless the field is a pointer, and it need not be a mapped address.
        target: Option<u64>,

        /// Field comment from the enclosing type definition.
        comment: String,

        /// Character widths for the name and type columns, shared across all rows of the item.
        ///
        /// The name width counts two characters of indentation per nesting level.
        columns: (u16, u16),
    },
}

/// Kind of item that a [`Row::Item`] heading introduces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ItemKind {
    /// Array of multiple elements with the same type.
    Array,
    /// Structure. Its fields follow its heading.
    Structure,
    /// Union. Its fields overlap in the same bytes.
    Union,
}

/// Content of a collapsed padding run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fill {
    /// Unclassified lines that consist of this byte.
    Byte(u8),

    /// Decoded filler instructions outside any function.
    ///
    /// `mnemonic` is the lowercase mnemonics joined by `/`, and `count` is the number of
    /// instructions.
    Code { mnemonic: String, count: u64 },
}

impl Row {
    /// Returns the number of bytes in the row.
    ///
    /// Heading rows (e.g. functions and regions) have no bytes.
    pub fn byte_len(&self) -> u64 {
        match self {
            Self::Instruction { length, .. }
            | Self::Pcode { length, .. }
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
    /// The cursor passes over the rows that head or bound other rows and over the rows that have no
    /// bytes:
    ///
    /// - Function, label, region, and unclassified run headings.
    /// - The heading of an expanded item.
    /// - Unmapped rows.
    ///
    /// The cursor can rest on a collapsed item heading, because it stands for the whole item.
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
            | Self::Pcode { address, .. }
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

//
// MARK: Spans
//
/// Consecutive instructions of the program, read from its instruction list.
///
/// The run shares that list instead of copying it so that building a listing allocates nothing per
/// instruction. The `Row` values are built only for the rows on screen.
#[derive(Clone, Debug)]
pub(super) struct InstructionRun {
    pub(super) code: Instructions,
    pub(super) range: Range<usize>,
    /// Prefix sums of row counts per instruction (`len == range.len() + 1`) when P-code is active.
    pub(super) pcode_offsets: Option<Vec<u64>>,
    /// Per-instruction flag indicating whether lifted P-code exists for that instruction.
    pub(super) pcode_lifted: Option<Vec<bool>>,
}

impl InstructionRun {
    pub(super) fn instructions(&self) -> &[Instruction] {
        &self.code[self.range.clone()]
    }

    pub(super) fn rows(&self) -> u64 {
        self.pcode_offsets
            .as_ref()
            .and_then(|o| o.last().copied())
            .unwrap_or(self.range.len() as u64)
    }

    pub(super) fn row_of_index(&self, index: usize) -> u64 {
        self.pcode_offsets
            .as_ref()
            .map_or(index as u64, |o| o[index])
    }

    pub(super) fn row(&self, offset: u64) -> Row {
        if let Some(offsets) = &self.pcode_offsets {
            let instr = offsets
                .partition_point(|&start| start <= offset)
                .saturating_sub(1);
            let instruction = &self.instructions()[instr];
            if self
                .pcode_lifted
                .as_ref()
                .is_none_or(|lifted| lifted[instr])
            {
                let op_index = (offset - offsets[instr]) as usize;
                return Row::Pcode {
                    address: instruction.address,
                    length: instruction.bytes.len() as u64,
                    op_index,
                };
            }
            return instruction_row(instruction);
        }
        instruction_row(&self.instructions()[offset as usize])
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

/// Run of listing rows. `Listing` keys each span by its first row.
#[derive(Clone, Debug)]
pub(super) enum Span {
    Instructions(InstructionRun),
    Single(Row),
    Undefined {
        start: u64,
        length: u64,
    },

    /// Filler shown as one `Row::Padding` until it is expanded.
    ///
    /// When expanded, the listing shows the unclassified lines, or the instruction rows in `code`
    /// if there are any.
    Padding {
        start: u64,
        end: u64,
        fill: Fill,
        expanded: bool,
        code: Option<std::sync::Arc<[Row]>>,
    },

    /// Scalar array shown as a heading row followed by element lines.
    ///
    /// `row` builds each element line when the line becomes visible. When the array is collapsed,
    /// the heading is the whole array. Collapsing is view state, as it is for padding.
    Array {
        collapsed: bool,
        address: u64,
        label: String,
        element: Scalar,
        count: u64,
        layout: DataLayout,
        bytes: std::sync::Arc<[u8]>,

        rows: ElementRows,

        /// Column width every element value is padded to (matching the widest value).
        width: usize,
    },

    /// User-typed item shown as a heading row followed by its element and field rows.
    ///
    /// Each of the `count` elements has an element row (when there are several) and one row per
    /// field line. Field values are read from `bytes` only for the rows that are visible.
    Composite {
        collapsed: bool,
        address: u64,
        label: String,
        kind: ItemKind,
        /// Title such as `struct Entry` or `struct Entry[12]`.
        title: String,
        /// Title of the element rows (e.g. `struct Entry`).
        element_title: String,
        count: u64,
        element: u64,
        lines: std::sync::Arc<[kirin_core::types::FieldLine]>,
        layout: DataLayout,
        bytes: std::sync::Arc<[u8]>,
        types: std::sync::Arc<kirin_core::types::TypeTable>,

        /// Widths of the name and type columns, as in [`Row::Field`].
        columns: (u16, u16),
    },
}

/// Part of a listing that folds into one row and unfolds into its contents.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fold {
    /// Kind of fold (padding or an item).
    pub kind: FoldKind,

    /// First byte address of the fold.
    pub start: u64,

    /// If true, the fold shows its contents.
    pub expanded: bool,
}

/// Kind of listing content that folds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum FoldKind {
    /// Run of padding bytes or padding instructions.
    Padding,

    /// Array or user-typed item.
    Item,
}

//
// MARK: Array elements
//
/// Element rows of an expanded scalar array.
///
/// Each line contains `per_row` elements and starts at a multiple of `per_row`. A run of one
/// repeated value that is at least two lines long is shown as one row instead. The lines next to
/// the run are cut short at its edges.
#[derive(Clone, Debug)]
pub(super) struct ElementRows {
    count: u64,
    per_row: u64,
    runs: std::sync::Arc<[Run]>,
}

/// Run of array elements that all have one value. The run is shown as one row.
#[derive(Clone, Copy, Debug)]
struct Run {
    /// Element row that shows the run.
    row: u64,

    /// First element of the run.
    first: u64,

    /// Number of elements in the run. It is at least two lines' worth.
    count: u64,
}

impl ElementRows {
    // Finds the runs of `bytes`, an array of `size`-byte elements shown `per_row` per line.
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

    // Returns the first row and first element after `run`. Without a run, both are
    // zero.
    fn after(run: Option<&Run>) -> (u64, u64) {
        run.map_or((0, 0), |run| (run.row + 1, run.first + run.count))
    }

    /// Returns the number of element rows.
    pub(super) fn len(&self) -> u64 {
        let (row, start) = Self::after(self.runs.last());
        row + Self::gap_rows(start, self.count, self.per_row)
    }

    /// Returns the first element, element count, and repeated-run flag of the element row `row`.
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

//
// MARK: Span building
//
// Returns the summary of a record or array, which lists its first member values (e.g. `{ 1,
// 0x2, … }`).
//
// `members` starts with the first member line and may run past the last one. The members are the
// lines at `depth`, up to the first line that is shallower than `depth`.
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

// Returns the row count for an unclassified run. There is one row for each 16-byte-aligned line
// that the run touches.
pub(super) fn undefined_rows(start: u64, length: u64) -> u64 {
    match length {
        0 => 0,
        _ => (start + (length - 1)) / 16 - start / 16 + 1,
    }
}

//
// MARK: Span rows
//
impl Span {
    pub(super) fn address(&self) -> u64 {
        match self {
            Self::Single(row) => row.address(),
            Self::Instructions(run) => run.instructions()[0].address,
            Self::Undefined { start, .. } | Self::Padding { start, .. } => *start,
            Self::Array { address, .. } | Self::Composite { address, .. } => *address,
        }
    }

    // Returns the row count per element of an expanded composite, including its element row.
    pub(super) fn per_element(count: u64, lines: usize) -> u64 {
        lines as u64 + u64::from(count > 1)
    }

    pub(super) fn rows(&self) -> u64 {
        match self {
            Self::Single(_) => 1,
            Self::Instructions(run) => run.rows(),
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

    /// Number of rows this span occupies without P-code expansion (one row per instruction).
    pub(super) fn base_rows(&self) -> u64 {
        match self {
            Self::Instructions(run) => run.range.len() as u64,
            _ => self.rows(),
        }
    }

    pub(super) fn row(&self, offset: u64) -> Row {
        match self {
            Self::Single(row) => row.clone(),
            Self::Instructions(run) => run.row(offset),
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
            // Byte padding starts on a 16-byte boundary, so each expanded line is a whole line.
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
                // Rows start at 16-byte boundaries, so the column of a byte is the low nibble of
                // its address. Only the first and last rows can be partial.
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
