//! Works out what a linear listing row shows, apart from how the panel paints it.
//!
//! The row renderer of the panel turns a [`Presentation`] into elements. The list and the
//! pinned section heading both use it, so a heading looks the same in either place.

use super::BYTE_PREVIEW_BYTES;
use kirin_app::{
    knowledge::Knowledge,
    program_view::{assembly, linear},
    references::Index,
};
use kirin_core::{
    Selection,
    program::{Listing, Program, Row},
};
use std::ops::Range;

/// Program state that every row of one frame reads.
pub(super) struct Context<'a> {
    pub program: &'a Program,
    pub listing: &'a Listing,
    pub knowledge: Option<&'a Knowledge>,
    pub references: &'a Index,
    pub selection: &'a Selection,

    /// If true, rows show their comments.
    pub comments: bool,
}

/// What a listing row shows and how it responds, derived from the row and the program.
pub(super) struct Presentation {
    pub address: u64,

    /// Label, body and comment, as copied and selected by character.
    pub selection_parts: [Option<String>; 3],

    /// Start and end of an unclassified byte row, which paints its own cells.
    pub row_bounds: Option<(u64, u64)>,

    /// Hex of the first bytes, with an ellipsis when the row holds more.
    pub byte_text: String,

    /// If true, the row is an unclassified byte row.
    pub raw: bool,

    /// Name shown before the body of a row that heads nothing above it.
    pub inline_label: Option<String>,

    /// Name of a label row, and whether the analysis made it up.
    pub label_name: Option<(String, bool)>,

    /// Tokenized body text.
    pub syntax: Option<assembly::Line>,

    /// If true, the row heads a function or an item.
    pub heading: bool,

    /// If true, the row heads an item.
    pub item_heading: bool,

    /// Tag shown in the byte column of a heading.
    pub tag: Option<&'static str>,

    /// Address that a data value points to.
    pub data_target: Option<u64>,

    /// Facts shown after the name of a heading or the label of a label row.
    pub facts: Option<String>,

    /// If true, the row is filler and draws in muted text.
    pub muted: bool,

    /// Range and text of a run, region or padding row, whose text sits in the byte column.
    pub span: Option<(Range<u64>, String)>,

    /// Bytes that a click on the row selects as a whole.
    pub click_range: Option<Range<u64>>,

    /// If true, the row heads a memory region.
    pub region: bool,

    /// If true, the row heads a run or region and has no bytes of its own.
    pub gap: bool,

    /// If true, the row is the last of a section and draws its closing border.
    pub closes: bool,

    /// Number of references shown on the row, or 0 to show none.
    pub reference_count: usize,

    /// Path of a field, for the field items of the context menu.
    pub field_path: Option<String>,

    /// Plain body text of rows without tokenized syntax.
    pub text: String,

    /// If true, a click moves the cursor to the row.
    pub selectable: bool,

    /// If true, the row draws as selected.
    pub selected: bool,
}

impl Presentation {
    /// Derives the presentation of `row`, the row `index` of the listing.
    ///
    /// `signature` is the saved prototype of a function heading. `sticky` is true for the
    /// copy of a heading pinned at the top, which never closes its section.
    pub fn new(
        row: Row,
        index: u64,
        context: &Context,
        signature: Option<String>,
        sticky: bool,
    ) -> Self {
        let Context {
            program,
            listing,
            knowledge,
            references,
            selection,
            comments,
        } = *context;
        let selection_parts = linear::selection_parts(program, &row, knowledge, comments);
        let address = row.address();
        let byte_count = row.byte_len();
        let raw = matches!(&row, Row::Undefined { .. });
        let row_bounds = match &row {
            Row::Undefined { start, end } => Some((*start, *end)),
            _ => None,
        };
        let byte_limit = if raw { 16 } else { BYTE_PREVIEW_BYTES };
        let bytes =
            kirin_app::program_view::bytes::row(program, address, byte_count.min(byte_limit));
        let mut byte_text = bytes.hex;
        if byte_count > byte_limit {
            byte_text.push_str(" …");
        }

        let effective_name = kirin_app::symbols::name(program, knowledge, address);
        let inline_label = kirin_app::symbols::label(program, knowledge, address)
            .filter(|_| selection_parts[0].is_some())
            // Show each label once per address. The label of a byte row sits past its text
            // column, often out of sight, so the heading just above it takes the label
            // instead. Other rows show their own.
            .filter(|_| {
                let at = |index: u64| listing.row(index).filter(|r| r.address() == address);
                match &row {
                    Row::Region { .. } | Row::Gap { .. } => {
                        matches!(at(index + 1), Some(Row::Undefined { .. }))
                    }
                    Row::Undefined { .. } => {
                        index == 0
                            || !matches!(at(index - 1), Some(Row::Region { .. } | Row::Gap { .. }))
                    }
                    _ => true,
                }
            })
            .map(str::to_owned);
        let label_name = match &row {
            Row::Label { address } => Some(linear::label_name(program, knowledge, *address)),
            _ => None,
        };
        let syntax = match &row {
            Row::Instruction {
                mnemonic,
                operands,
                target,
                ..
            } => Some(assembly::instruction(
                &program.architecture,
                mnemonic,
                &kirin_app::symbols::operands(program, knowledge, address, operands, *target),
                true,
            )),
            Row::Function { name, .. } | Row::Item { label: name, .. } => {
                Some(assembly::label(effective_name.unwrap_or(name)))
            }
            Row::Label { .. } => label_name.as_ref().map(|(name, _)| assembly::label(name)),
            Row::Data {
                label,
                display,
                target,
                ..
            } => Some(assembly::data(
                effective_name.unwrap_or(label),
                &linear::data_text(program, knowledge, display, *target),
            )),
            Row::Field { .. } => Some(linear::field_line(program, knowledge, &row)),
            Row::Elements { .. } => Some(linear::elements_line(program, knowledge, &row)),
            _ => None,
        };
        let heading = matches!(&row, Row::Function { .. } | Row::Item { .. });
        let tag = match &row {
            Row::Function { .. } => Some("FUNCTION"),
            Row::Item { kind, .. } => Some(linear::item_tag(*kind)),
            _ => None,
        };
        let data_target = match &row {
            Row::Data { target, .. } | Row::Field { target, .. } | Row::Elements { target, .. } => {
                *target
            }
            _ => None,
        };
        let facts = match &row {
            Row::Function { .. } => function_facts(program, address, signature),
            Row::Item { title, length, .. } => Some(linear::item_facts(title, *length)),
            Row::Label { address } => linear::label_sources(references, *address),
            _ => None,
        };
        let muted = matches!(
            &row,
            Row::Undefined { .. } | Row::Unmapped { .. } | Row::Gap { .. } | Row::Padding { .. }
        ) || matches!(&row, Row::Field { path, .. } if path.is_empty());

        // Long unclassified runs show a heading and collapsed filler. Their label sits in the
        // byte column, level with the hex of the surrounding lines.
        let span = match &row {
            Row::Gap { start, end } => Some((*start..*end, linear::gap_text(*start, *end))),
            Row::Region {
                start,
                end,
                name,
                permissions,
            } => Some((
                *start..*end,
                linear::region_text(name, permissions, *start, *end),
            )),
            Row::Padding { start, end, fill } => {
                Some((*start..*end, linear::padding_text(*start, *end, fill)))
            }
            _ => None,
        };

        // Run and region headings, padding, item headings, fields and element lines select
        // all of their bytes.
        let click_range = match &row {
            Row::Item {
                address, length, ..
            }
            | Row::Field {
                address, length, ..
            }
            | Row::Elements {
                address, length, ..
            } => Some(*address..address + length),
            _ => span.as_ref().map(|(range, _)| range.clone()),
        };
        let region = matches!(&row, Row::Region { .. });
        let gap = region || matches!(&row, Row::Gap { .. });
        let closes = !sticky && closes_section(program, listing, &row, index);

        // Collapsed padding counts as selected if any of its bytes is selected.
        let padding_selected = match &row {
            Row::Padding { start, end, .. } => match selection.byte_ranges() {
                Some(ranges) => ranges.iter().any(|r| r.start < *end && *start < r.end),
                None => (*start..*end).contains(&selection.location().virtual_address),
            },
            _ => false,
        };
        // A heading shows the count for the rows it heads. A region heading shows none,
        // because it bounds memory rather than naming it.
        let headed = index > 0
            && listing.row(index - 1).is_some_and(|above| {
                above.address() == address
                    && matches!(
                        above,
                        Row::Function { .. } | Row::Item { .. } | Row::Label { .. }
                    )
            });
        let reference_count = match &row {
            _ if region || headed => 0,
            Row::Data { .. } | Row::Item { .. } => references.incoming_item(program, address).len(),
            _ => references.incoming(address).len(),
        };
        let field_path = match &row {
            Row::Field { path, .. } if !path.is_empty() => Some(path.clone()),
            _ => None,
        };
        let item_heading = matches!(&row, Row::Item { .. });
        let collapsed_item = matches!(
            &row,
            Row::Item {
                collapsed: true,
                ..
            }
        );
        let (text, selectable) = match row {
            Row::Function { name, .. } | Row::Item { label: name, .. } => {
                (format!("{name}:"), true)
            }
            Row::Instruction {
                mnemonic, operands, ..
            } => (format!("{mnemonic:<10} {operands}"), true),
            Row::Data { label, display, .. } => (format!("{label}: {display}"), true),
            Row::Undefined { start, end } => {
                let status = if bytes.unavailable == 0 {
                    String::new()
                } else {
                    format!("{} of {} bytes unavailable", bytes.unavailable, end - start)
                };
                (status, true)
            }
            Row::Unmapped { start, end } => (
                format!("Unmapped to 0x{end:x} ({} bytes)", end - start),
                false,
            ),
            Row::Elements { .. } | Row::Padding { .. } | Row::Field { .. } => (String::new(), true),
            // A click on a label row selects the instruction it names.
            Row::Label { .. } => (String::new(), true),
            Row::Gap { .. } | Row::Region { .. } => (String::new(), false),
        };

        // An expanded item shows the cursor on its first element, as a function shows it on
        // its entry instruction. A label row leaves it to its instruction.
        let selected = selectable
            && (!heading || collapsed_item)
            && label_name.is_none()
            && !raw
            && (selection.contains(address) || padding_selected);

        Self {
            address,
            selection_parts,
            row_bounds,
            byte_text,
            raw,
            inline_label,
            label_name,
            syntax,
            heading,
            item_heading,
            tag,
            data_target,
            facts,
            muted,
            span,
            click_range,
            region,
            gap,
            closes,
            reference_count,
            field_path,
            text,
            selectable,
            selected,
        }
    }
}

// Returns the facts of the function heading at `start`: its prototype, size, return,
// linkage and library match.
fn function_facts(program: &Program, start: u64, signature: Option<String>) -> Option<String> {
    let function = &program.functions[program
        .functions
        .binary_search_by_key(&start, |f| f.start)
        .ok()?];
    let mut facts = linear::size_text(function.end.saturating_sub(function.start));
    if let Some(signature) = signature {
        facts = format!("{signature} · {facts}");
    }
    if function.noreturn {
        facts.push_str(" · does not return");
    }
    if let Some(link) = kirin_app::linkage::at(program, start) {
        facts = format!("{facts} · {}", link.describe());
    }
    if let Some(matched) = program.library_functions.get(&function.start) {
        facts = format!("{facts} · {}", matched.describe());
    }
    Some(facts)
}

// Returns `true` if `row`, the row `index`, is the last row of a function, item or headed
// run. The rows of an item nest, so the last row is the one followed by a row outside the
// section. A heading has a top border that already separates it from the row above.
fn closes_section(program: &Program, listing: &Listing, row: &Row, index: u64) -> bool {
    let starts = |row: &Row| {
        matches!(
            row,
            Row::Function { .. } | Row::Item { .. } | Row::Gap { .. } | Row::Region { .. }
        )
    };
    let next = listing.row(index + 1);
    !starts(row)
        && !next.as_ref().is_some_and(starts)
        && kirin_app::program_view::sticky::section(program, listing, row.address())
            .is_some_and(|(_, end)| next.as_ref().is_none_or(|next| next.address() >= end))
}
