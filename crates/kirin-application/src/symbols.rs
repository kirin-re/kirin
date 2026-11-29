//! Resolve display names without modifying engine facts.
use crate::knowledge::{Knowledge, Property};
use kirin_domain::program::Program;

pub fn user_name<'a>(
    program: &Program,
    knowledge: Option<&'a Knowledge>,
    address: u64,
) -> Option<&'a str> {
    knowledge
        .and_then(|knowledge| knowledge.value(&program.location(address), Property::Name))
        .filter(|name| !name.is_empty())
}

/// A label at `address`: the user's, else the loader's symbol name there.
pub fn label<'a>(
    program: &'a Program,
    knowledge: Option<&'a Knowledge>,
    address: u64,
) -> Option<&'a str> {
    user_name(program, knowledge, address)
        .or_else(|| program.labels.get(&address).map(String::as_str))
}

pub fn name<'a>(
    program: &'a Program,
    knowledge: Option<&'a Knowledge>,
    address: u64,
) -> Option<&'a str> {
    user_name(program, knowledge, address)
        .or_else(|| {
            program
                .functions
                .iter()
                .find(|function| function.start == address)
                .map(|function| function.name.as_str())
        })
        // A loader label names what analysis typed only by its address.
        .or_else(|| program.labels.get(&address).map(String::as_str))
        .or_else(|| {
            program
                .data
                .iter()
                .find(|data| data.address == address)
                .map(|data| data.label.as_str())
        })
        .or_else(|| {
            // An object file's external symbols: placed, without bytes.
            program
                .linkage
                .imports
                .iter()
                .find(|import| import.address == Some(address))
                .map(|import| import.name.as_str())
        })
}

/// The automatic label of an unnamed instruction inside a function that
/// something branches to: `loc_` and its address, as IDA and Binja name them.
pub fn local_label(address: u64) -> String {
    format!("loc_{address:x}")
}

/// A target's name. An unnamed instruction inside a function reads as its
/// `loc_` label; other interior addresses keep an explicit offset.
pub fn destination(program: &Program, knowledge: Option<&Knowledge>, address: u64) -> String {
    name(program, knowledge, address)
        .map(str::to_owned)
        .or_else(|| {
            let function = program.function_at(address)?;
            program
                .instructions
                .binary_search_by_key(&address, |i| i.address)
                .is_ok()
                .then(|| local_label(address))
                .filter(|_| address != function.start)
        })
        .unwrap_or_else(|| place(program, knowledge, address))
}

/// Where an address is, for a reference's source: its name, or its function
/// and offset (`main+0x13`), or the bare address. Never a `loc_` label.
pub fn place(program: &Program, knowledge: Option<&Knowledge>, address: u64) -> String {
    name(program, knowledge, address)
        .map(str::to_owned)
        .or_else(|| {
            program.function_at(address).map(|function| {
                format!(
                    "{}+0x{:x}",
                    name(program, knowledge, function.start).unwrap_or(&function.name),
                    address - function.start
                )
            })
        })
        .unwrap_or_else(|| format!("0x{address:x}"))
}

/// Substitute only an entire direct operand that agrees with the analysis
/// target, and a literal address the instruction refers to (`push 0x4012`
/// reads `push message`) where that address has a name. Other operands and
/// architecture-specific syntax stay engine-authored. `address` is the
/// instruction's, for its references.
pub fn operands(
    program: &Program,
    knowledge: Option<&Knowledge>,
    address: u64,
    original: &str,
    target: Option<u64>,
) -> String {
    let references = program
        .instructions
        .binary_search_by_key(&address, |i| i.address)
        .map_or(&[][..], |index| {
            &program.instructions[index].memory_references[..]
        });
    named_operands(program, knowledge, original, target, references).0
}

/// The operands as shown, with the ranges in that text of names standing
/// for a referenced address.
fn named_operands(
    program: &Program,
    knowledge: Option<&Knowledge>,
    original: &str,
    target: Option<u64>,
    references: &[kirin_domain::program::MemoryReference],
) -> (String, Vec<(std::ops::Range<usize>, u64)>) {
    if let Some(target) = target {
        let trimmed = original.trim();
        if numeric_address(trimmed) == Some(target) || name(program, None, target) == Some(trimmed)
        {
            return (destination(program, knowledge, target), Vec::new());
        }
    }
    let mut shown = String::with_capacity(original.len());
    let mut named = Vec::new();
    // A trailing comment stays as the engine wrote it.
    let code = original
        .find([';'])
        .into_iter()
        .chain(original.find("//"))
        .min()
        .unwrap_or(original.len());
    let mut rest = &original[..code];
    while let Some(at) = literal(rest) {
        let (number, value) = at;
        let named_as = references
            .iter()
            .any(|reference| reference.address == value)
            .then(|| name(program, knowledge, value))
            .flatten();
        shown.push_str(&rest[..number.end]);
        if let Some(label) = named_as {
            shown.truncate(shown.len() - number.len());
            named.push((shown.len()..shown.len() + label.len(), value));
            shown.push_str(label);
        }
        rest = &rest[number.end..];
    }
    shown.push_str(rest);
    shown.push_str(&original[code..]);
    (shown, named)
}

/// The first whole hexadecimal literal (`0x…`) in `text` and its value.
fn literal(text: &str) -> Option<(std::ops::Range<usize>, u64)> {
    let bytes = text.as_bytes();
    let word = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_';
    let mut from = 0;
    while let Some(offset) = text[from..].find("0x").or_else(|| text[from..].find("0X")) {
        let start = from + offset;
        let digits = bytes[start + 2..]
            .iter()
            .take_while(|byte| byte.is_ascii_hexdigit())
            .count();
        let end = start + 2 + digits;
        if digits > 0
            && (start == 0 || !word(bytes[start - 1]))
            && bytes.get(end).is_none_or(|byte| !word(*byte))
            && let Ok(value) = u64::from_str_radix(&text[start + 2..end], 16)
        {
            return Some((start..end, value));
        }
        from = end.max(start + 2);
    }
    None
}

/// Click targets must agree with analysis facts. A number that merely looks like
/// an address is never enough, and relative displacements remain ordinary text.
/// Links in a data row: the stored pointer value and the destination named
/// after its arrow, when the target is a followable (mapped, non-null) address.
pub fn data_reference_ranges(
    program: &Program,
    line: &crate::assembly::Line,
    target: u64,
) -> Vec<(std::ops::Range<usize>, u64)> {
    if target == 0 || !program.regions.iter().any(|r| r.contains(target)) {
        return Vec::new();
    }
    let arrow = "; → ";
    let mut ranges: Vec<_> = line
        .tokens
        .iter()
        .filter(|(range, kind)| {
            *kind == crate::assembly::Kind::Number
                && numeric_address(&line.text[range.clone()]) == Some(target)
        })
        .map(|(range, _)| (range.clone(), target))
        .take(1)
        .collect();
    if let Some(at) = line.text.rfind(arrow) {
        let start = at + arrow.len();
        let end = start + line.text[start..].trim_end().len();
        if end > start {
            ranges.push((start..end, target));
        }
    }
    ranges
}

pub fn reference_ranges(
    program: &Program,
    knowledge: Option<&Knowledge>,
    instruction: &kirin_domain::program::Instruction,
    line: &crate::assembly::Line,
) -> Vec<(std::ops::Range<usize>, u64)> {
    let (displayed, named) = named_operands(
        program,
        knowledge,
        &instruction.operands,
        instruction.target,
        &instruction.memory_references,
    );
    let start = line.tokens.first().map_or(0, |(range, _)| range.end);
    let start = start + line.text[start..].len() - line.text[start..].trim_start().len();
    let end = start + displayed.len();
    if end > line.text.len() || line.text[start..end] != displayed {
        return Vec::new();
    }
    if let Some(target) = instruction.target {
        let original = instruction.operands.trim();
        if numeric_address(original) == Some(target)
            || name(program, None, target) == Some(original)
        {
            return vec![(start..end, target)];
        }
    }
    let mut ranges: Vec<_> = named
        .into_iter()
        .map(|(range, target)| (start + range.start..start + range.end, target))
        .collect();
    ranges.extend(line.tokens.iter().filter_map(|(range, kind)| {
        if range.start < start || range.end > end || *kind != crate::assembly::Kind::Number {
            return None;
        }
        let target = numeric_address(&line.text[range.clone()])?;
        (instruction.target == Some(target)
            || instruction
                .memory_references
                .iter()
                .any(|reference| reference.address == target))
        .then(|| (range.clone(), target))
    }));
    ranges.sort_by_key(|(range, _)| range.start);
    ranges
}

fn numeric_address(text: &str) -> Option<u64> {
    text.strip_prefix("0x")
        .or_else(|| text.strip_prefix("0X"))
        .or_else(|| text.strip_suffix('h'))
        .and_then(|hex| u64::from_str_radix(hex, 16).ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pointer_rows_link_their_value_and_destination_when_mapped() {
        let program = kirin_domain::program::sample();
        let line = crate::assembly::data("dat_10", "ptr 0x1000  ; → main");
        let ranges = data_reference_ranges(&program, &line, 0x1000);
        let texts: Vec<_> = ranges.iter().map(|(r, _)| &line.text[r.clone()]).collect();
        assert_eq!(texts, ["0x1000", "main"]);
        assert!(ranges.iter().all(|(_, target)| *target == 0x1000));
        assert!(data_reference_ranges(&program, &line, 0).is_empty());
        assert!(data_reference_ranges(&program, &line, 0x1800).is_empty());
    }
    #[test]
    fn clickable_ranges_follow_evidence_and_exclude_registers_comments_and_displacements() {
        use kirin_domain::program::{MemoryReference, ReferenceKind};
        let program = kirin_domain::program::sample();
        let mut instruction = program
            .instructions
            .iter()
            .find(|instruction| instruction.target == Some(0x1040))
            .unwrap()
            .clone();
        let render = |instruction: &kirin_domain::program::Instruction| {
            crate::assembly::instruction(
                &program.architecture,
                &instruction.mnemonic,
                &named_operands(
                    &program,
                    None,
                    &instruction.operands,
                    instruction.target,
                    &instruction.memory_references,
                )
                .0,
                true,
            )
        };
        let line = render(&instruction);
        let ranges = reference_ranges(&program, None, &instruction, &line);
        assert_eq!(ranges.len(), 1);
        assert_eq!(&line.text[ranges[0].0.clone()], "helper");
        assert_eq!(ranges[0].1, 0x1040);
        instruction.target = None;
        instruction.operands = "rax, [rip + 0x20], 0x1040".into();
        instruction.memory_references = vec![MemoryReference {
            address: 0x2000,
            kind: ReferenceKind::Read,
            size: 0,
        }];
        assert!(reference_ranges(&program, None, &instruction, &render(&instruction)).is_empty());
        instruction.operands = "rax, [0x2000] ; 0x2000".into();
        let line = render(&instruction);
        let ranges = reference_ranges(&program, None, &instruction, &line);
        assert_eq!(ranges.len(), 1);
        assert_eq!(&line.text[ranges[0].0.clone()], "greeting");
        assert_eq!(ranges[0].1, 0x2000);
        instruction.operands = "x0, 0x1040".into();
        instruction.target = Some(0x1040);
        let line = render(&instruction);
        let ranges = reference_ranges(&program, None, &instruction, &line);
        assert_eq!(&line.text[ranges[0].0.clone()], "0x1040");
    }

    #[test]
    fn referenced_literals_read_as_their_names_and_stay_links() {
        use kirin_domain::program::{MemoryReference, ReferenceKind};
        let program = kirin_domain::program::sample();
        let reference = |address| MemoryReference {
            address,
            kind: ReferenceKind::Address,
            size: 0,
        };
        let references = [reference(0x2000)];
        let named = |text| named_operands(&program, None, text, None, &references);
        let (shown, ranges) = named("rdi, 0x2000");
        assert_eq!(shown, "rdi, greeting");
        assert_eq!(ranges, [(5..13, 0x2000)]);
        // Not referenced, part of a longer word, or a displacement.
        assert_eq!(
            named("0x1040, x0x2000, [rip + 0x20]").0,
            "0x1040, x0x2000, [rip + 0x20]"
        );
        assert_eq!(named("[0x2000], 0x2000").0, "[greeting], greeting");
        // Without a name, the number stays.
        let unnamed = [reference(0x2001)];
        assert_eq!(
            named_operands(&program, None, "0x2001", None, &unnamed).0,
            "0x2001"
        );
    }
    #[test]
    fn symbolic_operands_require_an_exact_engine_target() {
        let program = kirin_domain::program::sample();
        assert_eq!(
            operands(&program, None, 0, "0x1040", Some(0x1040)),
            "helper"
        );
        // An instruction inside a function reads as its local label.
        assert_eq!(
            operands(&program, None, 0, "1012h", Some(0x1012)),
            "loc_1012"
        );
        assert_eq!(operands(&program, None, 0, "0x1040", None), "0x1040");
        assert_eq!(
            operands(&program, None, 0, "[0x1040]", Some(0x1040)),
            "[0x1040]"
        );
        assert_eq!(
            operands(&program, None, 0, "x0, 0x1040", Some(0x1040)),
            "x0, 0x1040"
        );
        assert_eq!(
            operands(&program, None, 0, "0x1041", Some(0x1040)),
            "0x1041"
        );
        assert_eq!(
            operands(&program, None, 0, "0x2000", Some(0x2000)),
            "greeting"
        );
        assert_eq!(destination(&program, None, 0x1800), "0x1800");
        assert_eq!(
            program
                .instructions
                .iter()
                .find(|i| i.address == 0x1007)
                .unwrap()
                .operands,
            "0x1012".into()
        );
    }
}
