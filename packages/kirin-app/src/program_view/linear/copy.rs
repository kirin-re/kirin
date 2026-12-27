//! Copying a selection of the program as raw bytes or listing text.

use crate::program_view::linear::{Listing, Row};
use crate::{
    knowledge::{Knowledge, Property},
    program_view::linear::bytes,
    symbols,
};
use kirin_core::{Selection, program::Program};

/// Returns the selected bytes in address order for copying.
///
/// Bytes between the selection's ranges are not read.
///
/// # Returns
///
/// Returns `None` in these cases:
///
/// - The selection is in another image or address space.
/// - The selection is empty or larger than 64 KiB.
/// - The selection includes a byte with unknown contents.
pub fn selected_bytes(program: &Program, selection: &Selection) -> Option<Vec<u8>> {
    let location = selection.location();
    if location.program != program.id || location.address_space != program.address_space {
        return None;
    }
    let length = selection.byte_len()?;
    if length == 0 || length > 65536 {
        return None;
    }
    selection
        .byte_ranges()?
        .into_iter()
        .flatten()
        .map(|at| program.byte_at(at))
        .collect()
}

/// Returns the listing rows in `selection` as plain text for copying. Each row is copied as one
/// line.
///
/// Each line contains the row's address, text, and comment (if any).
///
/// # Returns
///
/// Returns `None` in these cases:
///
/// - The selection is in another image or address space.
/// - The selection is empty.
/// - The copy would exceed 4096 rows or 1 MiB of text. An oversized copy is refused rather than
///   silently truncated.
pub fn selected_rows(
    program: &Program,
    listing: &Listing,
    selection: &Selection,
    knowledge: Option<&Knowledge>,
    pcode: Option<&crate::pcode::Pcode>,
) -> Option<String> {
    let start = selection.location();
    if start.program != program.id || start.address_space != program.address_space {
        return None;
    }
    let ranges = selection.byte_ranges()?;
    let mut output = String::new();
    let mut row_count = 0;

    for range in ranges {
        let end = range.end;
        let first = listing.row_for_address(range.start)?;
        let last = listing.row_for_address(end - 1)?;
        if last - first >= 4096 {
            return None;
        }

        // A heading and its first instruction share an address, so rows are taken while they
        // start inside the range instead of stopping at `last`.
        for index in first..listing.len() {
            let row = listing.row(index)?;
            let address = row.address();
            if address >= end {
                break;
            }
            row_count += 1;
            if row_count > 4096 {
                return None;
            }
            let output_address = if matches!(row, Row::Undefined { .. }) {
                address.max(range.start)
            } else {
                address
            };
            let name = knowledge.and_then(|k| k.value(&program.location(address), Property::Name));
            let comment = crate::program_view::linear::text::row_comment(program, &row, knowledge)
                .map(crate::knowledge::annotation_preview);
            let text = match row {
                Row::Function { name: original, .. } => {
                    format!("FUNCTION {}", name.unwrap_or(&original))
                }
                Row::Pcode {
                    address, op_index, ..
                } => pcode
                    .and_then(|map| map.format_op(program, knowledge, address, op_index))
                    .map(|line| line.line.text)
                    .unwrap_or_else(|| format!("{address:08x}")),
                Row::Instruction {
                    mnemonic,
                    operands,
                    target,
                    ..
                } => format!(
                    "{mnemonic:<10} {}",
                    symbols::operands(program, knowledge, address, &operands, target)
                )
                .trim_end()
                .to_owned(),
                Row::Data { label, display, .. } => {
                    format!("{}: {display}", name.unwrap_or(&label))
                }
                Row::Undefined {
                    start: row_start,
                    end: row_end,
                } => {
                    let at = row_start.max(range.start);
                    let bytes = bytes::row(program, at, row_end.min(end) - at);
                    format!("{}  |{}|", bytes.hex, bytes.ascii)
                }
                Row::Unmapped { .. } => "unmapped".into(),
                Row::Label { address } => {
                    let (label, _) =
                        crate::program_view::linear::text::label_name(program, knowledge, address);
                    format!("{label}:")
                }
                Row::Item { kind, label, .. } => format!(
                    "{} {}",
                    crate::program_view::linear::text::item_tag(kind),
                    name.unwrap_or(&label)
                ),
                field @ Row::Field { .. } => {
                    crate::program_view::linear::text::field_line(program, knowledge, &field).text
                }
                elements @ Row::Elements { .. } => {
                    crate::program_view::linear::text::elements_line(program, knowledge, &elements)
                        .text
                }
                Row::Gap { start, end } => crate::program_view::linear::text::gap_text(start, end),
                Row::Region {
                    start,
                    end,
                    name,
                    permissions,
                } => {
                    crate::program_view::linear::text::region_text(&name, &permissions, start, end)
                }
                Row::Padding { start, end, fill } => {
                    crate::program_view::linear::text::padding_text(start, end, &fill)
                }
            };
            let line = match comment {
                Some(comment) => format!("{output_address:x}  {text}  ; {comment}\n"),
                None => format!("{output_address:x}  {text}\n"),
            };
            if output.len() + line.len() > 1024 * 1024 {
                return None;
            }
            output.push_str(&line);
        }
    }
    (!output.is_empty()).then_some(output)
}

#[cfg(test)]
mod tests {
    use super::selected_rows;
    use crate::program_view::linear::Listing;
    use kirin_core::{Selection, program::sample};
    #[test]
    fn byte_copy_omits_gaps_and_rejects_unknown_foreign_or_oversized_ranges() {
        let program = sample();
        let selection = Selection::from_ranges(
            program.location(0x1000),
            vec![0x1000..0x1001, 0x1045..0x1046],
        )
        .unwrap();

        assert_eq!(
            super::selected_bytes(&program, &selection),
            Some(vec![0x55, 0xc3])
        );

        let unknown = Selection::from_ranges(
            program.location(0x1000),
            vec![0x1000..0x1001, 0x2010..0x2011],
        )
        .unwrap();
        assert!(super::selected_bytes(&program, &unknown).is_none());
        let mut foreign = program.location(0x1000);
        foreign.program = "other".into();
        assert!(
            super::selected_bytes(
                &program,
                &Selection::Range {
                    start: foreign,
                    length: 1
                }
            )
            .is_none()
        );
        assert!(
            super::selected_bytes(
                &program,
                &Selection::Range {
                    start: program.location(0x1000),
                    length: 65537
                }
            )
            .is_none()
        );
    }

    #[test]
    fn disjoint_selection_does_not_copy_intervening_rows() {
        let program = sample();
        let listing = Listing::new(&program).unwrap();
        let selection = Selection::from_ranges(
            program.location(0x1001),
            vec![0x1001..0x1004, 0x1045..0x1046],
        )
        .unwrap();
        let text = selected_rows(&program, &listing, &selection, None, None).unwrap();
        assert!(text.starts_with("1001  "), "{text}");
        assert!(text.ends_with("1045  ret\n"), "{text}");
        assert_eq!(text.lines().count(), 2, "{text}");
    }

    #[test]
    fn whole_function_includes_heading_and_final_instruction_but_not_other_rows() {
        let program = sample();
        let listing = Listing::new(&program).unwrap();
        let selection = Selection::Range {
            start: program.location(0x1040),
            length: 6,
        };
        let text = selected_rows(&program, &listing, &selection, None, None).unwrap();

        assert!(
            text.starts_with("1040  FUNCTION helper\n1040  mov"),
            "{text}"
        );
        assert!(text.ends_with("1045  ret\n"), "{text}");
        assert!(!text.contains("greeting"));
        let single = Selection::Range {
            start: program.location(0x1040),
            length: 1,
        };
        let text = selected_rows(&program, &listing, &single, None, None).unwrap();
        assert!(text.contains("mov"));
        assert!(!text.contains("ret"));
    }

    #[test]
    fn raw_selection_clips_to_its_bounds_and_preserves_unknown_bytes() {
        let program = sample();
        let listing = Listing::new(&program).unwrap();
        let selection = Selection::Range {
            start: program.location(0x2011),
            length: 3,
        };

        assert_eq!(
            selected_rows(&program, &listing, &selection, None, None).unwrap(),
            "2011  ?? ?? ??  |???|\n"
        );

        let mut foreign = program.location(0x1040);
        foreign.program = "other".into();
        assert!(
            selected_rows(
                &program,
                &listing,
                &Selection::Range {
                    start: foreign,
                    length: 6
                },
                None,
                None,
            )
            .is_none()
        );
    }

    #[test]
    fn sparse_huge_ranges_are_rejected_without_expansion() {
        let mut program = sample();
        let region = program.regions.last_mut().unwrap();
        region.length = 1 << 40;
        let selection = Selection::Range {
            start: program.location(0x2000),
            length: 1 << 40,
        };
        assert!(
            selected_rows(
                &program,
                &Listing::new(&program).unwrap(),
                &selection,
                None,
                None
            )
            .is_none()
        );
    }

    #[test]
    fn pcode_rows_copy_formatted_ops_with_comment_only_on_first_op() {
        use kirin_core::pcode::{Opcode, PcodeOp, Space, Varnode};
        use std::sync::Arc;

        let program = kirin_core::program::sample();
        let addr = program.instructions[0].address;
        let mut pcode = crate::pcode::Pcode::default();
        pcode.insert_register(0x10, 8, "RSP".to_owned());
        pcode.insert_ops(
            addr,
            Arc::from(vec![
                PcodeOp {
                    opcode: Opcode::IntSub,
                    output: Some(Varnode {
                        space: Space::Register,
                        offset: 0x10,
                        size: 8,
                    }),
                    inputs: vec![
                        Varnode {
                            space: Space::Register,
                            offset: 0x10,
                            size: 8,
                        },
                        Varnode {
                            space: Space::Const,
                            offset: 8,
                            size: 8,
                        },
                    ]
                    .into_boxed_slice(),
                },
                PcodeOp {
                    opcode: Opcode::Store,
                    output: None,
                    inputs: vec![Varnode {
                        space: Space::Register,
                        offset: 0x10,
                        size: 8,
                    }]
                    .into_boxed_slice(),
                },
            ]),
        );

        let mut listing = Listing::new(&program).expect("listing");
        assert!(listing.set_pcode(Some(&pcode)));

        let path = std::env::temp_dir().join(format!(
            "kirin-pcode-copy-{}.kirin",
            crate::scratch::unique()
        ));
        let knowledge = crate::knowledge::Knowledge::load_at(&program, None, path.clone())
            .expect("knowledge")
            .edit(
                0,
                &program,
                program.location(addr),
                crate::knowledge::Property::Comment,
                "save frame".to_owned(),
            )
            .expect("comment");

        let selection = Selection::Range {
            start: program.location(addr),
            length: 1,
        };
        let text = selected_rows(
            &program,
            &listing,
            &selection,
            Some(&knowledge),
            Some(&pcode),
        )
        .expect("copied");
        std::fs::remove_file(path).expect("cleanup");
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 3, "{text}");
        assert!(lines[0].contains("FUNCTION "));
        assert!(lines[1].contains("RSP = INT_SUB RSP, 0x8:8"));
        assert!(lines[1].contains("; save frame"));
        assert!(lines[2].contains("STORE RSP"));
        assert!(!lines[2].contains("; save frame"));
    }
}
