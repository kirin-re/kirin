//! Hover previews of operands and items in the linear listing.
//!
//! A preview shows either the lines at an operand's target or the sources referring to an
//! item. Each line has an address to navigate to unless it is informational. The lines are
//! tokenized like assembly, so the preview reads like the listing.

use crate::assembly::{self, Kind};
use crate::knowledge::Knowledge;
use crate::program_view::linear::{Listing, Row};
use crate::references::Index;
use kirin_core::program::Program;

/// Hover preview with a title above its lines.
#[derive(Clone, Debug)]
pub struct Preview {
    /// Title shown above the lines.
    pub title: String,

    /// Lines in display order.
    pub lines: Vec<Line>,
}

/// One line of a hover preview.
#[derive(Clone, Debug)]
pub struct Line {
    /// Address that clicking the line navigates to, or `None` for an informational line.
    pub address: Option<u64>,

    /// Text of the line, split into tokens that each have a kind.
    pub text: assembly::Line,
}

impl Line {
    fn plain(address: Option<u64>, text: String) -> Self {
        Self {
            address,
            text: assembly::Line {
                text,
                tokens: Vec::new(),
            },
        }
    }

    /// Returns the line text without tokens.
    pub fn as_str(&self) -> &str {
        &self.text.text
    }
}

// Appends `line` to `out` and shifts its tokens past the text that `out` already contains.
fn push(out: &mut assembly::Line, line: assembly::Line) {
    let start = out.text.len();
    out.text.push_str(&line.text);
    out.tokens.extend(
        line.tokens
            .into_iter()
            .map(|(range, kind)| (range.start + start..range.end + start, kind)),
    );
}

fn push_kind(out: &mut assembly::Line, text: &str, kind: Kind) {
    let start = out.text.len();
    out.text.push_str(text);
    out.tokens.push((start..out.text.len(), kind));
}

// Returns `row`'s tokenized listing text without the address column.
fn row_text(
    program: &Program,
    knowledge: Option<&Knowledge>,
    row: &Row,
    pcode: Option<&crate::pcode::Pcode>,
) -> assembly::Line {
    let [label, _, comment] =
        crate::program_view::linear::text::selection_parts(program, row, knowledge, true, pcode);
    let name = crate::symbols::name(program, knowledge, row.address());
    let mut out = assembly::Line {
        text: String::new(),
        tokens: Vec::new(),
    };

    if let Some(label) = label {
        push_kind(&mut out, &label, Kind::Symbol);
        out.text.push(' ');
    }

    let body = match row {
        Row::Pcode {
            address,
            op_index,
            ..
        } => pcode
            .and_then(|map| map.format_op(program, knowledge, *address, *op_index))
            .map(|line| line.line)
            .unwrap_or_else(|| crate::assembly::Line {
                text: format!("{address:08x}"),
                tokens: Vec::new(),
            }),
        Row::Instruction {
            address,
            mnemonic,
            operands,
            target,
            ..
        } => assembly::instruction(
            &program.architecture,
            mnemonic,
            &crate::symbols::operands(program, knowledge, *address, operands, *target),
            true,
        ),
        Row::Data {
            label,
            display,
            target,
            ..
        } => assembly::data(
            name.unwrap_or(label),
            &crate::program_view::linear::text::data_text(program, knowledge, display, *target),
        ),
        Row::Undefined { start, end } => {
            let bytes = crate::program_view::linear::bytes::row(program, *start, end - start);
            assembly::instruction("", "", &bytes.hex, false)
        }
        Row::Padding { start, end, fill } => assembly::Line {
            text: crate::program_view::linear::text::padding_text(*start, *end, fill),
            tokens: Vec::new(),
        },
        other => {
            let [_, body, _] = crate::program_view::linear::text::selection_parts(
                program, other, knowledge, false, pcode,
            );
            assembly::Line {
                text: body.unwrap_or_default(),
                tokens: Vec::new(),
            }
        }
    };
    push(&mut out, body);

    if let Some(comment) = comment.filter(|c| !c.is_empty()) {
        out.text.push_str("  ");
        push_kind(&mut out, &comment, Kind::Comment);
    }

    let trimmed = out.text.trim_end().len();
    out.text.truncate(trimmed);
    out.tokens.retain_mut(|(range, _)| {
        range.end = range.end.min(trimmed);
        range.start < range.end
    });

    out
}

/// Returns a preview of what lies at `address`.
///
/// The title is the display name of the target at `address`, followed by its linkage and library
/// match when there are any. The lines cover at most `limit` listing rows, starting at `address`.
///
/// The lines stop at the end of the data item that contains `address`. If `address` is not in a
/// data item but in a function, they stop at the end of the function. They also stop before the
/// next function heading, gap, region heading, or unmapped row.
pub fn target(
    program: &Program,
    knowledge: Option<&Knowledge>,
    listing: &Listing,
    pcode: Option<&crate::pcode::Pcode>,
    address: u64,
    limit: usize,
) -> Preview {
    let mut title = crate::symbols::destination(program, knowledge, address);
    if let Some(link) = crate::linkage::at(program, address) {
        title = format!("{title} · {}", link.describe());
    }
    if let Some(matched) = program.library_functions.get(&address) {
        title = format!(
            "{title} · {}",
            crate::analysis::messages::library_match_text(matched)
        );
    }
    let Some(first) = listing.row_for_address(address) else {
        return Preview {
            title,
            lines: vec![Line::plain(
                None,
                tr!("address-not-mapped", address = format!("0x{address:x}")),
            )],
        };
    };

    let end = program
        .data
        .iter()
        .find(|d| d.address <= address && address - d.address < d.bytes.len() as u64)
        .map(|d| d.address + d.bytes.len() as u64)
        .or_else(|| program.function_at(address).map(|f| f.end));
    let mut lines = Vec::new();

    for index in first..listing.len() {
        if lines.len() >= limit {
            break;
        }
        let Some(row) = listing.row(index) else {
            break;
        };

        // Headings at the first row are skipped, since a function heading would repeat the title.
        match &row {
            Row::Function { .. } | Row::Gap { .. } | Row::Region { .. } if index == first => {
                continue;
            }
            Row::Function { .. } | Row::Unmapped { .. } | Row::Gap { .. } | Row::Region { .. } => {
                break;
            }
            _ if !lines.is_empty() && end.is_none_or(|end| row.address() >= end) => break,
            _ => {}
        }
        let mut text = assembly::Line {
            text: String::new(),
            tokens: Vec::new(),
        };
        push_kind(
            &mut text,
            &format!("{:08x}  ", row.address()),
            Kind::Comment,
        );
        push(&mut text, row_text(program, knowledge, &row, pcode));
        lines.push(Line {
            address: Some(row.address()),
            text,
        });
    }
    Preview { title, lines }
}

/// Returns a preview of the sources that refer to the item at `address`.
///
/// Shows up to `limit` sources. Each line starts with the source's location. When the referring
/// row is an instruction or data row, the line also shows that row. Each line ends with the
/// reference kind. A final line shows the number of omitted sources.
pub fn references(
    program: &Program,
    knowledge: Option<&Knowledge>,
    listing: &Listing,
    pcode: Option<&crate::pcode::Pcode>,
    references: &Index,
    address: u64,
    limit: usize,
) -> Preview {
    let incoming = references.incoming_item(program, address);
    let mut lines: Vec<_> = incoming
        .iter()
        .take(limit)
        .map(|reference| {
            let mut text = assembly::Line {
                text: String::new(),
                tokens: Vec::new(),
            };
            push_kind(
                &mut text,
                &crate::symbols::place(program, knowledge, reference.source),
                Kind::Symbol,
            );
            let row = listing
                .row_for_address(reference.source)
                .and_then(|index| listing.row(index))
                .filter(|row| {
                    matches!(
                        row,
                        Row::Instruction { .. } | Row::Pcode { .. } | Row::Data { .. }
                    )
                });
            if let Some(row) = row {
                text.text.push_str("  ");
                let mut source = row_text(program, knowledge, &row, pcode);

                // The row's comment would crowd out the reference kind.
                if let Some(at) = source
                    .tokens
                    .iter()
                    .find(|(_, kind)| *kind == Kind::Comment)
                    .map(|(range, _)| range.start)
                {
                    source.text.truncate(source.text[..at].trim_end().len());
                    let end = source.text.len();
                    source.tokens.retain_mut(|(range, _)| {
                        range.end = range.end.min(end);
                        range.start < range.end
                    });
                }
                push(&mut text, source);
            }
            push_kind(
                &mut text,
                &format!("  ; {}", reference.label(program)),
                Kind::Comment,
            );
            Line {
                address: Some(reference.source),
                text,
            }
        })
        .collect();
    if incoming.len() > limit {
        lines.push(Line::plain(
            None,
            tr!("listing-more-references", count = incoming.len() - limit),
        ));
    }
    Preview {
        title: tr!("listing-reference-count", count = incoming.len()),
        lines,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn target_previews_stay_inside_the_function_and_name_it() {
        let program = kirin_core::program::sample();
        let listing = Listing::new(&program).unwrap();
        let helper = program
            .functions
            .iter()
            .find(|f| f.name == "helper")
            .unwrap();
        let preview = target(&program, None, &listing, None, helper.start, 50);
        assert_eq!(preview.title, "helper");
        assert!(!preview.lines.is_empty());
        assert!(
            preview.lines[0]
                .as_str()
                .starts_with(&format!("{:08x}", helper.start))
        );
        assert!(preview.lines.iter().all(|line| {
            let address = line.address.unwrap();
            address >= helper.start && address < helper.end
        }));

        // Mnemonics are tokenized like listing rows.
        assert!(
            preview.lines[0]
                .text
                .tokens
                .iter()
                .any(|(_, kind)| *kind == Kind::Mnemonic)
        );
        assert!(
            target(&program, None, &listing, None, helper.start, 1)
                .lines
                .len()
                == 1
        );

        let data = target(&program, None, &listing, None, 0x2000, 5);
        assert_eq!(data.title, "greeting");
        assert!(data.lines[0].as_str().contains("greeting"));
        let unmapped = target(&program, None, &listing, None, 0x1800, 5).lines;
        assert_eq!(unmapped.len(), 1);
        assert_eq!(unmapped[0].as_str(), "0x1800 is not mapped");
    }

    #[test]
    fn reference_previews_list_sources_and_count_the_rest() {
        let program = kirin_core::program::sample();
        let index = Index::new(&program);
        let listing = Listing::new(&program).unwrap();
        let helper = program
            .functions
            .iter()
            .find(|f| f.name == "helper")
            .unwrap();
        let preview = references(&program, None, &listing, None, &index, helper.start, 5);
        let count = index.incoming(helper.start).len();
        assert!(count > 0);
        assert!(preview.title.starts_with(&count.to_string()));
        assert!(preview.lines[0].as_str().ends_with("; Call"));

        // The referring instruction is shown and leads to its source.
        assert!(preview.lines[0].as_str().contains("call"));
        assert_eq!(
            preview.lines[0].address,
            Some(index.incoming(helper.start)[0].source)
        );

        let short = references(&program, None, &listing, None, &index, helper.start, 0);
        assert_eq!(short.lines.len(), 1);
        assert_eq!(short.lines[0].as_str(), format!("+{count} more"));
        assert_eq!(short.lines[0].address, None);
    }
}
