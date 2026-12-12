//! Row text of the linear listing and its estimated width.
//!
//! Width estimates are computed from program items and listing runs instead of rows, so sparse
//! ranges are never materialized.

use crate::knowledge::{Knowledge, Property, annotation_preview};
use crate::program_view::linear::{Listing, ListingKind};
use kirin_core::program::Program;

//
// MARK: Width estimates
//
/// Estimated layout extents of a listing.
#[derive(Clone, Copy, Default)]
pub struct WidthHint {
    /// Estimated width of the widest row text in character cells.
    pub text_columns: usize,

    /// If true, the listing has unclassified or unmapped rows. The layout reserves room for the
    /// raw bytes beside their text.
    pub raw_rows: bool,

    /// If true, some region ends above 4 GiB, so addresses need 16 hex digits.
    pub wide_addresses: bool,
}

/// Estimates the number of character cells that `text` occupies.
pub(crate) fn columns(text: &str) -> usize {
    // Non-ASCII characters count as two cells, which is enough for wide CJK and emoji glyphs.
    text.chars()
        .map(|ch| if ch.is_ascii() { 1 } else { 2 })
        .sum()
}

/// Width estimate of a listing that another thread can cancel.
#[derive(Clone, Default)]
pub struct WidthRequest {
    cancellation: kirin_analysis::Cancellation,
}

impl WidthRequest {
    /// Cancels the estimate so that a running [`WidthRequest::run`] returns `None`.
    pub fn cancel(&self) {
        self.cancellation.cancel();
    }

    /// Estimates the width of `listing`. Comment widths are included if `comments` is true.
    ///
    /// # Returns
    ///
    /// Returns `None` if the request was cancelled so that a partial estimate is never returned.
    pub fn run(
        &self,
        program: &Program,
        listing: &Listing,
        knowledge: Option<&Knowledge>,
        comments: bool,
    ) -> Option<WidthHint> {
        let hint = estimate_width(program, listing, knowledge, comments, &self.cancellation);
        (!self.cancellation.is_cancelled()).then_some(hint)
    }
}

/// Estimates the width of `listing` without cancellation.
pub fn width_hint(
    program: &Program,
    listing: &Listing,
    knowledge: Option<&Knowledge>,
    comments: bool,
) -> WidthHint {
    WidthRequest::default()
        .run(program, listing, knowledge, comments)
        .unwrap()
}

fn estimate_width(
    program: &Program,
    listing: &Listing,
    knowledge: Option<&Knowledge>,
    comments: bool,
    cancellation: &kirin_analysis::Cancellation,
) -> WidthHint {
    let mut symbol = program
        .functions
        .iter()
        .take_while(|_| !cancellation.is_cancelled())
        .map(|f| columns(&f.name))
        .chain(
            program
                .data
                .iter()
                .take_while(|_| !cancellation.is_cancelled())
                .map(|d| columns(&d.label)),
        )
        .max()
        .unwrap_or(0);
    let mut user_label = 0;
    let mut comment = 0;
    if let Some(knowledge) = knowledge {
        for (_, property, text) in knowledge
            .annotations(program)
            .take_while(|_| !cancellation.is_cancelled())
        {
            match property {
                Property::Name => {
                    user_label = user_label.max(columns(text) + 2);
                    symbol = symbol.max(columns(text));
                }
                Property::Comment | Property::FunctionComment if comments => {
                    comment = comment.max(columns(&annotation_preview(text)) + 4)
                }
                _ => {}
            }
        }
    }
    let code = program
        .instructions
        .iter()
        .take_while(|_| !cancellation.is_cancelled())
        .map(|i| {
            let operand = columns(&i.operands);
            i.mnemonic.chars().count().max(10)
                + 1
                + if i.target.is_some() {
                    operand.max(symbol + 20)
                } else {
                    operand
                }
        })
        .max()
        .unwrap_or(0);
    let data = program
        .data
        .iter()
        .take_while(|_| !cancellation.is_cancelled())
        .map(|d| {
            symbol
                + 2
                + match d.kind {
                    kirin_core::data::DataType::Array { element, .. } => {
                        array_row_columns(element, program.layout)
                    }
                    kirin_core::data::DataType::Scalar(kirin_core::data::Scalar::Pointer) => {
                        columns(&d.display) + symbol + 4
                    }
                    _ => columns(&d.display),
                }
        })
        .max()
        .unwrap_or(0);
    let references = program
        .instructions
        .iter()
        .take_while(|_| !cancellation.is_cancelled())
        .map(|i| usize::from(i.target.is_some()) + i.memory_references.len())
        .sum::<usize>();
    let xrefs = if references > 0 {
        references.to_string().len() + 10
    } else {
        0
    };
    WidthHint {
        wide_addresses: program
            .regions
            .iter()
            .take_while(|_| !cancellation.is_cancelled())
            .any(|r| r.end().unwrap_or(r.start) > u32::MAX as u64),
        text_columns: code.max(data).max(symbol + 1) + user_label + comment + xrefs + 6,
        raw_rows: listing
            .runs()
            .take_while(|_| !cancellation.is_cancelled())
            .any(|(_, _, kind)| matches!(kind, ListingKind::Undefined | ListingKind::Unmapped)),
    }
}

// Returns the widest text of a single array row without rendering every element.
fn array_row_columns(
    element: kirin_core::data::Scalar,
    layout: kirin_core::data::DataLayout,
) -> usize {
    use kirin_core::data::Scalar;
    let size = element.size(layout) as usize;
    let value = match element {
        Scalar::Unsigned(_) | Scalar::Pointer => 2 + 2 * size,
        Scalar::Signed(_) => [4, 6, 11, 20][size.trailing_zeros().min(3) as usize],
        Scalar::Float(_) => 24,
    };
    let per_row = element.per_row(layout) as usize;
    6 + per_row * (value + 2)
}

//
// MARK: Row text
//
/// Returns the text of a data row.
///
/// A pointer into mapped memory is followed by an arrow and its destination.
pub fn data_text(
    program: &Program,
    knowledge: Option<&Knowledge>,
    display: &str,
    target: Option<u64>,
) -> String {
    // Zero is a null pointer even when an image maps its headers at address zero.
    match target.filter(|t| *t != 0 && program.regions.iter().any(|r| r.contains(*t))) {
        Some(target) => format!(
            "{display}  ; → {}",
            crate::symbols::destination(program, knowledge, target)
        ),
        None => display.to_owned(),
    }
}

/// Returns the comment shown on `row`.
///
/// A function heading shows the comment of the function. The instruction at the entry address shows
/// the comment of that address. A field row shows the comment from its type.
pub fn row_comment<'a>(
    program: &Program,
    row: &'a crate::program_view::linear::Row,
    knowledge: Option<&'a Knowledge>,
) -> Option<&'a str> {
    // The comment of a field comes from its type, so it is not looked up by address.
    if let crate::program_view::linear::Row::Field { comment, .. } = row {
        return (!comment.is_empty()).then_some(comment.as_str());
    }
    let property = if matches!(row, crate::program_view::linear::Row::Function { .. }) {
        Property::FunctionComment
    } else {
        Property::Comment
    };
    knowledge?.value(&program.location(row.address()), property)
}

/// Returns the line of a composite field row. The name, type, and value are in aligned columns.
///
/// The name is the last part of the field path, indented by the nesting level. A pointer value is
/// followed by its destination. A field with an empty path (e.g. a gap) has no name.
///
/// # Panics
///
/// Panics if `row` is not a [`Row::Field`](crate::program_view::linear::Row::Field).
pub fn field_line(
    program: &Program,
    knowledge: Option<&Knowledge>,
    row: &crate::program_view::linear::Row,
) -> crate::assembly::Line {
    let crate::program_view::linear::Row::Field {
        depth,
        path,
        type_text,
        value,
        target,
        columns,
        ..
    } = row
    else {
        panic!("field_line takes a field row");
    };
    crate::assembly::field(
        usize::from(*depth),
        kirin_core::types::path_name(path),
        type_text,
        &data_text(program, knowledge, value, *target),
        (usize::from(columns.0), usize::from(columns.1)),
    )
}

/// Returns the line of an array row. The element index and values are in aligned columns.
///
/// A repeated run shows its index range and its value times its count (e.g. `[16]–[47]` and
/// `0x00 × 32`). A pointer value is followed by its destination.
///
/// # Panics
///
/// Panics if `row` is not a [`Row::Elements`](crate::program_view::linear::Row::Elements).
pub fn elements_line(
    program: &Program,
    knowledge: Option<&Knowledge>,
    row: &crate::program_view::linear::Row,
) -> crate::assembly::Line {
    let crate::program_view::linear::Row::Elements {
        first,
        count,
        total,
        values,
        repeated,
        target,
        ..
    } = row
    else {
        panic!("elements_line takes an array row");
    };
    let width = format!("[{}]", total.saturating_sub(1)).len();
    let (index, values) = if *repeated {
        (
            format!("[{first}]–[{}]", first + count - 1),
            format!("{} × {count}", values[0]),
        )
    } else {
        (format!("[{first}]"), values.join("  "))
    };
    crate::assembly::elements(
        &index,
        width,
        &data_text(program, knowledge, &values, *target),
    )
}

/// Returns the name shown on the label row at `address` and whether that name is automatic.
///
/// # Returns
///
/// Returns the user name or loader label and `false`. If the address has neither, returns its
/// automatic `loc_` name and `true`.
pub fn label_name(
    program: &Program,
    knowledge: Option<&Knowledge>,
    address: u64,
) -> (String, bool) {
    match crate::symbols::label(program, knowledge, address) {
        Some(name) => (name.to_owned(), false),
        None => (crate::symbols::local_label(address), true),
    }
}

/// Returns the sources of the references to `address` as text (e.g. `from 4010ab, 4010b5,
/// +3`).
///
/// At most three sources are listed. The rest are counted as `+N`.
///
/// # Returns
///
/// Returns `None` if nothing refers to `address`.
pub fn label_sources(references: &crate::references::Index, address: u64) -> Option<String> {
    const SHOWN: usize = 3;
    let incoming = references.incoming(address);
    if incoming.is_empty() {
        return None;
    }
    let mut text = incoming
        .iter()
        .take(SHOWN)
        .map(|reference| format!("{:x}", reference.source))
        .collect::<Vec<_>>()
        .join(", ");
    if incoming.len() > SHOWN {
        text.push_str(&format!(", +{}", incoming.len() - SHOWN));
    }
    Some(tr!("listing-label-sources", sources = text))
}

/// Returns the tag that an item heading shows in the byte column (e.g. `ARRAY`).
pub fn item_tag(kind: crate::program_view::linear::ItemKind) -> &'static str {
    use crate::program_view::linear::ItemKind;

    match kind {
        ItemKind::Array => "ARRAY",
        ItemKind::Structure => "STRUCTURE",
        ItemKind::Union => "UNION",
    }
}

/// Returns the type and size shown on an item heading (e.g. `u32[16] · 64 bytes`).
pub fn item_facts(title: &str, length: u64) -> String {
    format!("{title} · {}", crate::text::byte_size(length))
}

/// Returns the heading text of a memory region.
pub fn region_text(name: &str, permissions: &str, start: u64, end: u64) -> String {
    format!(
        "REGION {name}  {permissions}  0x{start:x}–0x{end:x} · {}",
        crate::text::byte_size(end - start)
    )
}

/// Returns the heading text of an unclassified run.
pub fn gap_text(start: u64, end: u64) -> String {
    format!(
        "UNCLASSIFIED 0x{start:x}–0x{end:x} · {}",
        crate::text::byte_size(end - start)
    )
}

/// Returns the text of a collapsed padding row.
pub fn padding_text(start: u64, end: u64, fill: &crate::program_view::linear::Fill) -> String {
    use crate::program_view::linear::Fill;

    match fill {
        Fill::Byte(byte) => tr!(
            "listing-padding-byte",
            byte = format!("{byte:02x}"),
            size = crate::text::byte_size(end - start)
        ),
        Fill::Code { mnemonic, count } => tr!(
            "listing-padding-code",
            mnemonic = mnemonic.as_str(),
            count = *count,
            size = crate::text::byte_size(end - start)
        ),
    }
}

//
// MARK: Selectable text
//
/// Returns the selectable text parts of `row` in document order. The parts are its label, body, and
/// comment.
///
/// Copying characters from the virtualized listing uses the same parts, so rows outside the painted
/// area can still be copied.
pub fn selection_parts(
    program: &Program,
    row: &crate::program_view::linear::Row,
    knowledge: Option<&Knowledge>,
    comments: bool,
) -> [Option<String>; 3] {
    use crate::program_view::linear::Row;
    let address = row.address();
    let name = crate::symbols::name(program, knowledge, address);
    // Regions, gaps, padding, and unclassified bytes have no label in their body, so their label is
    // the first part. Other rows have the label in the body.
    let label = crate::symbols::label(program, knowledge, address)
        .filter(|_| {
            matches!(
                row,
                Row::Undefined { .. }
                    | Row::Unmapped { .. }
                    | Row::Gap { .. }
                    | Row::Region { .. }
                    | Row::Padding { .. }
            )
        })
        // A function heading at this address already shows the name.
        .filter(|_| !program.functions.starting_at(address).is_some())
        .map(|label| crate::assembly::label(label).text);
    let body = match row {
        Row::Function { name: original, .. }
        | Row::Item {
            label: original, ..
        } => crate::assembly::label(name.unwrap_or(original)).text,
        Row::Instruction {
            mnemonic,
            operands,
            target,
            ..
        } => format!(
            "{mnemonic:<10} {}",
            crate::symbols::operands(program, knowledge, address, operands, *target)
        ),
        Row::Data {
            label,
            display,
            target,
            ..
        } => {
            crate::assembly::data(
                name.unwrap_or(label),
                &data_text(program, knowledge, display, *target),
            )
            .text
        }

        // The bytes are drawn as separate cells, so the body text contains only the bytes that are
        // unavailable.
        Row::Undefined { start, end } => {
            let bytes = crate::program_view::linear::bytes::row(program, *start, end - start);
            if bytes.unavailable == 0 {
                String::new()
            } else {
                tr!(
                    "listing-bytes-unavailable",
                    unavailable = bytes.unavailable,
                    total = end - start
                )
            }
        }
        Row::Unmapped { start, end } => tr!(
            "listing-unmapped",
            end = format!("0x{end:x}"),
            count = end - start
        ),
        // These rows draw their text in the byte column beside the hex, so the body is empty.
        Row::Gap { .. } | Row::Padding { .. } | Row::Region { .. } => String::new(),
        Row::Field { .. } => field_line(program, knowledge, row).text,
        Row::Elements { .. } => elements_line(program, knowledge, row).text,
        Row::Label { address } => {
            crate::assembly::label(&label_name(program, knowledge, *address).0).text
        }
    };
    let comment = comments
        .then(|| row_comment(program, row, knowledge))
        .flatten()
        .map(|text| format!("  ; {}", annotation_preview(text)));
    [label, Some(body), comment]
}

#[cfg(test)]
mod tests {
    use super::{columns, width_hint};
    use crate::program_view::linear::Listing;
    #[test]
    fn cancelled_width_requests_publish_no_partial_estimate() {
        let program = kirin_core::program::sample();
        let listing = Listing::new(&program).unwrap();
        let expected = width_hint(&program, &listing, None, true);
        let request = super::WidthRequest::default();
        let actual = request.run(&program, &listing, None, true).unwrap();
        assert_eq!(actual.text_columns, expected.text_columns);
        assert_eq!(actual.raw_rows, expected.raw_rows);
        assert!(!actual.wide_addresses);
        let mut high = program.clone();
        high.regions[0].start = u32::MAX as u64;
        assert!(
            request
                .run(&high, &listing, None, true)
                .unwrap()
                .wide_addresses
        );
        request.clone().cancel();
        assert!(request.run(&program, &listing, None, true).is_none());
    }

    #[test]
    fn function_comments_stay_on_headings_and_copy_with_the_function() {
        use super::*;
        use crate::program_view::linear::Row;
        use kirin_core::Selection;
        let program = kirin_core::program::sample();
        let listing = Listing::new(&program).unwrap();
        let path = std::env::temp_dir().join(format!(
            "kirin-function-heading-{}.kirin",
            crate::scratch::unique()
        ));
        let knowledge = Knowledge::load_at(&program, None, path.clone())
            .unwrap()
            .edit(
                0,
                &program,
                program.location(0x1000),
                Property::FunctionComment,
                "Describe the whole function\nIncluding both branches".into(),
            )
            .unwrap()
            .edit(
                1,
                &program,
                program.location(0x1000),
                Property::Comment,
                "Save the frame".into(),
            )
            .unwrap();
        let heading = Row::Function {
            address: 0x1000,
            name: "main".into(),
        };
        let index = listing.row_for_address(0x1000).unwrap();
        let instruction = (index..listing.len())
            .filter_map(|index| listing.row(index))
            .find(|row| {
                matches!(
                    row,
                    Row::Instruction {
                        address: 0x1000,
                        ..
                    }
                )
            })
            .unwrap();

        assert_eq!(
            row_comment(&program, &heading, Some(&knowledge)),
            Some("Describe the whole function\nIncluding both branches")
        );
        assert_eq!(
            row_comment(&program, &instruction, Some(&knowledge)),
            Some("Save the frame")
        );
        assert!(
            selection_parts(&program, &heading, Some(&knowledge), true)[2]
                .as_ref()
                .unwrap()
                .contains("Describe the whole function")
        );
        assert!(selection_parts(&program, &heading, Some(&knowledge), false)[2].is_none());
        assert!(
            width_hint(&program, &listing, Some(&knowledge), true).text_columns
                > width_hint(&program, &listing, Some(&knowledge), false).text_columns
        );

        let copied = crate::program_view::linear::copy::selected_rows(
            &program,
            &listing,
            &Selection::Range {
                start: program.location(0x1000),
                length: 1,
            },
            Some(&knowledge),
        )
        .unwrap();
        let lines: Vec<_> = copied.lines().collect();
        assert!(lines[0].contains("FUNCTION main  ; Describe the whole function"));
        assert!(!lines[0].contains("Save the frame"));
        assert!(lines[1].contains("; Save the frame"));
        let graph = crate::program_view::graph::Graph::layout_with_knowledge(
            &program,
            &program.functions[0],
            Some(&knowledge),
        );
        let plain = crate::program_view::graph::Graph::layout(&program, &program.functions[0]);
        let entry = graph.node_at(0x1000).unwrap();

        assert!(
            entry
                .function_comment
                .as_ref()
                .unwrap()
                .contains("Describe the whole function")
        );
        assert_eq!(
            entry.lines[0].offset,
            crate::program_view::graph::BLOCK_HEADER_HEIGHT
                + crate::program_view::graph::INSTRUCTION_HEIGHT
        );
        assert_eq!(
            entry.size[1],
            plain.node_at(0x1000).unwrap().size[1] + crate::program_view::graph::INSTRUCTION_HEIGHT
        );
        assert!(entry.lines[0].assembly.text.contains("Save the frame"));
        assert!(
            graph
                .nodes
                .iter()
                .filter(|node| node.start != 0x1000)
                .all(|node| node.function_comment.is_none())
        );

        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn long_labels_and_sparse_memory_have_bounded_width_work() {
        let mut program = kirin_core::program::sample();
        program.functions[1].name = "関数".repeat(200);
        program.regions.last_mut().unwrap().length = 1 << 40;
        let listing = Listing::new(&program).unwrap();
        let hint = width_hint(&program, &listing, None, true);
        assert!(listing.len() > 1_000_000_000);
        assert!(hint.raw_rows);
        assert!(hint.text_columns >= columns(&program.functions[1].name));
        assert!(hint.text_columns < 2000);
    }
}
