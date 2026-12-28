//! Linear presentation of a program view, built on its listing.
//!
//! The listing has one row per heading, instruction, data line, or field. It stores runs of rows as
//! spans so that a large image is listed without a row per byte. The submodules build on the
//! listing:
//!
//! - `text` formats rows and estimates column widths. It uses `bytes` for byte columns.
//! - `scroll` maps exact row numbers to a virtualized viewport.
//! - `cursor`, `sticky`, `branch_arrows`, `minimap`, `preview`, and `copy` provide the cursor,
//!   headings, arrows, overview, hover previews, and copied text.

pub mod branch_arrows;
pub mod bytes;
pub mod copy;
pub mod cursor;
pub mod minimap;
pub mod preview;
pub mod scroll;
pub mod sticky;
pub mod text;

mod build;
mod rows;

pub use rows::{Fill, Fold, FoldKind, ItemKind, Row};

use kirin_core::data::DataLayout;
use kirin_core::program::{AnalysisObject, Instructions, Program};
use rows::{InstructionRun, Span, data_span};
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

//
// MARK: Listing
//
/// Rows of a program listing. They are stored as spans so that a mapped image needs no row per
/// byte.
#[derive(Clone, Debug)]
pub struct Listing {
    spans: Vec<(u64, Span)>,
    rows: u64,
    // Populated only while P-code expansion is active so the minimap keeps a stable
    // one-row-per-instruction coordinate space.
    base_starts: Vec<u64>,
    base_rows: u64,
    // Padding starts collapsed and items start expanded, so the sets contain only the folds that
    // differ from that. `keep_folds` carries them over to a rebuilt listing.
    expanded_padding: BTreeSet<u64>,
    collapsed_items: BTreeSet<u64>,
}

/// Category for a run of listing rows, used by the minimap and text width estimates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ListingKind {
    /// Function headings.
    Function,
    /// Instruction rows, labels, and padding that shows code.
    Instruction,
    /// Data rows. These include the headings, elements, and fields of arrays and typed items.
    Data,
    /// Unclassified bytes, gaps, and padding without code.
    Undefined,
    /// Unmapped space and region headings.
    Unmapped,
}

impl Listing {
    fn empty() -> Self {
        Self {
            spans: Vec::new(),
            rows: 0,
            base_starts: Vec::new(),
            base_rows: 0,
            expanded_padding: BTreeSet::new(),
            collapsed_items: BTreeSet::new(),
        }
    }

    /// Iterates over the runs of the listing as `(first row, row count, kind)`.
    ///
    /// Each span is one run, so large undecoded spans are not expanded into individual rows.
    pub fn runs(&self) -> impl Iterator<Item = (u64, u64, ListingKind)> + '_ {
        self.spans.iter().map(|(start, span)| {
            let kind = match span {
                Span::Instructions(_) | Span::Padding { code: Some(_), .. } => {
                    ListingKind::Instruction
                }
                Span::Undefined { .. } | Span::Padding { .. } => ListingKind::Undefined,
                Span::Array { .. } | Span::Composite { .. } => ListingKind::Data,
                Span::Single(row) => match row {
                    Row::Function { .. } => ListingKind::Function,
                    Row::Label { .. } | Row::Instruction { .. } | Row::Pcode { .. } => {
                        ListingKind::Instruction
                    }
                    Row::Data { .. }
                    | Row::Item { .. }
                    | Row::Elements { .. }
                    | Row::Field { .. } => ListingKind::Data,
                    Row::Undefined { .. } | Row::Gap { .. } | Row::Padding { .. } => {
                        ListingKind::Undefined
                    }

                    // A region break is one blank row, like a gap.
                    Row::Unmapped { .. } | Row::Region { .. } => ListingKind::Unmapped,
                },
            };
            (*start, span.rows(), kind)
        })
    }

    /// Iterates over the runs of the listing in unexpanded base-row coordinates (one row per
    /// instruction, independent of P-code lifting).
    pub fn base_runs(&self) -> impl Iterator<Item = (u64, u64, ListingKind)> + '_ {
        let mut base = 0u64;
        self.spans.iter().map(move |(_, span)| {
            let start = base;
            let count = span.base_rows();
            base += count;
            let kind = match span {
                Span::Instructions(_) | Span::Padding { code: Some(_), .. } => {
                    ListingKind::Instruction
                }
                Span::Undefined { .. } | Span::Padding { .. } => ListingKind::Undefined,
                Span::Array { .. } | Span::Composite { .. } => ListingKind::Data,
                Span::Single(row) => match row {
                    Row::Function { .. } => ListingKind::Function,
                    Row::Label { .. } | Row::Instruction { .. } | Row::Pcode { .. } => {
                        ListingKind::Instruction
                    }
                    Row::Data { .. }
                    | Row::Item { .. }
                    | Row::Elements { .. }
                    | Row::Field { .. } => ListingKind::Data,
                    Row::Undefined { .. } | Row::Gap { .. } | Row::Padding { .. } => {
                        ListingKind::Undefined
                    }
                    Row::Unmapped { .. } | Row::Region { .. } => ListingKind::Unmapped,
                },
            };
            (start, count, kind)
        })
    }

    /// Returns the number of rows in the listing.
    pub fn len(&self) -> u64 {
        self.rows
    }

    /// Returns the number of rows in unexpanded base-row coordinates.
    pub fn base_len(&self) -> u64 {
        if self.base_starts.is_empty() {
            self.rows
        } else {
            self.base_rows
        }
    }

    /// Returns `true` if any instruction run in the listing is currently expanded to P-code rows.
    pub fn has_pcode(&self) -> bool {
        !self.base_starts.is_empty()
    }

    /// Maps a display row index to its stable unexpanded base-row index.
    pub fn base_row(&self, row: u64) -> u64 {
        if self.base_starts.is_empty() {
            return row.min(self.rows);
        }
        if row >= self.rows {
            return self.base_rows;
        }
        let span_index = self
            .spans
            .partition_point(|(start, _)| *start <= row)
            .saturating_sub(1);
        let (span_start, span) = &self.spans[span_index];
        let offset = row - *span_start;
        let base_offset = match span {
            Span::Instructions(run) => match &run.pcode_offsets {
                Some(offsets) => offsets.partition_point(|&o| o <= offset).saturating_sub(1) as u64,
                None => offset,
            },
            _ => offset,
        };
        self.base_starts[span_index] + base_offset
    }

    /// Maps an unexpanded base-row index back to its first display row index.
    pub fn row_from_base(&self, base: u64) -> u64 {
        if self.base_starts.is_empty() {
            return base.min(self.rows.saturating_sub(1));
        }
        if self.rows == 0 {
            return 0;
        }
        if base >= self.base_rows {
            return self.rows - 1;
        }
        let span_index = self
            .base_starts
            .partition_point(|&start| start <= base)
            .saturating_sub(1);
        let (span_start, span) = &self.spans[span_index];
        let base_offset = base - self.base_starts[span_index];
        let display_offset = match span {
            Span::Instructions(run) => match &run.pcode_offsets {
                Some(offsets) => {
                    let idx = (base_offset as usize).min(run.range.len().saturating_sub(1));
                    offsets[idx]
                }
                None => base_offset,
            },
            _ => base_offset,
        };
        *span_start + display_offset
    }

    /// Returns `true` if the listing has no rows.
    pub fn is_empty(&self) -> bool {
        self.rows == 0
    }

    /// Returns the row at `index`.
    pub fn row(&self, index: u64) -> Option<Row> {
        if index >= self.rows {
            return None;
        }
        let span_index = self
            .spans
            .partition_point(|(start, _)| *start <= index)
            .checked_sub(1)?;
        let (start, span) = &self.spans[span_index];
        Some(span.row(index - start))
    }

    /// Adds or removes the label row above the instruction at `address`.
    ///
    /// Only the run of instructions that contains `address` is split, so the rest of the
    /// listing is not rebuilt. Returns `true` if a row was added or removed. Returns `false` if
    /// the label row already has the requested state, or if no instruction starts at `address`.
    pub fn set_label(&mut self, address: u64, shown: bool) -> bool {
        let first = self
            .spans
            .partition_point(|(_, span)| span.address() < address);

        // Region and gap headings at the address come before its label row.
        let at_address =
            (first..self.spans.len()).take_while(|&index| self.spans[index].1.address() == address);
        let label = at_address
            .clone()
            .find(|&index| matches!(self.spans[index].1, Span::Single(Row::Label { .. })));

        match (label, shown) {
            (Some(index), false) => {
                self.spans.remove(index);
                for (start, _) in &mut self.spans[index..] {
                    *start -= 1;
                }
                self.rows -= 1;
                true
            }
            (None, true) => {
                let code = at_address
                    .clone()
                    .find(|&index| matches!(self.spans[index].1, Span::Instructions(_)));
                let Some(index) = code.or_else(|| self.split_instructions(first, address)) else {
                    return false;
                };
                let row = self.spans[index].0;
                self.spans
                    .insert(index, (row, Span::Single(Row::Label { address })));
                for (start, _) in &mut self.spans[index + 1..] {
                    *start += 1;
                }
                self.rows += 1;
                true
            }
            _ => false,
        }
    }

    // Splits the instruction run before span `index` at `address` so that the instruction there
    // starts a run. Returns the index of the run that starts at `address`.
    fn split_instructions(&mut self, index: usize, address: u64) -> Option<usize> {
        let before = index.checked_sub(1)?;
        let (start, Span::Instructions(run)) = &mut self.spans[before] else {
            return None;
        };
        let offset = run
            .instructions()
            .binary_search_by_key(&address, |i| i.address)
            .ok()?;
        let row = *start + run.row_of_index(offset);
        let split = run.range.start + offset;
        let rest_offsets = run.pcode_offsets.as_mut().map(|offsets| {
            let base = offsets[offset];
            let tail: Vec<u64> = offsets[offset..].iter().map(|&v| v - base).collect();
            offsets.truncate(offset + 1);
            tail
        });
        let rest_lifted = run
            .pcode_lifted
            .as_mut()
            .map(|lifted| lifted.split_off(offset));
        let rest = InstructionRun {
            code: run.code.clone(),
            range: split..run.range.end,
            pcode_offsets: rest_offsets,
            pcode_lifted: rest_lifted,
        };
        run.range.end = split;
        self.spans.insert(index, (row, Span::Instructions(rest)));
        Some(index)
    }

    /// Returns the fold opened or closed by row `index`, or `None` if the row is not foldable.
    ///
    /// A padding run opens a fold on its first row, and an array or user-typed item opens one on
    /// its heading. Other rows have no fold.
    pub fn fold(&self, index: u64) -> Option<Fold> {
        if index >= self.rows {
            return None;
        }
        let (start, span) = &self.spans[self
            .spans
            .partition_point(|(start, _)| *start <= index)
            .checked_sub(1)?];
        if index != *start {
            return None;
        }
        match span {
            Span::Padding {
                start, expanded, ..
            } => Some(Fold {
                kind: FoldKind::Padding,
                start: *start,
                expanded: *expanded,
            }),
            Span::Array {
                address, collapsed, ..
            }
            | Span::Composite {
                address, collapsed, ..
            } => Some(Fold {
                kind: FoldKind::Item,
                start: *address,
                expanded: !collapsed,
            }),
            _ => None,
        }
    }

    /// Returns the rows in `range`. The range is truncated at the end of the listing.
    pub fn page(&self, range: Range<u64>) -> Vec<Row> {
        (range.start..range.end.min(self.rows))
            .filter_map(|i| self.row(i))
            .collect()
    }

    /// Returns the heading row of the memory region that starts at `address`.
    pub fn region_heading(&self, address: u64) -> Option<u64> {
        let first = self
            .spans
            .partition_point(|(_, span)| span.address() < address);
        self.spans[first..]
            .iter()
            .take_while(|(_, span)| span.address() == address)
            .find_map(|(index, span)| {
                matches!(span, Span::Single(Row::Region { .. })).then_some(*index)
            })
    }

    /// Returns the index of the row that shows `address`, keeping a function heading at an entry.
    pub fn row_for_address(&self, address: u64) -> Option<u64> {
        self.find_row(address, false)
    }

    /// Returns the index of the item row that shows `address`, skipping past any function heading.
    pub fn item_row_for_address(&self, address: u64) -> Option<u64> {
        self.find_row(address, true)
    }

    fn find_row(&self, address: u64, skip_function: bool) -> Option<u64> {
        // Spans are in address order. The lower bound finds a function heading at an exact entry.
        // The span before it contains the interior bytes. No address index or row expansion is
        // needed.
        let next = self
            .spans
            .partition_point(|(_, span)| span.address() < address);

        let candidate = if self
            .spans
            .get(next)
            .is_some_and(|(_, span)| span.address() == address)
        {
            next
        } else {
            next.checked_sub(1)?
        };

        // Region, gap, and label headings are not byte positions, so an address at the start of one
        // belongs to the row after it. A function heading is kept unless `skip_function` is set.
        let mut candidate = candidate;

        while let Some((_, Span::Single(row))) = self.spans.get(candidate) {
            let skip = match row {
                Row::Region { start, .. }
                | Row::Gap { start, .. }
                | Row::Label { address: start } => *start == address,
                Row::Function { address: start, .. } => skip_function && *start == address,
                _ => false,
            };
            if skip {
                candidate += 1;
            } else {
                break;
            }
        }
        let (index, span) = self.spans.get(candidate)?;

        match span {
            Span::Instructions(run) => {
                let code = run.instructions();
                let offset = code
                    .partition_point(|i| i.address <= address)
                    .checked_sub(1)?;
                let instruction = &code[offset];
                (address - instruction.address < instruction.bytes.len() as u64)
                    .then_some(index + run.row_of_index(offset))
            }
            Span::Undefined { start, length } if address - start < *length => {
                Some(index + address / 16 - start / 16)
            }
            Span::Array {
                collapsed,
                address: start,
                element,
                count,
                layout,
                rows,
                ..
            } if address - start < count * element.size(*layout) => Some(match collapsed {
                // Every byte of a collapsed array is listed at its heading row.
                true => *index,
                false if address == *start => *index,
                false => index + 1 + rows.row((address - start) / element.size(*layout)),
            }),
            Span::Composite {
                collapsed,
                address: start,
                count,
                element,
                lines,
                ..
            } if address - start < count * element => Some(match collapsed {
                // Every byte of a collapsed item is listed at its heading row.
                true => *index,
                false if address == *start => *index,
                false => {
                    let item = (address - start) / element;
                    let within = (address - start) % element;

                    // Finds the deepest line that contains the byte. Lines are in byte order. The
                    // line of a record comes before its fields.
                    let mut line = lines.partition_point(|line| line.offset <= within);

                    while line > 0 && lines[line - 1].offset + lines[line - 1].size.max(1) <= within
                    {
                        line -= 1;
                    }
                    let line = line.saturating_sub(1) as u64;
                    let several = u64::from(*count > 1);
                    index + 1 + item * Span::per_element(*count, lines.len()) + several + line
                }
            }),
            Span::Padding {
                start,
                end,
                expanded,
                code,
                ..
            } if address < *end => Some(match (expanded, code) {
                (false, _) => *index,
                (true, Some(code)) => {
                    index + code.partition_point(|row| row.address() <= address) as u64 - 1
                }
                (true, None) => index + (address - start) / 16,
            }),
            Span::Single(Row::Unmapped { .. }) => None,
            Span::Single(row) if row.address() == address => Some(*index),
            Span::Single(row @ (Row::Instruction { .. } | Row::Data { .. }))
                if address - row.address() < row.byte_len() =>
            {
                Some(*index)
            }
            _ => None,
        }
    }

    /// Returns the heading row and byte range of the unclassified run that contains `address`.
    pub fn gap_at(&self, address: u64) -> Option<(u64, Range<u64>)> {
        let mut index = self
            .spans
            .partition_point(|(_, span)| span.address() <= address);

        while index > 0 {
            index -= 1;

            match &self.spans[index] {
                (row, Span::Single(Row::Gap { start, end })) => {
                    return (*start <= address && address < *end).then_some((*row, *start..*end));
                }
                (_, Span::Undefined { .. } | Span::Padding { code: None, .. }) => {}
                _ => return None,
            }
        }

        None
    }

    //
    // MARK: Folds
    //
    /// Returns the byte range of the padding run that contains `address` and whether the run is
    /// expanded.
    pub fn padding_at(&self, address: u64) -> Option<(Range<u64>, bool)> {
        let index = self
            .spans
            .partition_point(|(_, span)| span.address() <= address)
            .checked_sub(1)?;
        match &self.spans[index].1 {
            Span::Padding {
                start,
                end,
                expanded,
                ..
            } if address < *end => Some((*start..*end, *expanded)),
            _ => None,
        }
    }

    /// Returns the byte range and expansion state of the `kind` fold containing `address`.
    pub fn fold_at(&self, kind: FoldKind, address: u64) -> Option<(Range<u64>, bool)> {
        match kind {
            FoldKind::Item => self.item_at(address),
            FoldKind::Padding => self.padding_at(address),
        }
    }

    /// Expands or collapses the padding run that starts at `start`.
    ///
    /// Returns `true` if the state changed. The rows after the run move to match.
    pub fn set_padding_expanded(&mut self, start: u64, expand: bool) -> bool {
        let changed = self.reshape(start, |span| match span {
            Span::Padding { expanded, .. } if *expanded != expand => {
                *expanded = expand;
                true
            }
            _ => false,
        });
        if changed {
            record(&mut self.expanded_padding, start, expand);
        }
        changed
    }

    /// Returns the byte range and expansion state of the array or user-typed item at `address`.
    pub fn item_at(&self, address: u64) -> Option<(Range<u64>, bool)> {
        let index = self
            .spans
            .partition_point(|(_, span)| span.address() <= address)
            .checked_sub(1)?;

        match &self.spans[index].1 {
            Span::Array {
                collapsed,
                address: start,
                element,
                count,
                layout,
                ..
            } if address - start < count * element.size(*layout) => {
                Some((*start..start + count * element.size(*layout), !collapsed))
            }
            Span::Composite {
                collapsed,
                address: start,
                count,
                element,
                ..
            } if address - start < count * element => {
                Some((*start..start + count * element, !collapsed))
            }
            _ => None,
        }
    }

    /// Expands or collapses the array or user-typed item that starts at `start`.
    ///
    /// Returns `true` if the state changed. As in [`Listing::set_padding_expanded`], the rows after
    /// the item move.
    pub fn set_item_expanded(&mut self, start: u64, expand: bool) -> bool {
        let changed = self.reshape(start, |span| match span {
            Span::Array { collapsed, .. } | Span::Composite { collapsed, .. }
                if *collapsed == expand =>
            {
                *collapsed = !expand;
                true
            }
            _ => false,
        });
        if changed {
            record(&mut self.collapsed_items, start, !expand);
        }
        changed
    }

    /// Expands or collapses many folds at once.
    ///
    /// Each key is the kind and start address of a fold, and each value is `true` to expand it.
    /// Keys that are not the start of a fold are ignored. The row offsets are updated in one pass,
    /// not once per fold. Returns `true` if the listing changed.
    pub fn set_folds(&mut self, choices: &BTreeMap<(FoldKind, u64), bool>) -> bool {
        for (&(kind, start), &expand) in choices {
            if self
                .fold_at(kind, start)
                .is_none_or(|(range, _)| range.start != start)
            {
                continue;
            }
            match kind {
                FoldKind::Item => record(&mut self.collapsed_items, start, !expand),
                FoldKind::Padding => record(&mut self.expanded_padding, start, expand),
            }
        }
        self.apply_folds()
    }

    /// Carries over folds from `previous`, a listing for an earlier program snapshot.
    ///
    /// Folds whose padding run or item no longer starts at the same address are dropped. Returns
    /// `true` if the listing changed.
    pub fn keep_folds(&mut self, previous: &Listing) -> bool {
        self.expanded_padding = previous
            .expanded_padding
            .iter()
            .copied()
            .filter(|start| {
                self.padding_at(*start)
                    .is_some_and(|(range, _)| range.start == *start)
            })
            .collect();
        self.collapsed_items = previous
            .collapsed_items
            .iter()
            .copied()
            .filter(|start| {
                self.item_at(*start)
                    .is_some_and(|(range, _)| range.start == *start)
            })
            .collect();
        self.apply_folds()
    }

    /// Returns `true` if any padding run is expanded or any item is collapsed.
    pub fn has_changed_folds(&self) -> bool {
        !self.expanded_padding.is_empty() || !self.collapsed_items.is_empty()
    }

    // Sets every fold from the saved exceptions in one pass. Folding each span on its own would
    // move the rows after it once per fold.
    fn apply_folds(&mut self) -> bool {
        let padding = &self.expanded_padding;
        let items = &self.collapsed_items;
        let mut changed = false;
        let mut rows = 0;

        for (row, span) in &mut self.spans {
            match span {
                Span::Padding {
                    start, expanded, ..
                } => {
                    let desired = padding.contains(start);
                    changed |= *expanded != desired;
                    *expanded = desired;
                }
                Span::Array {
                    address, collapsed, ..
                }
                | Span::Composite {
                    address, collapsed, ..
                } => {
                    let desired = items.contains(address);
                    changed |= *collapsed != desired;
                    *collapsed = desired;
                }
                _ => {}
            }
            *row = rows;
            rows += span.rows();
        }
        self.rows = rows;
        if !self.base_starts.is_empty() {
            self.rebuild_base_index();
        }

        changed
    }

    // Applies `change` to the first span at `start` that accepts it, and then moves later spans
    // by that span's row-count change. Nothing else is rebuilt.
    fn reshape(&mut self, start: u64, mut change: impl FnMut(&mut Span) -> bool) -> bool {
        let first = self
            .spans
            .partition_point(|(_, span)| span.address() < start);
        let mut index = first;

        while index < self.spans.len() && self.spans[index].1.address() == start {
            let before = self.spans[index].1.rows();
            if change(&mut self.spans[index].1) {
                let after = self.spans[index].1.rows();

                for (row, _) in &mut self.spans[index + 1..] {
                    *row = *row + after - before;
                }
                self.rows = self.rows + after - before;
                if !self.base_starts.is_empty() {
                    self.rebuild_base_index();
                }
                return true;
            }
            index += 1;
        }

        false
    }

    //
    // MARK: Building
    //
    /// Updates instruction-run row counts from `pcode`, or restores 1-row assembly counts when
    /// `pcode` is `None`.
    ///
    /// Instructions not yet lifted remain assembly rows. Returns `true` if any span changed.
    pub fn set_pcode(&mut self, pcode: Option<&crate::pcode::Pcode>) -> bool {
        let mut changed = false;
        for (_, span) in &mut self.spans {
            let Span::Instructions(run) = span else {
                continue;
            };
            let instructions = &run.code[run.range.clone()];
            let Some(pcode) = pcode.filter(|p| !p.is_empty()) else {
                if run.pcode_offsets.is_some() || run.pcode_lifted.is_some() {
                    run.pcode_offsets = None;
                    run.pcode_lifted = None;
                    changed = true;
                }
                continue;
            };
            if !instructions.iter().any(|i| pcode.contains(i.address)) {
                if run.pcode_offsets.is_some() || run.pcode_lifted.is_some() {
                    run.pcode_offsets = None;
                    run.pcode_lifted = None;
                    changed = true;
                }
                continue;
            }
            let mut offsets = Vec::with_capacity(instructions.len() + 1);
            let mut lifted = Vec::with_capacity(instructions.len());
            let mut total = 0u64;
            offsets.push(0);
            for instr in instructions {
                if let Some(rows) = pcode.row_count(instr.address) {
                    lifted.push(true);
                    total += rows;
                } else {
                    lifted.push(false);
                    total += 1;
                }
                offsets.push(total);
            }
            if run.pcode_offsets.as_ref() != Some(&offsets)
                || run.pcode_lifted.as_ref() != Some(&lifted)
            {
                run.pcode_offsets = Some(offsets);
                run.pcode_lifted = Some(lifted);
                changed = true;
            }
        }
        if !changed {
            return false;
        }
        let mut row = 0u64;
        for (start, span) in &mut self.spans {
            *start = row;
            row += span.rows();
        }
        self.rows = row;
        self.rebuild_base_index();
        true
    }

    fn rebuild_base_index(&mut self) {
        let has_pcode = self.spans.iter().any(
            |(_, span)| matches!(span, Span::Instructions(run) if run.pcode_offsets.is_some()),
        );
        if !has_pcode {
            self.base_starts.clear();
            self.base_rows = 0;
            return;
        }
        self.base_starts.clear();
        self.base_starts.reserve(self.spans.len());
        let mut base = 0u64;
        for (_, span) in &self.spans {
            self.base_starts.push(base);
            base += span.base_rows();
        }
        self.base_rows = base;
    }

    fn push(&mut self, span: Span) {
        let count = span.rows();
        self.spans.push((self.rows, span));
        self.rows += count;
    }

    // Appends instruction `index` of `code`. If the instruction continues the run before it, that
    // run is extended. Every run shares the `code` list instead of copying its instructions.
    fn push_instruction(&mut self, code: &Instructions, index: usize) {
        if let Some((_, Span::Instructions(run))) = self.spans.last_mut()
            && run.range.end == index
        {
            run.range.end += 1;
        } else {
            self.spans.push((
                self.rows,
                Span::Instructions(InstructionRun {
                    code: code.clone(),
                    range: index..index + 1,
                    pcode_offsets: None,
                    pcode_lifted: None,
                }),
            ));
        }
        self.rows += 1;
    }

    fn push_object(
        &mut self,
        object: AnalysisObject,
        code: &Instructions,
        layout: DataLayout,
        types: &std::sync::Arc<kirin_core::types::TypeTable>,
    ) {
        match object {
            AnalysisObject::Instruction(index, _) => self.push_instruction(code, index),
            AnalysisObject::Data(data) => self.push(data_span(data, layout, types)),
        }
    }
}

/// Returns `true` if `address` has a label row in the listing.
///
/// Branch targets, loader labels, and user names have a label row unless a function starts at
/// `address`. Call [`Listing::set_label`] with the result after a user name changes so that
/// the listing matches the program.
pub fn has_label_row(program: &Program, address: u64) -> bool {
    let named = program.labels.contains_key(&address)
        || program.user_labels.contains(&address)
        || program.instructions.is_branch_target(address);
    named && program.functions.starting_at(address).is_none()
}

// Adds `start` to the fold exceptions if `exception` is true, and removes it otherwise.
fn record(exceptions: &mut BTreeSet<u64>, start: u64, exception: bool) {
    if exception {
        exceptions.insert(start);
    } else {
        exceptions.remove(&start);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kirin_core::data::{DataType, Scalar};
    use kirin_core::program::{
        DefinedData, Instruction, MemoryBlock, ReferenceKind, Region, sample,
    };
    use rows::{ElementRows, instruction_row, undefined_rows};

    #[test]
    fn unclassified_rows_align_to_sixteen_byte_lines() {
        let span = Span::Undefined {
            start: 0x1003,
            length: 0x30,
        };
        assert_eq!(span.rows(), 4);
        let rows: Vec<_> = (0..4)
            .map(|i| match span.row(i) {
                Row::Undefined { start, end } => (start, end),
                _ => unreachable!(),
            })
            .collect();
        assert_eq!(
            rows,
            [
                (0x1003, 0x1010),
                (0x1010, 0x1020),
                (0x1020, 0x1030),
                (0x1030, 0x1033)
            ]
        );
        let mut listing = Listing::empty();
        listing.push(span);
        assert_eq!(listing.row_for_address(0x1003), Some(0));
        assert_eq!(listing.row_for_address(0x100f), Some(0));
        assert_eq!(listing.row_for_address(0x1010), Some(1));
        assert_eq!(listing.row_for_address(0x1032), Some(3));
        assert_eq!(listing.row_for_address(0x1033), None);
        assert_eq!(undefined_rows(0x1000, 0x10), 1);
        assert_eq!(undefined_rows(0x100f, 2), 2);
        assert_eq!(undefined_rows(u64::MAX - 15, 16), 1);
    }

    #[test]
    fn long_unclassified_runs_get_a_heading_and_padding_collapses() {
        let mut program = sample();
        program.instructions.clear();
        std::sync::Arc::make_mut(&mut program.data).clear();
        program.functions.clear();
        let mut bytes = vec![0; 0x80];
        bytes[..0x13].fill(0xaa);
        program.memory = vec![MemoryBlock {
            start: 0x1000,
            length: 0x80,
            file_offset: 0,
            source: None,
            bytes: bytes.into(),
        }];
        let mut listing = Listing::new(&program).unwrap();
        let rows = listing.page(0..6);
        assert!(matches!(rows[0], Row::Region { start: 0x1000, .. }));
        assert!(matches!(
            rows[1],
            Row::Gap {
                start: 0x1000,
                end: 0x1080
            }
        ));
        assert!(matches!(rows[2], Row::Undefined { start: 0x1000, .. }));
        assert!(matches!(rows[3], Row::Undefined { start: 0x1010, .. }));
        assert!(matches!(
            rows[4],
            Row::Padding {
                start: 0x1020,
                end: 0x1080,
                fill: Fill::Byte(0)
            }
        ));

        // The heading is not a byte position. The padding run contains all of its bytes.
        assert_eq!(listing.row_for_address(0x1000), Some(2));
        assert_eq!(listing.row_for_address(0x107f), Some(4));
        assert_eq!(listing.region_heading(0x1000), Some(0));
        assert_eq!(listing.region_heading(0x1010), None);
        let total = listing.len();
        assert!(listing.set_padding_expanded(0x1020, true));
        assert!(!listing.set_padding_expanded(0x1020, true));
        assert_eq!(listing.len(), total + 5);
        assert_eq!(listing.row_for_address(0x1030), Some(5));
        assert!(matches!(
            listing.row(9).unwrap(),
            Row::Undefined {
                start: 0x1070,
                end: 0x1080
            }
        ));

        // Spans after the run moved by the same number of rows.
        assert_eq!(
            listing.row_for_address(0x2000).map(|row| row - 5),
            Listing::new(&program).unwrap().row_for_address(0x2000)
        );
        assert!(listing.set_padding_expanded(0x1020, false));
        assert_eq!(listing.len(), total);
        assert_eq!(listing.padding_at(0x1050), Some((0x1020..0x1080, false)));
        assert_eq!(listing.gap_at(0x1050), Some((1, 0x1000..0x1080)));
        assert_eq!(listing.gap_at(0x1000), Some((1, 0x1000..0x1080)));
        assert_eq!(listing.padding_at(0x101f), None);
    }

    #[test]
    fn filler_between_functions_collapses_and_expands_to_its_instructions() {
        let mut program = sample();
        let template = program.instructions[0].clone();

        for (address, mnemonic, length) in [
            (0x1013, "INT3", 1u8),
            (0x1014, "INT3", 1),
            (0x1015, "NOP", 3),
        ] {
            program.instructions.push(Instruction {
                address,
                bytes: vec![0xcc; length as usize].into(),
                mnemonic: mnemonic.into(),
                operands: "".into(),
                target: None,
                filler: true,
                ..template.clone()
            });
        }
        program.instructions.sort_by_key(|i| i.address);
        let mut listing = Listing::new(&program).unwrap();
        let row = listing.row_for_address(0x1016).unwrap();
        assert_eq!(
            listing.row(row).unwrap(),
            Row::Padding {
                start: 0x1013,
                end: 0x1018,
                fill: Fill::Code {
                    mnemonic: "int3/nop".into(),
                    count: 3
                }
            }
        );
        assert_eq!(listing.row_for_address(0x1013), Some(row));
        let total = listing.len();
        assert!(listing.set_padding_expanded(0x1013, true));
        assert_eq!(listing.len(), total + 2);
        assert_eq!(listing.row_for_address(0x1016), Some(row + 2));
        assert!(matches!(
            listing.row(row + 1).unwrap(),
            Row::Instruction {
                address: 0x1014,
                ..
            }
        ));

        // Filler inside a function is left as it is.
        program.functions[0].end = 0x1018;
        let listing = Listing::new(&program).unwrap();
        assert!(matches!(
            listing
                .row(listing.row_for_address(0x1014).unwrap())
                .unwrap(),
            Row::Instruction { .. }
        ));
    }

    #[test]
    fn batch_expansion_matches_individual_changes_and_restores_defaults() {
        let mut original = Listing::empty();
        let mut padding = std::collections::BTreeSet::new();
        let mut arrays = std::collections::BTreeSet::new();

        for index in 0..512u64 {
            let start = 0x1000 + index * 0x100;
            original.push(Span::Padding {
                start,
                end: start + 0x80,
                fill: Fill::Byte(0),
                expanded: false,
                code: None,
            });
            original.push(Span::Array {
                collapsed: false,
                address: start + 0x80,
                label: "array".into(),
                element: Scalar::Unsigned(1),
                count: 128,
                layout: sample().layout,
                bytes: vec![7; 128].into(),
                rows: ElementRows::new(&[7; 128], 1, 16),
                width: 4,
            });
            if index % 3 != 0 {
                padding.insert(start);
            }
            if index % 2 == 0 {
                arrays.insert(start + 0x80);
            }
        }
        original.push(Span::Undefined {
            start: 0x21000,
            length: 1 << 40,
        });
        let mut individual = original.clone();

        for start in &padding {
            assert!(individual.set_padding_expanded(*start, true));
        }

        for start in &arrays {
            assert!(individual.set_item_expanded(*start, false));
        }

        // Choices for addresses that start no fold have no effect.
        let choices = |expand_padding: bool| -> BTreeMap<(FoldKind, u64), bool> {
            padding
                .iter()
                .chain([&0x1001])
                .map(|start| ((FoldKind::Padding, *start), expand_padding))
                .chain(
                    arrays
                        .iter()
                        .chain([&u64::MAX])
                        .map(|start| ((FoldKind::Item, *start), !expand_padding)),
                )
                .collect()
        };
        let mut batch = original.clone();
        assert!(batch.set_folds(&choices(true)));
        assert!(!batch.set_folds(&choices(true)));
        assert_eq!(batch.len(), individual.len());
        assert_eq!(batch.expanded_padding, individual.expanded_padding);
        assert_eq!(batch.collapsed_items, individual.collapsed_items);

        for (row, span) in &individual.spans {
            assert_eq!(batch.row(*row), individual.row(*row));
            assert_eq!(
                batch.row_for_address(span.address()),
                individual.row_for_address(span.address())
            );
            let last = row + span.rows() - 1;
            assert_eq!(batch.row(last), individual.row(last));
        }
        assert!(batch.set_folds(&choices(false)));
        assert!(!batch.has_changed_folds());
        assert_eq!(batch.len(), original.len());

        for (row, _) in &original.spans {
            assert_eq!(batch.row(*row), original.row(*row));
        }
    }

    #[test]
    fn branch_targets_get_a_label_row_above_their_instruction() {
        let program = sample();
        let listing = Listing::new(&program).unwrap();
        let target = listing.row_for_address(0x1012).unwrap();
        assert!(matches!(
            listing.row(target).unwrap(),
            Row::Instruction {
                address: 0x1012,
                ..
            }
        ));
        assert_eq!(
            listing.row(target - 1),
            Some(Row::Label { address: 0x1012 })
        );

        // A function entry shows only its function heading.
        let entry = listing.row_for_address(0x1000).unwrap();
        assert!(matches!(listing.row(entry).unwrap(), Row::Function { .. }));
        assert!(
            !(0..listing.len())
                .any(|index| listing.row(index) == Some(Row::Label { address: 0x1000 }))
        );
    }

    #[test]
    fn naming_an_instruction_edits_the_listing_as_a_rebuild_would() {
        let mut program = sample();
        let mut listing = Listing::new(&program).unwrap();
        let addresses: Vec<u64> = program
            .instructions
            .iter()
            .map(|instruction| instruction.address)
            .collect();
        let rows = |listing: &Listing| listing.page(0..listing.len());

        for &address in &addresses {
            for named in [true, false] {
                if named {
                    program.user_labels.insert(address);
                } else {
                    program.user_labels.remove(&address);
                }
                listing.set_label(address, has_label_row(&program, address));
                assert_eq!(
                    rows(&listing),
                    rows(&Listing::new(&program).unwrap()),
                    "{address:#x}"
                );
                for &other in &addresses {
                    assert_eq!(
                        listing.row_for_address(other),
                        Listing::new(&program).unwrap().row_for_address(other)
                    );
                }
            }
        }
    }

    #[test]
    fn arrays_collapse_to_one_row_and_expand_back() {
        let mut program = sample();
        std::sync::Arc::make_mut(&mut program.data).push(DefinedData {
            address: 0x1020,
            bytes: (0..32).collect(),
            label: "table".into(),
            display: String::new(),
            kind: DataType::Array {
                element: Scalar::Unsigned(1),
                count: 32,
            },
        });
        let mut listing = Listing::new(&program).unwrap();
        let heading = listing.row_for_address(0x1020).unwrap();
        assert!(matches!(
            listing.row(heading).unwrap(),
            Row::Item { kind: ItemKind::Array, length: 32, ref title, collapsed: false, .. }
                if title == "u8[32]"
        ));
        assert_eq!(listing.row_for_address(0x1021), Some(heading + 1));
        assert_eq!(listing.row_for_address(0x1030), Some(heading + 2));
        assert!(matches!(
            listing.row(heading + 2).unwrap(),
            Row::Elements { first: 16, count: 16, ref values, repeated: false, .. }
                if values[0] == "0x10" && values.len() == 16
        ));
        assert_eq!(listing.item_at(0x1031), Some((0x1020..0x1040, true)));
        let total = listing.len();
        assert!(listing.set_item_expanded(0x1020, false));
        assert!(!listing.set_item_expanded(0x1020, false));
        assert_eq!(listing.len(), total - 2);
        assert_eq!(listing.row_for_address(0x1030), Some(heading));
        assert!(matches!(
            listing.row(heading).unwrap(),
            Row::Item {
                length: 32,
                collapsed: true,
                ..
            }
        ));
        assert!(listing.set_item_expanded(0x1020, true));
        assert_eq!(listing.len(), total);
    }

    #[test]
    fn arrays_show_lines_of_one_repeated_value_as_one_row() {
        let mut program = sample();
        let mut bytes: Vec<u8> = (0..16).collect();
        bytes.extend([0; 32]);
        bytes.extend([9; 8]);
        std::sync::Arc::make_mut(&mut program.data).push(DefinedData {
            address: 0x1048,
            bytes,
            label: "table".into(),
            display: String::new(),
            kind: DataType::Array {
                element: Scalar::Unsigned(1),
                count: 56,
            },
        });
        let listing = Listing::new(&program).unwrap();
        let heading = listing.row_for_address(0x1048).unwrap();
        let rows: Vec<_> = (heading + 1..heading + 4)
            .map(|index| match listing.row(index).unwrap() {
                Row::Elements {
                    first,
                    count,
                    values,
                    repeated,
                    ..
                } => format!(
                    "{first}+{count}{}:{}",
                    if repeated { "×" } else { "" },
                    values[0]
                ),
                other => panic!("{other:?}"),
            })
            .collect();

        // A single uniform line remains a line of its own.
        assert_eq!(rows, ["0+16:0x00", "16+32×:0x00", "48+8:0x09"]);
        assert_eq!(listing.row_for_address(0x1048 + 40), Some(heading + 2));
        assert_eq!(listing.row_for_address(0x1048 + 49), Some(heading + 3));
        assert!(!matches!(
            listing.row(heading + 4),
            Some(Row::Elements { .. })
        ));
    }

    #[test]
    fn runs_off_line_boundaries_fold_and_cut_their_neighbouring_lines_short() {
        // 5 distinct bytes, 40 zeros, then 20 distinct bytes, shown 16 to a line.
        let mut bytes: Vec<u8> = (1..=5).collect();
        bytes.extend([0; 40]);
        bytes.extend(100..120);
        let rows = ElementRows::new(&bytes, 1, 16);
        let shown: Vec<_> = (0..rows.len()).map(|row| rows.elements(row)).collect();

        assert_eq!(
            shown,
            [
                (0, 5, false),
                (5, 40, true),
                (45, 3, false),
                (48, 16, false),
                (64, 1, false)
            ]
        );
        for (row, (first, count, _)) in shown.into_iter().enumerate() {
            assert_eq!(rows.row(first), row as u64);
            assert_eq!(rows.row(first + count - 1), row as u64);
        }
    }

    #[test]
    fn composite_items_list_their_fields_map_addresses_and_collapse() {
        use kirin_core::types::{Field, TypeDef, TypeExpr, TypeId, TypeKind, TypeTable};
        let mut program = sample();

        // "Hello, Kirin!\0" as two 7-byte { u8 tag; char text[6]; } records.
        let mut types = TypeTable::default();
        types.insert(
            TypeId(1),
            TypeDef {
                name: "Pair".into(),
                kind: TypeKind::Struct {
                    size: 7,
                    fields: vec![
                        Field {
                            offset: 0,
                            name: "tag".into(),
                            ty: TypeExpr::Scalar(Scalar::Unsigned(1)),
                            comment: String::new(),
                            bits: None,
                        },
                        Field {
                            offset: 1,
                            name: "text".into(),
                            ty: TypeExpr::Array(Box::new(TypeExpr::Char), 6),
                            comment: String::new(),
                            bits: None,
                        },
                    ],
                },
                comment: String::new(),
                provenance: Default::default(),
            },
        );
        program.types = std::sync::Arc::new(types);
        let greeting = std::sync::Arc::make_mut(&mut program.data)
            .iter_mut()
            .find(|d| d.label == "greeting")
            .unwrap();
        greeting.kind = DataType::Typed {
            id: TypeId(1),
            count: 2,
        };
        let plain = Listing::new(&sample()).unwrap().len();
        let mut listing = Listing::new(&program).unwrap();

        // The heading comes first, followed by each element row and its field rows.
        assert_eq!(listing.len(), plain + 6);
        let heading = listing.row_for_address(0x2000).unwrap();
        assert!(matches!(
            listing.row(heading).unwrap(),
            Row::Item { kind: ItemKind::Array, ref title, length: 14, .. }
                if title == "struct Pair[2]"
        ));
        let rows: Vec<_> = (heading + 1..heading + 7)
            .map(|index| match listing.row(index).unwrap() {
                Row::Field { path, value, .. } => format!("{path}={value}"),
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(
            rows,
            [
                "[0]={ 0x48, \"ello, \" }",
                "[0].tag=0x48",
                "[0].text=\"ello, \"",
                "[1]={ 0x4b, \"irin!\" }",
                "[1].tag=0x4b",
                "[1].text=\"irin!\""
            ]
        );
        assert_eq!(listing.row_for_address(0x2003), Some(heading + 3));
        assert_eq!(listing.row_for_address(0x2007), Some(heading + 5));
        assert_eq!(listing.item_at(0x2008), Some((0x2000..0x200e, true)));
        assert!(listing.set_item_expanded(0x2000, false));
        assert_eq!(listing.len(), plain);
        assert_eq!(listing.row_for_address(0x2009), Some(heading));
        assert!(matches!(
            listing.row(heading).unwrap(),
            Row::Item {
                collapsed: true,
                ..
            }
        ));
    }

    #[test]
    fn large_typed_tables_list_without_materializing_rows() {
        use kirin_core::types::{Field, TypeDef, TypeExpr, TypeId, TypeKind, TypeTable};
        let entry = TypeDef {
            name: "Entry".into(),
            kind: TypeKind::Struct {
                size: 0x10,
                fields: vec![
                    Field {
                        offset: 0,
                        name: "id".into(),
                        ty: TypeExpr::Scalar(Scalar::Unsigned(4)),
                        comment: String::new(),
                        bits: None,
                    },
                    Field {
                        offset: 4,
                        name: "flags".into(),
                        ty: TypeExpr::Scalar(Scalar::Unsigned(2)),
                        comment: String::new(),
                        bits: None,
                    },
                    Field {
                        offset: 8,
                        name: "handler".into(),
                        ty: TypeExpr::Pointer(Box::new(TypeExpr::Void)),
                        comment: "called on match".into(),
                        bits: None,
                    },
                ],
            },
            comment: String::new(),
            provenance: Default::default(),
        };
        let table = |count: u32| {
            let mut program = sample();
            let mut types = TypeTable::default();
            types.insert(TypeId(1), entry.clone());
            program.types = std::sync::Arc::new(types);
            let length = 0x10 * count as usize;
            let bytes: Vec<u8> = (0..count)
                .flat_map(|i| {
                    let mut record = [0u8; 0x10];
                    record[..4].copy_from_slice(&i.to_le_bytes());
                    record[4..6].copy_from_slice(&((i % 7) as u16).to_le_bytes());
                    record[8..].copy_from_slice(&(0x1000u64 + u64::from(i)).to_le_bytes());
                    record
                })
                .collect();
            program.memory.push(MemoryBlock {
                start: 0x100000,
                length: length as u64,
                file_offset: 0,
                source: None,
                bytes: bytes.clone().into(),
            });
            program.regions.push(Region {
                start: 0x100000,
                length: length as u64,
                ..program.regions[0].clone()
            });
            std::sync::Arc::make_mut(&mut program.data).push(DefinedData {
                address: 0x100000,
                bytes,
                label: "entries".into(),
                display: String::new(),
                kind: DataType::Typed {
                    id: TypeId(1),
                    count,
                },
            });
            program
        };
        let program = table(12);
        let listing = Listing::new(&program).unwrap();
        let heading = listing.row_for_address(0x100000).unwrap();

        // The element row comes first, and then ID, flags, an undefined gap, and handler.
        let fields: Vec<_> = (heading + 1..heading + 6)
            .map(|index| match listing.row(index).unwrap() {
                Row::Field {
                    path,
                    value,
                    comment,
                    ..
                } => format!("{path}={value}{comment}"),
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(fields[0], "[0]={ 0x0, 0x0, 0x1000 }");
        assert_eq!(fields[1], "[0].id=0x0");
        assert_eq!(fields[2], "[0].flags=0x0");
        assert!(
            fields[4].starts_with("[0].handler=0x1000called on match"),
            "{fields:?}"
        );
        let last = listing.row_for_address(0x100000 + 11 * 0x10 + 4).unwrap();
        assert!(matches!(
            listing.row(last).unwrap(),
            Row::Field { ref path, ref value, .. } if path == "[11].flags" && value == "0x4"
        ));

        let program = table(100_000);
        let started = std::time::Instant::now();
        let listing = Listing::new(&program).unwrap();
        let heading = listing.row_for_address(0x100000).unwrap();
        let middle = listing
            .row_for_address(0x100000 + 54_321 * 0x10 + 8)
            .unwrap();
        assert!(matches!(
            listing.row(middle).unwrap(),
            Row::Field { ref path, .. } if path == "[54321].handler"
        ));
        assert!(listing.len() > heading + 100_000 * 5);
        assert!(
            started.elapsed() < std::time::Duration::from_secs(1),
            "{:?}",
            started.elapsed()
        );
    }

    #[test]
    fn instruction_runs_preserve_navigation_and_share_the_instruction_list() {
        let mut instructions = Vec::new();
        let mut address = 0x1000;
        for index in 0..20_000 {
            let length = 1 + index % 15;
            instructions.push(Instruction {
                address,
                bytes: vec![0x90; length as usize].as_slice().into(),
                mnemonic: "mov".into(),
                operands: "rax, rbx".into(),
                target: (index % 31 == 0).then_some(0x1000),
                reference_kind: ReferenceKind::Unknown,
                memory_references: Default::default(),
                filler: false,
                operand_pieces: Default::default(),
            });
            address += length;
        }
        let code = Instructions::from(instructions);
        let mut listing = Listing::empty();
        let mut expected = Vec::new();
        let mut entries = Vec::new();

        for (index, instruction) in code.iter().enumerate() {
            if index % 7001 == 0 {
                let heading = Row::Function {
                    address: instruction.address,
                    name: format!("function_{index}"),
                };
                entries.push((instruction.address, expected.len() as u64));
                listing.push(Span::Single(heading.clone()));
                expected.push(heading);
            }
            let row_index = expected.len() as u64;
            listing.push_instruction(&code, index);
            expected.push(instruction_row(instruction));

            for byte in instruction.address..instruction.address + instruction.bytes.len() as u64 {
                let wanted = entries
                    .iter()
                    .find(|(entry, _)| *entry == byte)
                    .map_or(row_index, |(_, row)| *row);
                assert_eq!(listing.row_for_address(byte), Some(wanted));
            }
        }
        assert_eq!(listing.len(), expected.len() as u64);

        for (index, expected) in expected.iter().enumerate() {
            assert_eq!(
                format!("{:?}", listing.row(index as u64).unwrap()),
                format!("{expected:?}")
            );
        }
        assert_eq!(listing.row_for_address(address), None);
        assert!(listing.spans.iter().all(|(_, span)| match span {
            Span::Instructions(run) => run.code.as_ptr() == code.as_ptr(),
            _ => true,
        }));
        assert!(listing.spans.len() < 20);
    }

    #[test]
    fn interior_bytes_resolve_to_their_listing_object() {
        let listing = Listing::new(&sample()).unwrap();
        assert_eq!(
            listing.row_for_address(0x100d),
            listing.row_for_address(0x1009)
        );
        assert_eq!(
            listing.row_for_address(0x2005),
            listing.row_for_address(0x2000)
        );
        assert_ne!(
            listing.row_for_address(0x100e),
            listing.row_for_address(0x1009)
        );
        assert_eq!(listing.row_for_address(0x1800), None);
    }

    #[test]
    fn listing_crosses_functions_data_and_unmapped_space() {
        let program = sample();
        let listing = Listing::new(&program).unwrap();
        let rows = listing.page(0..listing.len());
        assert!(
            rows.iter()
                .any(|r| matches!(r, Row::Function { name, .. } if name == "helper"))
        );
        assert!(rows.iter().any(|r| matches!(
            r,
            Row::Unmapped {
                start: 0x1080,
                end: 0x2000
            }
        )));
        assert!(rows.iter().any(|r| matches!(
            r,
            Row::Data {
                address: 0x2000,
                ..
            }
        )));
        assert!(program.function_at(0x2000).is_none());
        assert!(listing.row_for_address(0x1800).is_none());
    }

    #[test]
    fn listing_and_snapshots_share_instruction_text_without_aliasing_edits() {
        use std::sync::Arc;
        let program = sample();
        let listing = Listing::new(&program).unwrap();
        let mut replacement = program.clone();
        let original = &program.instructions[1];
        assert!(Arc::ptr_eq(
            &original.operands,
            &replacement.instructions[1].operands
        ));
        let row = listing
            .row(listing.row_for_address(original.address).unwrap())
            .unwrap();
        let Row::Instruction {
            mnemonic, operands, ..
        } = row
        else {
            panic!("Expected instruction");
        };
        assert!(Arc::ptr_eq(&mnemonic, &original.mnemonic));
        assert!(Arc::ptr_eq(&operands, &original.operands));
        replacement.instructions[1].operands = "replacement".into();
        assert_eq!(&*operands, &*original.operands);
        assert_ne!(replacement.instructions[1].operands, original.operands);
    }

    #[test]
    fn address_lookup_preserves_headings_interiors_and_region_boundaries() {
        let program = sample();
        let listing = Listing::new(&program).unwrap();
        assert!(matches!(
            listing.row(listing.row_for_address(0x1040).unwrap()),
            Some(Row::Function { .. })
        ));
        assert!(matches!(
            listing.row(listing.row_for_address(0x1041).unwrap()),
            Some(Row::Instruction {
                address: 0x1040,
                ..
            })
        ));
        assert!(matches!(
            listing.row(listing.row_for_address(0x2001).unwrap()),
            Some(Row::Data {
                address: 0x2000,
                ..
            })
        ));

        for address in [0, 0xfff, 0x1080, 0x1fff, 0x2040, u64::MAX] {
            assert_eq!(listing.row_for_address(address), None, "{address:x}");
        }

        // Every byte in the small fixture is checked against the visible row contract.
        let rows = listing.page(0..listing.len());

        for address in 0xfff..0x2041 {
            let expected = rows
                .iter()
                .position(|row| match row {
                    Row::Unmapped { .. } => false,
                    Row::Function { address: entry, .. } => address == *entry,
                    _ => address >= row.address() && address - row.address() < row.byte_len(),
                })
                .map(|index| index as u64);
            assert_eq!(listing.row_for_address(address), expected, "{address:x}");
        }
    }

    #[test]
    fn named_block_splits_preserve_crossing_instructions_and_backing() {
        let mut program = sample();
        let text = program.regions.remove(0);

        for (start, end) in [(0x1000, 0x1002), (0x1002, 0x1003), (0x1003, 0x1080)] {
            program.regions.push(Region {
                name: format!("part_{start:x}"),
                start,
                length: end - start,
                ..text.clone()
            });
        }

        // Region names alone do not split the backing allocation.
        program.memory.push(MemoryBlock {
            start: 0x1000,
            length: 0x80,
            file_offset: 0,
            source: None,
            bytes: vec![0x90; 0x80].into(),
        });

        // The listing accepts regions in any order and resolves them by address.
        let listing = Listing::new(&program).unwrap();

        for address in 0x1001..0x1004 {
            let row = listing
                .row(listing.row_for_address(address).unwrap())
                .unwrap();
            assert!(matches!(
                row,
                Row::Instruction {
                    address: 0x1001,
                    length: 3,
                    ..
                }
            ));
        }
        assert_eq!(
            listing
                .page(0..listing.len())
                .iter()
                .filter(|row| matches!(row, Row::Instruction { .. }))
                .count(),
            program.instructions.len()
        );
        let mut overlap = program.clone();
        overlap.instructions[2].address = 0x1002;
        assert!(Listing::new(&overlap).is_err());

        // A hole in the mapped coverage is invalid for an instruction and for the backing block.
        program.regions.retain(|region| region.start != 0x1002);
        assert!(Listing::new(&program).is_err());
        program.memory.clear();
        assert!(Listing::new(&program).is_err());
    }

    #[test]
    fn huge_undecoded_region_is_indexed_without_per_row_allocation() {
        let mut program = sample();
        program.instructions.clear();
        std::sync::Arc::make_mut(&mut program.data).clear();
        program.functions.clear();
        program.regions = vec![Region {
            name: "large".into(),
            start: 0x1000,
            length: 1 << 40,
            readable: true,
            writable: false,
            executable: false,
        }];
        let listing = Listing::new(&program).unwrap();

        // The region heading comes first, then the gap heading, and then the lines of the gap.
        assert_eq!(listing.spans.len(), 3);
        assert_eq!(listing.len(), (1 << 36) + 2);
        let index = listing.row_for_address(0x1000 + (1 << 39)).unwrap();
        assert_eq!(listing.row(index).unwrap().address(), 0x1000 + (1 << 39));

        // The zero bytes after the 16 backed bytes form one padding run.
        program.memory = vec![MemoryBlock {
            start: 0x1000,
            length: 1 << 40,
            file_offset: 0,
            source: None,
            bytes: vec![1; 16].into(),
        }];
        let mut listing = Listing::new(&program).unwrap();
        assert_eq!(listing.len(), 4);
        assert_eq!(listing.row_for_address(0x1000 + (1 << 39)), Some(3));
        assert!(listing.set_padding_expanded(0x1010, true));
        assert_eq!(listing.len(), 2 + (1 << 36));
    }

    #[test]
    fn unmapped_objects_are_not_listed() {
        let mut program = sample();
        let unmapped = program
            .regions
            .iter()
            .map(|region| region.end().unwrap())
            .max()
            .unwrap()
            + 0x100;
        let mut stray = program.instructions[0].clone();
        stray.address = unmapped;
        program.instructions.push(stray);
        let listing = Listing::new(&program).unwrap();
        assert!(
            (0..listing.len())
                .all(|row| listing.row(row).map(|row| row.address()) != Some(unmapped))
        );
    }
}
