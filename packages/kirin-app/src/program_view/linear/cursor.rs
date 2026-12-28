//! Cursor movement and selection widening in the listing.
//!
//! The listing cursor is an address. Kirin moves it through the listing and widens selections to
//! whole items.
//!
//! Inside unclassified bytes, the cursor moves byte by byte and keeps its column between rows, like
//! a hex editor cursor. Elsewhere it moves item by item.

use crate::program_view::linear::{Listing, Row};
use kirin_core::program::Program;
use std::ops::Range;

/// Cursor motion in the listing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Move {
    /// Moves one byte left inside unclassified bytes. Elsewhere, moves to the previous row.
    Left,
    /// Moves one byte right inside unclassified bytes. Elsewhere, moves to the next row.
    Right,
    /// Moves up one row. Inside unclassified bytes, the column is kept.
    Up,
    /// Moves down one row. Inside unclassified bytes, the column is kept.
    Down,
    /// Moves to the first byte of the row.
    RowStart,
    /// Moves to the last byte of an unclassified or padding row. On other rows, moves to the start.
    RowEnd,
    /// Moves to the first byte of the region that contains the cursor.
    RegionStart,
    /// Moves to the last byte of the region that contains the cursor.
    RegionEnd,

    /// Moves up by this many rows.
    PageUp(u64),

    /// Moves down by this many rows.
    PageDown(u64),
}

/// Returns the byte range of the item at `address`.
///
/// The item is the instruction or data item that contains `address`. If there is none,
/// the range is the single unclassified byte at `address`.
pub fn item_span(program: &Program, address: u64) -> Range<u64> {
    item_at(program, address).unwrap_or(address..address.saturating_add(1))
}

/// Returns the byte range of the instruction or data item that contains `address`.
///
/// Returns `None` if no instruction or data item contains `address`. An item with no bytes is
/// treated as one byte long.
pub fn item_at(program: &Program, address: u64) -> Option<Range<u64>> {
    let within = |start: u64, length: usize| {
        let end = start.saturating_add(length.max(1) as u64);
        (start <= address && address < end).then_some(start..end)
    };
    let instruction = program
        .instructions
        .partition_point(|i| i.address <= address)
        .checked_sub(1)
        .and_then(|index| {
            let i = &program.instructions[index];
            within(i.address, i.bytes.len())
        });
    let data = || {
        program
            .data
            .partition_point(|d| d.address <= address)
            .checked_sub(1)
            .and_then(|index| {
                let d = &program.data[index];
                within(d.address, d.bytes.len())
            })
    };

    instruction.or_else(data)
}

/// Returns the selection from `anchor` to `head`, widened to whole items at both ends.
pub fn span(program: &Program, anchor: u64, head: u64) -> Range<u64> {
    item_span(program, anchor.min(head)).start..item_span(program, anchor.max(head)).end
}

/// Returns the first unclassified mapped byte after the item at `from`.
///
/// Returns `None` if no unclassified mapped byte follows `from`.
pub fn next_unclassified(program: &Program, from: u64) -> Option<u64> {
    let end = |address: u64, length: usize| address.saturating_add(length.max(1) as u64);
    let mut at = item_span(program, from).end;
    let mut i = program
        .instructions
        .partition_point(|x| end(x.address, x.bytes.len()) <= at);
    let mut d = program
        .data
        .partition_point(|x| end(x.address, x.bytes.len()) <= at);

    loop {
        if !program.regions.iter().any(|r| r.contains(at)) {
            at = program
                .regions
                .iter()
                .map(|r| r.start)
                .filter(|start| *start > at)
                .min()?;
            continue;
        }
        if let Some(x) = program.instructions.get(i)
            && x.address <= at
        {
            at = at.max(end(x.address, x.bytes.len()));
            i += 1;
            continue;
        }
        if let Some(x) = program.data.get(d)
            && x.address <= at
        {
            at = at.max(end(x.address, x.bytes.len()));
            d += 1;
            continue;
        }
        return Some(at);
    }
}

/// Returns the start of the next data item after `from`.
pub fn next_data(program: &Program, from: u64) -> Option<u64> {
    let index = program.data.partition_point(|d| d.address <= from);
    program.data.get(index).map(|d| d.address)
}

/// Returns the first instruction address of the next code run after `from`.
///
/// Contiguous instructions form one run. If `from` is inside a run, the search skips the rest
/// of that run.
pub fn next_code(program: &Program, from: u64) -> Option<u64> {
    let mut index = program.instructions.partition_point(|i| i.address <= from);
    if let Some(previous) = index.checked_sub(1).map(|i| &program.instructions[i])
        && previous.address + previous.bytes.len() as u64 > from
    {
        // `from` is inside code, so the search skips to the end of this run.
        while let Some(next) = program.instructions.get(index)
            && let Some(before) = program.instructions.get(index - 1)
            && before.address + before.bytes.len() as u64 == next.address
        {
            index += 1;
        }
    }
    program.instructions.get(index).map(|i| i.address)
}

// Returns the address where the cursor lands in `row`.
//
// - With `last`, the cursor lands on the last byte of an unclassified or padding row.
// - On an unclassified row, the cursor lands on `column` within its 16-byte line, clamped to the
//   row. Without a `column`, it lands on the first byte of the row.
// - On any other row, the cursor lands on the start of its item.
fn land(row: &Row, column: Option<u64>, last: bool) -> u64 {
    match *row {
        Row::Undefined { end, .. } | Row::Padding { end, .. } if last => end - 1,
        Row::Undefined { start, end } => column
            .map(|column| ((start & !15) + column).clamp(start, end - 1))
            .unwrap_or(start),
        ref row => row.address(),
    }
}

// Returns the first selectable row at `index` or beyond it in the `forward` direction.
//
// If there is none in that direction, searches from `index` in the other direction.
fn nearest(listing: &Listing, index: u64, forward: bool) -> Option<(u64, Row)> {
    let ahead = |forward: bool| {
        let mut at = index as i64;
        let step = if forward { 1 } else { -1 };

        while at >= 0 && (at as u64) < listing.len() {
            if let Some(row) = listing.row(at as u64)
                && row.takes_cursor()
            {
                return Some((at as u64, row));
            }
            at += step;
        }
        None
    };
    ahead(forward).or_else(|| ahead(!forward))
}

/// Returns the cursor address after `motion` from `from`, or `None` if it cannot move.
pub fn moved(listing: &Listing, program: &Program, from: u64, motion: Move) -> Option<u64> {
    // A function heading has the same address as its entry. The cursor is placed on the entry row
    // below the heading.
    let mut index = listing.row_for_address(from)?;
    let mut row = listing.row(index)?;

    while !row.takes_cursor()
        && let Some(next) = listing.row(index + 1)
        && next.address() == from
    {
        index += 1;
        row = next;
    }

    let raw = matches!(row, Row::Undefined { .. });
    let column = raw.then_some(from % 16);
    let item = item_span(program, from);
    let vertical = |rows: i64| {
        let target = (index as i64 + rows).clamp(0, listing.len() as i64 - 1) as u64;
        let (_, landing) = nearest(listing, target, rows > 0)?;
        let to = land(&landing, column, false);
        if !item.contains(&to) {
            return Some(to);
        }

        // The rows of an array or record are part of that item, so a vertical move steps past all
        // of them.
        let (_, past) = if rows > 0 {
            nearest(listing, listing.row_for_address(item.end)?, true)?
        } else {
            nearest(
                listing,
                listing.row_for_address(item.start)?.checked_sub(1)?,
                false,
            )?
        };
        Some(land(&past, column, false))
    };

    let to = match (motion, &row) {
        (Move::Left, Row::Undefined { start, .. }) if from > *start => Some(from - 1),
        (Move::Left, _) => {
            let (_, previous) = nearest(listing, index.checked_sub(1)?, false)?;
            Some(land(&previous, None, true))
        }
        (Move::Right, Row::Undefined { end, .. }) if from + 1 < *end => Some(from + 1),
        (Move::Right, _) => {
            let (_, next) = nearest(listing, index + 1, true)?;
            Some(land(&next, None, false))
        }
        (Move::Up, _) => vertical(-1),
        (Move::Down, _) => vertical(1),
        (Move::PageUp(rows), _) => vertical(-(rows.max(1) as i64)),
        (Move::PageDown(rows), _) => vertical(rows.max(1) as i64),
        (Move::RowStart, row) => Some(land(row, Some(0), false)),
        (Move::RowEnd, row) => Some(land(row, None, true)),
        (Move::RegionStart | Move::RegionEnd, _) => {
            let region = program.regions.iter().find(|r| r.contains(from))?;
            let start = motion == Move::RegionStart;
            let edge = if start {
                region.start
            } else {
                region.start + (region.length - 1)
            };
            let (_, landing) = nearest(listing, listing.row_for_address(edge)?, start)?;
            Some(item_span(program, land(&landing, None, !start)).start)
        }
    }?;

    // The cursor never rests inside an item, so an address inside one moves to the start of the
    // item.
    let to = item_span(program, to).start;

    (to != from).then_some(to)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kirin_core::program::{DefinedData, Instruction, MemoryBlock, ReferenceKind};

    // Builds a program with a 3-byte instruction at 0x1000, unclassified bytes from 0x1003
    // to 0x1030, a 4-byte data item at 0x1030, and unclassified bytes from 0x1034 to 0x1040.
    fn program() -> Program {
        let mut program = kirin_core::program::sample();
        program.regions.truncate(1);
        program.regions[0].start = 0x1000;
        program.regions[0].length = 0x40;
        program.functions.clear();
        program.memory = vec![MemoryBlock {
            start: 0x1000,
            length: 0x40,
            file_offset: 0,
            source: None,
            bytes: vec![0; 0x40].into(),
        }];

        program.instructions = vec![Instruction {
            address: 0x1000,
            bytes: vec![0; 3].into(),
            mnemonic: "nop".into(),
            operands: "".into(),
            target: None,
            reference_kind: ReferenceKind::Unknown,
            memory_references: vec![].into(),
            filler: true,
            operand_pieces: Default::default(),
        }]
        .into();

        let mut data: DefinedData = program.data[0].clone();
        data.address = 0x1030;
        data.bytes = vec![0; 4];
        program.data = vec![data].into();

        program
    }

    #[test]
    fn bytes_move_like_a_hex_editor_and_items_move_whole() {
        let program = program();
        let listing = Listing::new(&program).unwrap();
        let go = |from, motion| moved(&listing, &program, from, motion);
        assert_eq!(go(0x1000, Move::Right), Some(0x1003));
        assert_eq!(go(0x1003, Move::Left), Some(0x1000));
        assert_eq!(go(0x1003, Move::Right), Some(0x1004));
        assert_eq!(go(0x100f, Move::Right), Some(0x1010));
        assert_eq!(go(0x1010, Move::Left), Some(0x100f));

        // Vertical moves keep the column, clamped inside a partial row.
        assert_eq!(go(0x1015, Move::Down), Some(0x1025));
        assert_eq!(go(0x1015, Move::Up), Some(0x1005));
        assert_eq!(go(0x1011, Move::Up), Some(0x1003));
        assert_eq!(go(0x1025, Move::Down), Some(0x1030));
        assert_eq!(go(0x1030, Move::Up), Some(0x1020));
        assert_eq!(go(0x1003, Move::Up), Some(0x1000));
        assert_eq!(go(0x1015, Move::RowStart), Some(0x1010));
        assert_eq!(go(0x1015, Move::RowEnd), Some(0x101f));
        assert_eq!(go(0x1015, Move::RegionStart), Some(0x1000));
        assert_eq!(go(0x1015, Move::RegionEnd), Some(0x103f));
        assert_eq!(go(0x1015, Move::PageDown(100)), Some(0x1035));
        assert_eq!(go(0x1030, Move::Down), Some(0x1034));
        assert_eq!(go(0x1035, Move::Down), None);
        assert_eq!(go(0x103f, Move::Right), None);

        // Moving from an item's interior byte behaves like moving from the item itself.
        assert_eq!(go(0x1001, Move::Right), Some(0x1003));
    }

    #[test]
    fn jumps_find_the_next_unclassified_data_and_code() {
        let program = program();
        assert_eq!(next_unclassified(&program, 0x1000), Some(0x1003));
        assert_eq!(next_unclassified(&program, 0x1003), Some(0x1004));
        assert_eq!(next_unclassified(&program, 0x102f), Some(0x1034));
        assert_eq!(next_unclassified(&program, 0x103f), None);
        assert_eq!(next_data(&program, 0x1000), Some(0x1030));
        assert_eq!(next_data(&program, 0x1030), None);
        assert_eq!(next_code(&program, 0x1001), None);
    }

    #[test]
    fn down_leaves_a_function_entry() {
        let mut program = program();
        program.functions = vec![kirin_core::program::Function {
            name: "f".into(),
            start: 0x1000,
            end: 0x1003,
            blocks: vec![],
            isa: None,
            noreturn: false,
            name_source: Default::default(),
        }]
        .into();
        let listing = Listing::new(&program).unwrap();
        assert_eq!(moved(&listing, &program, 0x1000, Move::Down), Some(0x1003));
        assert_eq!(moved(&listing, &program, 0x1003, Move::Up), Some(0x1000));
    }

    #[test]
    fn up_and_down_step_over_an_expanded_array() {
        let mut program = program();
        std::sync::Arc::make_mut(&mut program.data).push(DefinedData {
            address: 0x1003,
            bytes: (0..32).collect(),
            label: "table".into(),
            display: String::new(),
            kind: kirin_core::data::DataType::Array {
                element: kirin_core::data::Scalar::Unsigned(1),
                count: 32,
            },
        });
        std::sync::Arc::make_mut(&mut program.data).sort_by_key(|data| data.address);
        let listing = Listing::new(&program).unwrap();
        let go = |from, motion| moved(&listing, &program, from, motion);
        assert_eq!(go(0x1003, Move::Down), Some(0x1023));
        assert_eq!(go(0x1023, Move::Up), Some(0x1003));
        assert_eq!(go(0x1003, Move::Up), Some(0x1000));
        assert_eq!(go(0x1000, Move::Down), Some(0x1003));
    }

    #[test]
    fn selections_snap_to_whole_items() {
        let program = program();
        assert_eq!(item_span(&program, 0x1001), 0x1000..0x1003);
        assert_eq!(item_span(&program, 0x1010), 0x1010..0x1011);
        assert_eq!(item_span(&program, 0x1032), 0x1030..0x1034);
        assert_eq!(span(&program, 0x1012, 0x1010), 0x1010..0x1013);
        assert_eq!(span(&program, 0x1001, 0x1031), 0x1000..0x1034);
    }
}
