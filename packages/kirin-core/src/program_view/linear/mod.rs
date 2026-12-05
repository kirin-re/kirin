//! Estimates linear listing row counts and text extents without materializing sparse ranges.
pub mod scroll;

use crate::knowledge::{Knowledge, Property, annotation_preview};
use kirin_model::program::{Listing, ListingKind, Program};

#[derive(Clone, Copy, Default)]
pub struct WidthHint {
    pub text_columns: usize,
    pub raw_rows: bool,
    pub wide_addresses: bool,
}
pub(crate) fn columns(text: &str) -> usize {
    // Reserve two cells for non-ASCII glyphs, including wide CJK/emoji labels.
    text.chars()
        .map(|ch| if ch.is_ascii() { 1 } else { 2 })
        .sum()
}
/// Cancellable listing-width estimation. Run on a worker.
#[derive(Clone, Default)]
pub struct WidthRequest {
    cancellation: kirin_analysis::Cancellation,
}
impl WidthRequest {
    pub fn cancel(&self) {
        self.cancellation.cancel();
    }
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
                    kirin_model::data::DataType::Array { element, .. } => {
                        array_row_columns(element, program.layout)
                    }
                    kirin_model::data::DataType::Scalar(kirin_model::data::Scalar::Pointer) => {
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

/// Widest text of one array row, without rendering every element.
fn array_row_columns(
    element: kirin_model::data::Scalar,
    layout: kirin_model::data::DataLayout,
) -> usize {
    use kirin_model::data::Scalar;
    let size = element.size(layout) as usize;
    let value = match element {
        Scalar::Unsigned(_) | Scalar::Pointer => 2 + 2 * size,
        Scalar::Signed(_) => [4, 6, 11, 20][size.trailing_zeros().min(3) as usize],
        Scalar::Float(_) => 24,
    };
    let per_row = element.per_row(layout) as usize;
    6 + per_row * (value + 2)
}

/// Data row text. A pointer into mapped memory also names its destination.
pub fn data_text(
    program: &Program,
    knowledge: Option<&Knowledge>,
    display: &str,
    target: Option<u64>,
) -> String {
    // Null is a sentinel even when an image maps its headers at zero.
    match target.filter(|t| *t != 0 && program.regions.iter().any(|r| r.contains(*t))) {
        Some(target) => format!(
            "{display}  ; → {}",
            crate::symbols::destination(program, knowledge, target)
        ),
        None => display.to_owned(),
    }
}

/// Function headings and their entry instructions have distinct comment anchors.
pub fn row_comment<'a>(
    program: &Program,
    row: &'a kirin_model::program::Row,
    knowledge: Option<&'a Knowledge>,
) -> Option<&'a str> {
    // A field's comment belongs to its type, not to the address.
    if let kirin_model::program::Row::Field { comment, .. } = row {
        return (!comment.is_empty()).then_some(comment.as_str());
    }
    let property = if matches!(row, kirin_model::program::Row::Function { .. }) {
        Property::FunctionComment
    } else {
        Property::Comment
    };
    knowledge?.value(&program.location(row.address()), property)
}

/// A composite field row without indentation: `path: type value`, a pointer's
/// destination after it, and only the type and bytes for a gap.
pub fn field_text(
    program: &Program,
    knowledge: Option<&Knowledge>,
    row: &kirin_model::program::Row,
) -> String {
    let kirin_model::program::Row::Field {
        path,
        type_text,
        value,
        target,
        ..
    } = row
    else {
        return String::new();
    };
    let display = if value.is_empty() {
        type_text.clone()
    } else {
        format!("{type_text} {value}")
    };
    let display = data_text(program, knowledge, &display, *target);
    if path.is_empty() {
        display
    } else {
        crate::program_view::assembly::data(path, &display).text
    }
}

/// A byte count for headings: bytes below 1 KiB, else KiB or MiB.
pub fn size_text(bytes: u64) -> String {
    match bytes {
        0..1024 => format!("{bytes} bytes"),
        1024..1_048_576 => format!("{:.1} KiB", bytes as f64 / 1024.),
        _ => format!("{:.1} MiB", bytes as f64 / 1_048_576.),
    }
}
/// The heading of a memory region.
pub fn region_text(name: &str, permissions: &str, start: u64, end: u64) -> String {
    format!(
        "REGION {name}  {permissions}  0x{start:x}–0x{end:x} · {}",
        size_text(end - start)
    )
}
/// The heading of an unclassified run.
pub fn gap_text(start: u64, end: u64) -> String {
    format!(
        "UNCLASSIFIED 0x{start:x}–0x{end:x} · {}",
        size_text(end - start)
    )
}
/// A collapsed padding row.
pub fn padding_text(start: u64, end: u64, fill: &kirin_model::program::Fill) -> String {
    use kirin_model::program::Fill;
    match fill {
        Fill::Byte(byte) => format!("Padding: {byte:02x} × {}", size_text(end - start)),
        Fill::Code { mnemonic, count } => {
            format!("Padding: {mnemonic} × {count} · {}", size_text(end - start))
        }
    }
}

/// Selectable text runs in document order: inline label, body, and comment.
/// Shared with virtualized character copying so unpainted rows remain copyable.
pub fn selection_parts(
    program: &Program,
    row: &kirin_model::program::Row,
    knowledge: Option<&Knowledge>,
    comments: bool,
) -> [Option<String>; 3] {
    use kirin_model::program::Row;
    let address = row.address();
    let name = crate::symbols::name(program, knowledge, address);
    let label = crate::symbols::label(program, knowledge, address)
        .filter(|_| {
            !matches!(
                row,
                Row::Function { .. } | Row::Data { .. } | Row::Field { .. }
            )
        })
        .filter(|_| !program.functions.starting_at(address).is_some())
        .map(|label| crate::program_view::assembly::label(label).text);
    let body = match row {
        Row::Function { name: original, .. } => {
            crate::program_view::assembly::label(name.unwrap_or(original)).text
        }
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
            crate::program_view::assembly::data(
                name.unwrap_or(label),
                &data_text(program, knowledge, display, *target),
            )
            .text
        }
        // Its bytes are cells of their own; the text is only a warning.
        Row::Undefined { start, end } => {
            let bytes = crate::program_view::bytes::row(program, *start, end - start);
            if bytes.unavailable == 0 {
                String::new()
            } else {
                format!("{} of {} bytes unavailable", bytes.unavailable, end - start)
            }
        }
        Row::Unmapped { start, end } => format!("Unmapped to 0x{end:x} ({} bytes)", end - start),
        // Rendered in the byte column, level with the hex around them.
        Row::Gap { .. } | Row::Padding { .. } | Row::Region { .. } => String::new(),
        Row::Field { .. } => field_text(program, knowledge, row),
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
    #[test]
    fn cancelled_width_requests_publish_no_partial_estimate() {
        let program = kirin_model::program::sample();
        let listing = program.listing().unwrap();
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
        use kirin_model::{Selection, program::Row};
        let program = kirin_model::program::sample();
        let listing = program.listing().unwrap();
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
        let copied = crate::program_view::copy::selected_rows(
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
        let mut program = kirin_model::program::sample();
        program.functions[1].name = "関数".repeat(200);
        program.regions.last_mut().unwrap().length = 1 << 40;
        let listing = program.listing().unwrap();
        let hint = width_hint(&program, &listing, None, true);
        assert!(listing.len() > 1_000_000_000);
        assert!(hint.raw_rows);
        assert!(hint.text_columns >= columns(&program.functions[1].name));
        assert!(hint.text_columns < 2000);
    }
}
