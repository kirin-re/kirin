//! Resolves display names by layering user labels over analysis symbols.

use crate::knowledge::{Knowledge, Property};
use kirin_core::program::{Program, ReferenceKind};

/// Returns the non-empty name the user gave `address`.
pub fn user_name<'a>(
    program: &Program,
    knowledge: Option<&'a Knowledge>,
    address: u64,
) -> Option<&'a str> {
    knowledge
        .and_then(|knowledge| knowledge.value(&program.location(address), Property::Name))
        .filter(|name| !name.is_empty())
}

/// Returns the label at `address`: the user-assigned name, or otherwise the loader symbol.
pub fn label<'a>(
    program: &'a Program,
    knowledge: Option<&'a Knowledge>,
    address: u64,
) -> Option<&'a str> {
    user_name(program, knowledge, address)
        .or_else(|| program.labels.get(&address).map(String::as_str))
}

/// Returns the best available name for `address`.
///
/// Sources are tried in this order:
///
/// - the user-assigned name;
///
/// - the name of a function that starts at `address`;
///
/// - a loader label;
///
/// - the label of a data item at `address`;
///
/// - a peripheral register that starts at `address`, which names unmapped registers;
///
/// - an external symbol of an object file that the engine placed at `address`.
pub fn name<'a>(
    program: &'a Program,
    knowledge: Option<&'a Knowledge>,
    address: u64,
) -> Option<&'a str> {
    user_name(program, knowledge, address)
        .or_else(|| {
            program
                .functions
                .starting_at(address)
                .map(|function| function.name.as_str())
        })
        // A loader label takes precedence over a data label, which analysis usually
        // derives from the address alone.
        .or_else(|| program.labels.get(&address).map(String::as_str))
        .or_else(|| program.data_at(address).map(|data| data.label.as_str()))
        .or_else(|| {
            program
                .peripheral_register(address)
                .filter(|register| register.address == address)
                .map(|register| register.name.as_str())
        })
        .or_else(|| {
            // External symbols of an object file have an address but no bytes.
            program
                .linkage
                .imports
                .iter()
                .find(|import| import.address == Some(address))
                .map(|import| import.display())
        })
}

/// Returns the automatic `loc_<address>` label of an unnamed branch target inside a function.
///
/// IDA and Binary Ninja use the same naming.
pub fn local_label(address: u64) -> String {
    format!("loc_{address:x}")
}

/// Returns the display name of a branch or reference target.
///
/// An unnamed instruction inside a function is shown as its `loc_` label. Any other
/// unnamed address is shown as by [`place`].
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

/// Returns a description of `address` for the source column of a reference.
///
/// The description is the name of `address`, or otherwise its function and offset such
/// as `main+0x13`, or otherwise the bare address. It is never a `loc_` label.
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

/// Returns the operand text of the instruction at `address` with names substituted.
///
/// Only two kinds of substitution happen:
///
/// - The entire operand text is replaced by the target name when it is the analysis
///   target, written as a number or as the engine-given name.
/// - A hexadecimal literal that the instruction references is replaced by the name of
///   that address, so `push 0x4012` reads `push message`.
///
/// All other operands and architecture-specific syntax keep the engine text.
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

// Returns the displayed operand text along with the ranges in it where a name replaced
// a referenced address.
fn named_operands(
    program: &Program,
    knowledge: Option<&Knowledge>,
    original: &str,
    target: Option<u64>,
    references: &[kirin_core::program::MemoryReference],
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

    // A trailing comment keeps the engine text.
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

/// Peripheral register that an instruction reads or writes without naming it in an operand.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RegisterAccess {
    /// Name of the register, with the offset of an access inside it, such as `RCC_CR+0x2`.
    pub label: String,

    /// Start of the register if it is mapped, so that the listing can go there.
    pub target: Option<u64>,
}

/// Returns the peripheral registers that `instruction` reads or writes without naming them.
///
/// `ldr r0, [r1]` reaches a register only through `r1`, so the listing shows the register
/// beside the operands. An operand literal that [`operands`] already replaced with the
/// register name needs no such note. Forming an address is not an access.
pub fn register_accesses(
    program: &Program,
    knowledge: Option<&Knowledge>,
    instruction: &kirin_core::program::Instruction,
) -> Vec<RegisterAccess> {
    let (_, named) = named_operands(
        program,
        knowledge,
        &instruction.operands,
        instruction.target,
        &instruction.memory_references,
    );
    let mut accesses: Vec<RegisterAccess> = Vec::new();
    let mut noted = Vec::new();

    for reference in instruction.memory_references.iter() {
        let address = reference.address;
        if !matches!(reference.kind, ReferenceKind::Read | ReferenceKind::Write)
            || named.iter().any(|(_, named)| *named == address)
            || noted.contains(&address)
        {
            continue;
        }
        let Some(register) = program.peripheral_register(address) else {
            continue;
        };
        noted.push(address);
        let name = name(program, knowledge, register.address).unwrap_or(&register.name);
        let offset = address - register.address;
        accesses.push(RegisterAccess {
            label: match offset {
                0 => name.to_owned(),
                offset => format!("{name}+0x{offset:x}"),
            },
            target: program
                .regions
                .iter()
                .any(|region| region.contains(register.address))
                .then_some(register.address),
        });
    }
    accesses
}

// Returns the range and value of the first whole-word `0x…` literal in `text`.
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

/// Returns the clickable ranges of a data row that hold the pointer `target`.
///
/// The ranges are the stored pointer value and the destination name after the `→`
/// arrow. Nothing is clickable unless `target` is non-null and mapped.
pub fn data_reference_ranges(
    program: &Program,
    line: &crate::program_view::assembly::Line,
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
            *kind == crate::program_view::assembly::Kind::Number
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

/// Returns the clickable ranges in the rendered `line` of `instruction`, with their targets.
///
/// A range must agree with analysis facts: it is the analysis target or a memory
/// reference of the instruction. A number that only looks like an address is never
/// clickable, and relative displacements stay plain text.
///
/// # Returns
///
/// Returns an empty list if `line` does not contain the operand text that
/// [`operands`] would produce.
pub fn reference_ranges(
    program: &Program,
    knowledge: Option<&Knowledge>,
    instruction: &kirin_core::program::Instruction,
    line: &crate::program_view::assembly::Line,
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
        if range.start < start
            || range.end > end
            || *kind != crate::program_view::assembly::Kind::Number
        {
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

// Parses a whole `0x…` or `…h` hexadecimal number.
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
    fn registers_reached_without_a_literal_are_listed_as_accesses() {
        use kirin_core::{data::DataSymbol, program::MemoryReference};
        let mut program = kirin_core::program::sample();
        let register = |address, size, name: &str| DataSymbol {
            address,
            size,
            name: name.into(),
        };

        // RCC_CR is unmapped. The sample maps 0x2000, where `greeting` is.
        program.peripheral_registers = std::sync::Arc::new(vec![
            register(0x2000, 4, "MAPPED"),
            register(0x4002_1000, 4, "RCC_CR"),
            register(0x4002_1004, 2, "RCC_CFGR"),
        ]);
        let mut instruction = program.instructions[0].clone();
        let mut accesses = |operands: &str, references: &[(u64, ReferenceKind)]| {
            instruction.operands = operands.into();
            instruction.target = None;
            instruction.memory_references = references
                .iter()
                .map(|&(address, kind)| MemoryReference {
                    address,
                    kind,
                    size: 2,
                })
                .collect::<Vec<_>>()
                .into();
            let shown = operands_of(&program, &instruction);
            let accesses = register_accesses(&program, None, &instruction)
                .into_iter()
                .map(|access| (access.label, access.target))
                .collect::<Vec<_>>();
            (shown, accesses)
        };
        let read = ReferenceKind::Read;

        // The operands keep their text, and only a mapped register is a link.
        assert_eq!(
            accesses("r0, [r1, #0x2]", &[(0x4002_1002, read)]),
            (
                "r0, [r1, #0x2]".to_owned(),
                vec![("RCC_CR+0x2".to_owned(), None)]
            )
        );
        assert_eq!(
            accesses(
                "r0, [r1]",
                &[(0x4002_1000, read), (0x4002_1004, ReferenceKind::Write)]
            )
            .1,
            [("RCC_CR".to_owned(), None), ("RCC_CFGR".to_owned(), None)]
        );
        assert_eq!(
            accesses("r0, [r1]", &[(0x2002, read)]).1,
            [("greeting+0x2".to_owned(), Some(0x2000))]
        );

        // A literal already names the register, and forming an address is no access.
        assert_eq!(
            accesses("eax, [0x40021000]", &[(0x4002_1000, read)]),
            ("eax, [RCC_CR]".to_owned(), vec![])
        );
        assert!(
            accesses("r1, #0x4002", &[(0x4002_1000, ReferenceKind::Address)])
                .1
                .is_empty()
        );
    }

    fn operands_of(program: &Program, instruction: &kirin_core::program::Instruction) -> String {
        named_operands(
            program,
            None,
            &instruction.operands,
            instruction.target,
            &instruction.memory_references,
        )
        .0
    }

    #[test]
    fn pointer_rows_link_their_value_and_destination_when_mapped() {
        let program = kirin_core::program::sample();
        let line = crate::program_view::assembly::data("dat_10", "ptr 0x1000  ; → main");
        let ranges = data_reference_ranges(&program, &line, 0x1000);
        let texts: Vec<_> = ranges.iter().map(|(r, _)| &line.text[r.clone()]).collect();
        assert_eq!(texts, ["0x1000", "main"]);
        assert!(ranges.iter().all(|(_, target)| *target == 0x1000));
        assert!(data_reference_ranges(&program, &line, 0).is_empty());
        assert!(data_reference_ranges(&program, &line, 0x1800).is_empty());
    }

    #[test]
    fn clickable_ranges_follow_evidence_and_exclude_registers_comments_and_displacements() {
        use kirin_core::program::{MemoryReference, ReferenceKind};
        let program = kirin_core::program::sample();
        let mut instruction = program
            .instructions
            .iter()
            .find(|instruction| instruction.target == Some(0x1040))
            .unwrap()
            .clone();
        let render = |instruction: &kirin_core::program::Instruction| {
            crate::program_view::assembly::instruction(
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
        }]
        .into();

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
        use kirin_core::program::{MemoryReference, ReferenceKind};
        let program = kirin_core::program::sample();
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
        let program = kirin_core::program::sample();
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
