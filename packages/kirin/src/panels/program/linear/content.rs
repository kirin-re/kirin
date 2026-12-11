//! Builds the text of a listing row from the program.
//!
//! This code uses no interface types, so rows can be built and tested without a view.

use std::ops::Range;
use std::sync::Arc;

use kirin_app::assembly::{self, Kind, Line};
use kirin_app::knowledge::Knowledge;
use kirin_app::program_view::linear::text;
use kirin_app::program_view::linear::{Fold, Listing, Row};
use kirin_app::references::Index as References;
use kirin_core::program::Program;

/// Number of bytes a code or data row's byte column previews.
pub const BYTE_PREVIEW: u64 = 6;
/// Width of the byte column in CSS pixels at 100 % zoom.
pub const BYTE_PREVIEW_WIDTH: f32 = 140.0;

/// Everything rows are built from. Replaced, never changed, so a new one rebuilds the rows.
pub struct Source {
    pub program: Arc<Program>,
    pub listing: Arc<Listing>,
    pub references: Arc<References>,
    pub knowledge: Option<Arc<Knowledge>>,
    /// Controls whether the comments column shows.
    pub comments: bool,
}

/// A run of a row's text with one look.
#[derive(Clone, Debug, PartialEq)]
pub struct Span {
    pub text: String,
    pub kind: Option<Kind>,
    /// Address the span leads to when followed. Only references to named or mapped addresses have
    /// one.
    pub link: Option<u64>,
    /// It names an import's stub or slot.
    pub import: bool,
}

/// The kind of a listing row, which sets its look and what a press on it does.
#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    Function,
    /// Heads an array or a user-typed item, whose elements or fields follow unless it is
    /// collapsed.
    Item {
        collapsed: bool,
    },
    /// Heads the instruction at its address, a branch target or a labelled address.
    ///
    /// `automatic` is true while the analysis made the name up.
    Label {
        automatic: bool,
    },
    Instruction,
    Data,
    Field {
        path: Option<String>,
    },
    /// One line of elements of a scalar array.
    Elements,
    /// Unclassified bytes, `start..end` within one 16-byte line.
    Raw {
        start: u64,
        end: u64,
    },
    Padding {
        start: u64,
        end: u64,
    },
    Gap {
        start: u64,
        end: u64,
    },
    Region {
        start: u64,
        end: u64,
    },
    Unmapped,
    /// Space below the last row.
    Blank,
}

#[derive(Clone, Debug)]
pub struct RowData {
    pub index: u64,
    pub address: u64,
    pub byte_count: u64,
    pub shape: Shape,
    /// Text of the byte column. This is a hex preview of the bytes, a heading's tag such as
    /// `FUNCTION` or `ARRAY`, or the label of a run.
    pub bytes: String,
    /// The label at this address, from the loader or the user. Only the first row at an address
    /// shows it.
    pub label: Option<Line>,
    /// The row's text, syntax-coloured.
    pub body: Option<Line>,
    /// Parts of the body that lead somewhere, with the address each one leads to.
    pub links: Vec<(Range<usize>, u64)>,
    /// Parts of the body naming an import's stub or slot.
    pub imported: Vec<Range<usize>>,
    /// Details a heading shows.
    ///
    /// For a function, these are its size, return and linkage, and its prototype goes in front once
    /// it is known. For a data item, they are its type and size. For a label, they say where
    /// control reaches it from.
    pub facts: Option<String>,
    /// Number of references to the row, shown on its Xrefs button. Zero hides the button.
    pub xrefs: usize,
    pub comment: Option<String>,
    /// The fold the row opens and closes, which shows a chevron before the address.
    pub fold: Option<Fold>,
    /// Bytes a press on the row selects whole: headings, padding, fields and element lines.
    pub click_range: Option<Range<u64>>,
    /// The last row of a section closes it with a border: `Some(true)` inside a function.
    pub closes: Option<bool>,
    /// The row can be selected by a press on it.
    pub selectable: bool,
    /// True for rows shown muted: unclassified and unmapped bytes, gaps, padding, and field bytes
    /// that no field covers.
    pub muted: bool,
}

impl RowData {
    /// Returns the range of a run heading or padding, whose text sits in the byte column.
    pub fn span(&self) -> Option<Range<u64>> {
        match self.shape {
            Shape::Padding { start, end }
            | Shape::Gap { start, end }
            | Shape::Region { start, end } => Some(start..end),
            _ => None,
        }
    }

    /// Returns true if the row heads a function or an item.
    pub fn heading(&self) -> bool {
        matches!(self.shape, Shape::Function | Shape::Item { .. })
    }

    pub fn raw(&self) -> bool {
        matches!(self.shape, Shape::Raw { .. })
    }

    /// Returns true if the row is the heading of a run or region and has no bytes.
    pub fn gap(&self) -> bool {
        matches!(self.shape, Shape::Gap { .. } | Shape::Region { .. })
    }

    /// Returns true if a row heading draws its text in the byte column (regions, gaps, padding).
    pub fn wide_bytes(&self) -> bool {
        self.raw() || self.span().is_some()
    }

    /// Returns true if the row should draw the selection fill for `selection`.
    ///
    /// Padding counts as selected if any of its bytes is. An expanded item shows the cursor on its
    /// first element, the same way a function shows it on its entry instruction. A label row leaves
    /// the cursor to the instruction below it, and rows of raw bytes mark the selected cells
    /// themselves.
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

/// Returns `line` as spans, without links.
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

/// A body: its line, links and imported parts.
type Body = (Line, Vec<(Range<usize>, u64)>, Vec<Range<usize>>);

/// Returns the label shown inline at `index`. The label comes from the loader or the user and is
/// shown only once per address.
///
/// The label of a byte row would sit beyond the text column, often out of sight, so the heading
/// just above shows it instead.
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

/// Returns a function heading's facts: its size, whether it returns, linkage and library match.
///
/// The heading adds its prototype in front, looked up while it is on screen.
fn function_facts(source: &Source, address: u64) -> Option<String> {
    let program = &source.program;
    let function = program.functions.starting_at(address)?;
    let mut facts = kirin_app::text::byte_size(function.end.saturating_sub(function.start));
    if function.noreturn {
        facts.push_str(" · does not return");
    }
    if let Some(link) = kirin_app::linkage::at(program, address) {
        facts = format!("{facts} · {}", link.describe());
    }
    if let Some(matched) = program.library_functions.get(&function.start) {
        facts = format!("{facts} · {}", matched.describe());
    }
    Some(facts)
}

/// Returns true if `row` at `index` is the last row of a function, item or headed run.
///
/// Items nest, so the last row is the one followed by a row outside the section. Headings already
/// have a top border that separates them from the row above.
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

/// Returns the syntax-coloured text of a row, with its links.
fn body(source: &Source, row: &Row) -> Option<Body> {
    let program = &source.program;
    let knowledge = source.knowledge.as_deref();
    let address = row.address();
    let name = kirin_app::symbols::name(program, knowledge, address);
    let unlinked = |line: Line| Some((line, Vec::new(), Vec::new()));
    let (line, data_target) = match row {
        Row::Instruction {
            mnemonic,
            operands,
            target,
            ..
        } => (
            assembly::instruction(
                &program.architecture,
                mnemonic,
                &kirin_app::symbols::operands(program, knowledge, address, operands, *target),
                true,
            ),
            None,
        ),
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
    // Operands naming an import's stub or slot, coloured as the Inventory's imports.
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
        },
    }
}

/// Builds the data for `row`, which is row `index` of the listing.
pub fn build_row(source: &Source, index: u64, row: &Row) -> RowData {
    let program = &source.program;
    let listing = &source.listing;
    let references = &source.references;
    let knowledge = source.knowledge.as_deref();
    let address = row.address();
    let byte_count = row.byte_len();
    let parts = text::selection_parts(program, row, knowledge, source.comments);
    let shape = match row {
        Row::Function { .. } => Shape::Function,
        Row::Item { collapsed, .. } => Shape::Item {
            collapsed: *collapsed,
        },
        Row::Label { address } => Shape::Label {
            automatic: text::label_name(program, knowledge, *address).1,
        },
        Row::Instruction { .. } => Shape::Instruction,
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
    let label =
        inline_label(source, row, index, parts[0].is_some()).map(|label| assembly::label(&label));
    let (body, links, imported) = match body(source, row) {
        Some((line, links, imported)) => (Some(line), links, imported),
        None => {
            let text = match row {
                Row::Undefined { start, end } => {
                    let unavailable =
                        kirin_app::program_view::linear::bytes::row(program, *start, end - start)
                            .unavailable;
                    (unavailable > 0)
                        .then(|| format!("{unavailable} of {} bytes unavailable", end - start))
                }
                Row::Unmapped { start, end } => {
                    Some(format!("Unmapped to 0x{end:x} ({} bytes)", end - start))
                }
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
    // A heading shows the count for the rows it heads. A region heading shows none, because it
    // bounds memory rather than naming it.
    let headed = index > 0
        && listing.row(index - 1).is_some_and(|above| {
            above.address() == address
                && matches!(
                    above,
                    Row::Function { .. } | Row::Item { .. } | Row::Label { .. }
                )
        });
    let xrefs = match row {
        _ if region || headed => 0,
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
    RowData {
        index,
        address,
        byte_count,
        shape,
        bytes,
        label,
        body,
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
