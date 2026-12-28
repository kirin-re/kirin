//! Text of a listing row, built from the program.
//!
//! This code uses no interface types, so rows can be built and tested without a view.

use std::ops::Range;
use std::sync::Arc;

use kirin_app::assembly::{self, Kind, Line};
use kirin_app::knowledge::Knowledge;
use kirin_app::pcode::Pcode;
use kirin_app::program_view::linear::text;
use kirin_app::program_view::linear::{Fold, Listing, Row};
use kirin_app::references::Index as References;
use kirin_core::program::Program;

//
// MARK: Row data
//

/// Number of bytes previewed in a code or data row's byte column.
pub const BYTE_PREVIEW: u64 = 6;
/// Width of the byte column in CSS pixels at 100 % zoom.
pub const BYTE_PREVIEW_WIDTH: f32 = 140.0;

/// Inputs used to build listing rows.
///
/// The listing creates a new `Source` when any of these inputs change, which rebuilds the rows.
pub struct Source {
    pub program: Arc<Program>,
    pub listing: Arc<Listing>,
    pub references: Arc<References>,
    pub knowledge: Option<Arc<Knowledge>>,
    /// If true, rows show their comments.
    pub comments: bool,
    /// Lifted raw P-code for the image when `Representation::Pcode` is active.
    pub pcode: Option<Arc<Pcode>>,
}

/// Run of row text with one syntax kind and at most one link.
#[derive(Clone, Debug, PartialEq)]
pub struct Span {
    pub text: String,
    pub kind: Option<Kind>,
    /// Target address navigated to when following this span, or `None` if not a reference.
    pub link: Option<u64>,
    /// If true, the span is the stub or slot of an import.
    pub import: bool,
}

/// Kind of a listing row, which sets how it looks and what a press on it does.
#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    Function,
    /// Heading of an array or a user-typed item. Its elements or fields follow unless it is
    /// collapsed.
    Item {
        collapsed: bool,
    },
    /// Heading of the instruction at its address, which is a branch target or has a loader label.
    ///
    /// `automatic` is true for a generated `loc_` name, which neither the user nor the loader gave.
    Label {
        automatic: bool,
    },
    Instruction,
    Data,
    Field {
        path: Option<String>,
    },
    /// Line of elements of a scalar array.
    Elements,
    /// Unclassified bytes `start..end` within one 16-byte line.
    Raw {
        start: u64,
        end: u64,
    },
    /// Filler, shown as one row until it is expanded.
    Padding {
        start: u64,
        end: u64,
    },
    /// Heading of a long unclassified run, which has no bytes.
    Gap {
        start: u64,
        end: u64,
    },
    /// Heading of a memory region, which has no bytes.
    Region {
        start: u64,
        end: u64,
    },
    Unmapped,
    /// Space below the last row.
    Blank,
}

/// Precomputed data used to draw one listing row.
#[derive(Clone, Debug)]
pub struct RowData {
    pub index: u64,
    pub address: u64,
    pub byte_count: u64,
    pub shape: Shape,
    /// Byte-column text: a hex preview of the row's bytes, a heading tag (e.g. `FUNCTION` or
    /// `ARRAY`), or a run summary.
    pub bytes: String,
    /// Label at this address from the loader or the user. Only the first row at an address draws
    /// it.
    pub label: Option<Line>,
    /// Syntax-coloured text of the row.
    pub body: Option<Line>,
    /// If true, the address column is left blank (used for continuation P-code rows).
    pub hide_address: bool,
    /// Linked ranges in the body, each paired with its target address.
    pub links: Vec<(Range<usize>, u64)>,
    /// Body ranges for an import stub or slot.
    pub imported: Vec<Range<usize>>,
    /// Details that a heading shows.
    ///
    /// For a function, these are its size, whether it does not return, its linkage, and its library
    /// match. `ListingRow` puts the prototype in front once it is known. For an item, they are its
    /// type and size. For a label, they are the addresses that reach it.
    pub facts: Option<String>,
    /// Number of references to the row, shown on its Xrefs button. Zero hides the button.
    pub xrefs: usize,
    pub comment: Option<String>,
    /// Fold that the row opens and closes, shown as a chevron before the address.
    pub fold: Option<Fold>,
    /// Bytes that a press on the row selects as a whole. It is set for items, fields, element
    /// lines, padding, gaps, and regions.
    pub click_range: Option<Range<u64>>,
    /// Closing marker set on the last row of a function, item, or headed run. That row then draws a
    /// closing border.
    ///
    /// The value is `Some(true)` if the row is inside a function, and `Some(false)` otherwise.
    pub closes: Option<bool>,
    /// If true, a press on the row can select it.
    pub selectable: bool,
    /// If true, the row is drawn muted. Unclassified and unmapped bytes, gaps, padding, and field
    /// bytes that no field covers are muted.
    pub muted: bool,
    /// If true, the row is a filler instruction (such as a `nop`) whose body text is drawn at
    /// lower opacity.
    pub filler: bool,
}

impl RowData {
    /// Returns the range of a padding, gap, or region row, whose text is in the byte column.
    pub fn span(&self) -> Option<Range<u64>> {
        match self.shape {
            Shape::Padding { start, end }
            | Shape::Gap { start, end }
            | Shape::Region { start, end } => Some(start..end),
            _ => None,
        }
    }

    /// Returns `true` if the row heads a function or an item.
    pub fn heading(&self) -> bool {
        matches!(self.shape, Shape::Function | Shape::Item { .. })
    }

    pub fn raw(&self) -> bool {
        matches!(self.shape, Shape::Raw { .. })
    }

    /// Returns `true` if the row heads a gap or region, which has no bytes.
    pub fn gap(&self) -> bool {
        matches!(self.shape, Shape::Gap { .. } | Shape::Region { .. })
    }

    /// Returns `true` if the row draws its text in the byte column.
    ///
    /// Raw bytes, padding, gaps, and regions do.
    pub fn wide_bytes(&self) -> bool {
        self.raw() || self.span().is_some()
    }

    /// Returns `true` if the row draws the selection fill for `selection`.
    ///
    /// Padding counts as selected if any of its bytes is selected.
    ///
    /// An expanded item is not drawn selected, because its first element is. Functions and labels
    /// are not drawn selected either, because the instruction at their address is drawn selected
    /// instead. Rows of raw bytes mark their selected cells themselves.
    pub fn selected(&self, selection: &kirin_core::Selection) -> bool {
        let shown = match self.shape {
            Shape::Item { collapsed } => collapsed,
            Shape::Function | Shape::Label { .. } | Shape::Raw { .. } | Shape::Blank => false,
            _ => self.selectable,
        };
        if !shown {
            return false;
        }
        if let Shape::Padding { start, end } = self.shape {
            return match selection.byte_ranges() {
                Some(ranges) => ranges.iter().any(|r| r.start < end && start < r.end),
                None => (start..end).contains(&selection.location().virtual_address),
            };
        }
        selection.contains(self.address)
    }
}

//
// MARK: Row text
//

/// Splits `line` into spans wherever a token or a link starts or ends.
fn spans(line: &Line, links: &[(Range<usize>, u64)], imported: &[Range<usize>]) -> Vec<Span> {
    let mut cuts: Vec<usize> = vec![0, line.text.len()];
    for (range, _) in &line.tokens {
        cuts.extend([range.start, range.end]);
    }
    for (range, _) in links {
        cuts.extend([range.start, range.end]);
    }
    cuts.retain(|cut| *cut <= line.text.len() && line.text.is_char_boundary(*cut));
    cuts.sort_unstable();
    cuts.dedup();
    cuts.windows(2)
        .filter(|pair| pair[0] < pair[1])
        .map(|pair| {
            let (start, end) = (pair[0], pair[1]);
            let inside = |range: &Range<usize>| range.start <= start && end <= range.end;
            Span {
                text: line.text[start..end].to_owned(),
                kind: line
                    .tokens
                    .iter()
                    .find(|(range, _)| inside(range))
                    .map(|(_, kind)| *kind),
                link: links
                    .iter()
                    .find(|(range, _)| inside(range))
                    .map(|(_, target)| *target),
                import: imported.iter().any(inside),
            }
        })
        .collect()
}

/// Returns `line` as spans without links.
pub fn line_spans(line: &Line) -> Vec<Span> {
    spans(line, &[], &[])
}

/// Returns `text` as a line with no syntax colouring.
pub fn plain(text: String) -> Line {
    Line {
        text,
        tokens: Vec::new(),
    }
}

/// Body of a row: its line, its links, and its import ranges.
type Body = (Line, Vec<(Range<usize>, u64)>, Vec<Range<usize>>);

/// Returns the label that row `index` draws, or `None` if no label is drawn.
///
/// A label is drawn once per address.
///
/// A raw byte row skips the label when a region or gap heading is just above it. A label on a byte
/// row would be placed beyond the text column, often out of sight.
fn inline_label(source: &Source, row: &Row, index: u64, labelled: bool) -> Option<String> {
    let address = row.address();
    let label = kirin_app::symbols::label(&source.program, source.knowledge.as_deref(), address)
        .filter(|_| labelled)?;
    let at = |index: u64| {
        source
            .listing
            .row(index)
            .filter(|row| row.address() == address)
    };
    let once = match row {
        Row::Region { .. } | Row::Gap { .. } => {
            matches!(at(index + 1), Some(Row::Undefined { .. }))
        }
        Row::Undefined { .. } => {
            index == 0 || !matches!(at(index - 1), Some(Row::Region { .. } | Row::Gap { .. }))
        }
        _ => true,
    };
    once.then(|| label.to_owned())
}

/// Returns the heading facts for the function starting at `address`.
///
/// Includes the size, non-returning status, linkage, and library match. Returns `None` if no
/// function starts at `address`.
///
/// `ListingRow` puts the prototype in front of these facts once it is known.
fn function_facts(source: &Source, address: u64) -> Option<String> {
    let program = &source.program;
    let function = program.functions.starting_at(address)?;
    let mut facts = vec![kirin_app::text::byte_size(
        function.end.saturating_sub(function.start),
    )];
    if function.noreturn {
        facts.push(tr!("listing-does-not-return"));
    }
    if let Some(link) = kirin_app::linkage::at(program, address) {
        facts.push(link.describe());
    }
    if let Some(matched) = program.library_functions.get(&function.start) {
        facts.push(kirin_app::analysis::messages::library_match_text(matched));
    }
    Some(facts.join(" · "))
}

/// Returns `true` if `row` at `index` is the last row of a function, item, or headed run.
///
/// Heading rows never close a section. A row above a heading does not either, because the top
/// border of the heading already separates them. Otherwise, the row closes its section when the
/// next row starts at or past the end of the section, or when there is no next row.
fn closes_section(source: &Source, row: &Row, index: u64) -> bool {
    let starts = |row: &Row| {
        matches!(
            row,
            Row::Function { .. } | Row::Item { .. } | Row::Gap { .. } | Row::Region { .. }
        )
    };
    let next = source.listing.row(index + 1);
    !starts(row)
        && !next.as_ref().is_some_and(starts)
        && kirin_app::program_view::linear::sticky::section(
            &source.program,
            &source.listing,
            row.address(),
        )
        .is_some_and(|(_, end)| next.as_ref().is_none_or(|next| next.address() >= end))
}

/// Returns the syntax-coloured text of a row with its links.
fn body(source: &Source, row: &Row) -> Option<Body> {
    let program = &source.program;
    let knowledge = source.knowledge.as_deref();
    let address = row.address();
    let name = kirin_app::symbols::name(program, knowledge, address);
    let unlinked = |line: Line| Some((line, Vec::new(), Vec::new()));
    let (line, data_target) = match row {
        Row::Pcode {
            address, op_index, ..
        } => {
            if let Some(pcode_line) = source
                .pcode
                .as_deref()
                .and_then(|map| map.format_op(program, knowledge, *address, *op_index))
            {
                return Some((pcode_line.line, pcode_line.links, Vec::new()));
            }
            return unlinked(plain("(p-code)".to_owned()));
        }
        Row::Instruction {
            mnemonic,
            operands,
            target,
            ..
        } => {
            if let Ok(index) = program
                .instructions
                .binary_search_by_key(&address, |instruction| instruction.address)
            {
                let rendered = kirin_app::symbols::render_instruction(
                    program,
                    knowledge,
                    &program.instructions[index],
                    true,
                );
                let links: Vec<_> = rendered
                    .links
                    .into_iter()
                    .map(|(range, target, _)| (range, target))
                    .collect();
                let imported: Vec<_> = links
                    .iter()
                    .filter(|(_, target)| {
                        matches!(
                            kirin_app::linkage::at(program, *target),
                            Some(kirin_app::linkage::Link::Import(_))
                        )
                    })
                    .map(|(range, _)| range.clone())
                    .collect();
                return Some((rendered.line, links, imported));
            }
            let displayed =
                kirin_app::symbols::operands(program, knowledge, address, operands, *target);
            (assembly::instruction(mnemonic, &displayed, true), None)
        }
        Row::Function { name: original, .. }
        | Row::Item {
            label: original, ..
        } => {
            return unlinked(assembly::label(name.unwrap_or(original)));
        }
        Row::Label { address } => {
            let (name, _) = text::label_name(program, knowledge, *address);
            return unlinked(assembly::label(&name));
        }
        Row::Data {
            label,
            display,
            target,
            ..
        } => (
            assembly::data(
                name.unwrap_or(label),
                &text::data_text(program, knowledge, display, *target),
            ),
            *target,
        ),
        Row::Field { target, .. } => (text::field_line(program, knowledge, row), *target),
        Row::Elements { target, .. } => (text::elements_line(program, knowledge, row), *target),
        _ => return None,
    };
    let links = match data_target {
        Some(target) => kirin_app::symbols::data_reference_ranges(program, &line, target),
        None => program
            .instructions
            .binary_search_by_key(&address, |instruction| instruction.address)
            .ok()
            .map(|index| {
                kirin_app::symbols::reference_ranges(
                    program,
                    knowledge,
                    &program.instructions[index],
                    &line,
                )
            })
            .unwrap_or_default(),
    };
    // Color operands that reference an import stub or slot like Inventory imports.
    let imported: Vec<_> = links
        .iter()
        .filter(|(_, target)| {
            matches!(
                kirin_app::linkage::at(program, *target),
                Some(kirin_app::linkage::Link::Import(_))
            )
        })
        .map(|(range, _)| range.clone())
        .collect();
    Some((line, links, imported))
}

//
// MARK: Building rows
//

/// Returns row `index` of the listing, or a blank row past its end.
pub fn build(source: &Source, index: u64) -> RowData {
    match source.listing.row(index) {
        Some(row) => build_row(source, index, &row),
        None => RowData {
            index,
            address: 0,
            byte_count: 0,
            shape: Shape::Blank,
            bytes: String::new(),
            label: None,
            body: None,
            hide_address: false,
            links: Vec::new(),
            imported: Vec::new(),
            facts: None,
            xrefs: 0,
            comment: None,
            fold: None,
            click_range: None,
            closes: None,
            selectable: false,
            muted: false,
            filler: false,
        },
    }
}

/// Builds the display data for `row` at listing index `index`.
pub fn build_row(source: &Source, index: u64, row: &Row) -> RowData {
    let program = &source.program;
    let listing = &source.listing;
    let references = &source.references;
    let knowledge = source.knowledge.as_deref();
    let address = row.address();
    let byte_count = row.byte_len();
    let parts = text::selection_parts(
        program,
        row,
        knowledge,
        source.comments,
        source.pcode.as_deref(),
    );
    let shape = match row {
        Row::Function { .. } => Shape::Function,
        Row::Item { collapsed, .. } => Shape::Item {
            collapsed: *collapsed,
        },
        Row::Label { address } => Shape::Label {
            automatic: text::label_name(program, knowledge, *address).1,
        },
        Row::Instruction { .. } | Row::Pcode { .. } => Shape::Instruction,
        Row::Data { .. } => Shape::Data,
        Row::Field { path, .. } => Shape::Field {
            path: (!path.is_empty()).then(|| path.clone()),
        },
        Row::Elements { .. } => Shape::Elements,
        Row::Undefined { start, end } => Shape::Raw {
            start: *start,
            end: *end,
        },
        Row::Padding { start, end, .. } => Shape::Padding {
            start: *start,
            end: *end,
        },
        Row::Gap { start, end } => Shape::Gap {
            start: *start,
            end: *end,
        },
        Row::Region { start, end, .. } => Shape::Region {
            start: *start,
            end: *end,
        },
        Row::Unmapped { .. } => Shape::Unmapped,
    };
    let bytes = match row {
        Row::Function { .. } => "FUNCTION".to_owned(),
        Row::Item { kind, .. } => text::item_tag(*kind).to_owned(),
        Row::Gap { start, end } => text::gap_text(*start, *end),
        Row::Region {
            start,
            end,
            name,
            permissions,
        } => text::region_text(name, permissions, *start, *end),
        Row::Padding { start, end, fill } => text::padding_text(*start, *end, fill),
        Row::Undefined { .. } | Row::Unmapped { .. } | Row::Label { .. } => String::new(),
        Row::Pcode { op_index, .. } if *op_index > 0 => String::new(),
        _ => {
            let preview = kirin_app::program_view::linear::bytes::row(
                program,
                address,
                byte_count.min(BYTE_PREVIEW),
            );
            let mut text = preview.hex;
            if byte_count > BYTE_PREVIEW {
                text.push_str(" …");
            }
            text
        }
    };
    let continuation = matches!(row, Row::Pcode { op_index, .. } if *op_index > 0);
    let label = (!continuation)
        .then(|| {
            inline_label(source, row, index, parts[0].is_some())
                .map(|label| assembly::label(&label))
        })
        .flatten();
    let (body, links, imported) = match body(source, row) {
        Some((line, links, imported)) => (Some(line), links, imported),
        None => {
            let text = match row {
                Row::Undefined { start, end } => {
                    let unavailable =
                        kirin_app::program_view::linear::bytes::row(program, *start, end - start)
                            .unavailable;
                    (unavailable > 0).then(|| {
                        tr!(
                            "listing-bytes-unavailable",
                            unavailable = unavailable,
                            total = end - start,
                        )
                    })
                }
                Row::Unmapped { start, end } => Some(tr!(
                    "listing-unmapped",
                    end = format!("{end:#x}"),
                    count = end - start,
                )),
                _ => None,
            };
            (text.map(plain), Vec::new(), Vec::new())
        }
    };
    let facts = match row {
        Row::Function { .. } => function_facts(source, address),
        Row::Item { title, length, .. } => Some(text::item_facts(title, *length)),
        Row::Label { address } => text::label_sources(references, *address),
        _ => None,
    };
    let region = matches!(row, Row::Region { .. });
    // The heading above shows the count for its address, so the row below it shows no count. A
    // region heading shows no count either, because it bounds memory instead of naming it.
    let headed = index > 0
        && listing.row(index - 1).is_some_and(|above| {
            above.address() == address
                && matches!(
                    above,
                    Row::Function { .. } | Row::Item { .. } | Row::Label { .. }
                )
        });
    let xrefs = match row {
        _ if region || headed || continuation => 0,
        Row::Data { .. } | Row::Item { .. } => references.incoming_item(program, address).len(),
        _ => references.incoming(address).len(),
    };
    let click_range = match row {
        Row::Item {
            address, length, ..
        }
        | Row::Field {
            address, length, ..
        }
        | Row::Elements {
            address, length, ..
        } => Some(*address..address + length),
        Row::Padding { start, end, .. }
        | Row::Gap { start, end }
        | Row::Region { start, end, .. } => Some(*start..*end),
        _ => None,
    };
    let closes = closes_section(source, row, index).then(|| program.function_at(address).is_some());
    let muted = matches!(
        row,
        Row::Undefined { .. } | Row::Unmapped { .. } | Row::Gap { .. } | Row::Padding { .. }
    ) || matches!(row, Row::Field { path, .. } if path.is_empty());
    let selectable = !matches!(
        row,
        Row::Unmapped { .. } | Row::Gap { .. } | Row::Region { .. }
    );
    let filler = matches!(row, Row::Instruction { .. })
        && program
            .instructions
            .binary_search_by_key(&address, |instruction| instruction.address)
            .ok()
            .is_some_and(|index| program.instructions[index].filler);
    RowData {
        index,
        address,
        byte_count,
        shape,
        bytes,
        label,
        body,
        hide_address: continuation,
        links,
        imported,
        facts,
        xrefs,
        comment: parts[2].clone().filter(|comment| !comment.is_empty()),
        fold: listing.fold(index),
        click_range,
        closes,
        selectable,
        muted,
        filler,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source() -> Source {
        let program = kirin_core::program::sample();
        let view = kirin_app::program_view::ProgramView::new(program).unwrap();
        Source {
            program: view.program.clone(),
            listing: view.listing.clone(),
            references: view.references.clone(),
            knowledge: None,
            comments: true,
            pcode: None,
        }
    }

    #[test]
    fn spans_cover_the_whole_text_once_and_carry_links() {
        let line = Line {
            text: "call   puts".into(),
            tokens: vec![(0..4, Kind::Mnemonic), (7..11, Kind::Symbol)],
        };
        let imported = [std::ops::Range { start: 7, end: 11 }];
        let spans = spans(&line, &[(7..11, 0x401000)], &imported);
        let text: String = spans.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(text, line.text);
        assert_eq!(spans[0].kind, Some(Kind::Mnemonic));
        assert_eq!(spans[1].kind, None);
        assert_eq!(spans[2].link, Some(0x401000));
        assert!(spans[2].import);
    }

    #[test]
    fn every_row_of_the_sample_builds_and_past_the_end_is_blank() {
        let source = source();
        let len = source.listing.len();
        let rows: Vec<_> = (0..len + 3).map(|index| build(&source, index)).collect();
        assert_eq!(rows.len() as u64, len + 3);
        assert!(rows.iter().any(|row| row.heading() && row.facts.is_some()));
        assert!(
            rows.iter()
                .any(|row| row.shape == Shape::Instruction && row.body.is_some())
        );
        assert_eq!(rows.last().unwrap().shape, Shape::Blank);
        for (index, row) in rows.iter().enumerate().take(len as usize) {
            assert_eq!(
                format!("{row:?}"),
                format!("{:?}", build(&source, index as u64))
            );
        }
    }
}
