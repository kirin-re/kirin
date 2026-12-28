//! Names and operand text that the listing, references, and search show for an address.
//!
//! User names are preferred over the analysis symbols.

use crate::knowledge::{Knowledge, Property};
use kirin_core::program::{Program, ReferenceKind};

//
// MARK: Names
//

/// Returns the name that the user gave `address`, unless it is empty.
pub fn user_name<'a>(
    program: &Program,
    knowledge: Option<&'a Knowledge>,
    address: u64,
) -> Option<&'a str> {
    knowledge
        .and_then(|knowledge| knowledge.value(&program.location(address), Property::Name))
        .filter(|name| !name.is_empty())
}

/// Returns the user's name for `address`, or the loader symbol there if the user gave no name.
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
/// The sources are tried in this order:
///
/// - The user-assigned name.
/// - The name of a function that starts at `address`.
/// - A loader label.
/// - The label of a data item at `address`.
/// - A peripheral register that starts at `address`. The register need not be mapped.
/// - An external symbol of an object file that the engine placed at `address`.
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
        // A loader label is preferred over a data label, because analysis usually derives a data
        // label from the address alone.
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

/// Returns the automatic `loc_<address>` label of an unnamed instruction.
///
/// The address is in hexadecimal. IDA and Binary Ninja use the same naming.
pub fn local_label(address: u64) -> String {
    format!("loc_{address:x}")
}

/// Returns the display name of a branch or reference target.
///
/// An unnamed instruction is shown with its `loc_` label, as on its label row. Any other unnamed
/// address is shown with the description that [`place`] returns.
pub fn destination(program: &Program, knowledge: Option<&Knowledge>, address: u64) -> String {
    name(program, knowledge, address)
        .map(str::to_owned)
        .or_else(|| {
            program
                .instructions
                .binary_search_by_key(&address, |i| i.address)
                .is_ok()
                .then(|| local_label(address))
        })
        .unwrap_or_else(|| place(program, knowledge, address))
}

/// Returns a description of `address` for the source column of a reference.
///
/// The description is the name of `address`. Without a name, it is the function and offset
/// (e.g. `main+0x13`), or the bare address outside a function. Unlike [`destination`], this
/// function never returns a `loc_` label.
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

//
// MARK: Operands
//

/// Returns the operand text of the instruction at `address` with names substituted.
///
/// Names replace two kinds of operand text:
///
/// - The whole operand is replaced by the display name of `target` (see [`destination`]) when the
///   operand is that address as a number or as the name that the engine gave it.
/// - A hexadecimal literal that the instruction references is replaced by the name of its address,
///   so `push 0x4012` reads `push message`.
///
/// In a computed call through an import slot, the slot is shown as the import, so `call
/// [__imp_getenv]` reads `call [getenv]`. A name that the user gave the slot is kept.
///
/// A peripheral register that the instruction reads or writes without a literal for it is noted
/// after the operands. For `r0, [r1]`, the output is `r0, [r1]  ; RCC_CR`. An access inside the
/// register adds an offset to the note (e.g. `; RCC_CR+0x2`). Other operands are shown as
/// returned by the engine.
pub fn operands(
    program: &Program,
    knowledge: Option<&Knowledge>,
    address: u64,
    original: &str,
    target: Option<u64>,
) -> String {
    let instruction = program
        .instructions
        .binary_search_by_key(&address, |i| i.address)
        .ok()
        .map(|index| &program.instructions[index]);
    let references = instruction.map_or(&[][..], |i| &i.memory_references[..]);
    let call = instruction.is_some_and(|i| i.computed_call());
    named_operands(program, knowledge, original, target, references, call).0
}

// Returns the name of `address` in the operands of an instruction.
//
// In a computed call through an import slot, the slot is named after the import that fills it.
fn operand_name<'a>(
    program: &'a Program,
    knowledge: Option<&'a Knowledge>,
    address: u64,
    call: bool,
) -> Option<&'a str> {
    let import = program
        .linkage
        .imports
        .iter()
        .find(|import| import.slot == Some(address));

    match import {
        Some(import) if call && user_name(program, knowledge, address).is_none() => {
            Some(import.display())
        }
        _ => name(program, knowledge, address),
    }
}

// Returns the displayed operand text with the ranges where a name replaced a referenced address.
fn named_operands(
    program: &Program,
    knowledge: Option<&Knowledge>,
    original: &str,
    target: Option<u64>,
    references: &[kirin_core::program::MemoryReference],
    call: bool,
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

    // Names are not substituted in a trailing comment.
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
            .then(|| operand_name(program, knowledge, value, call))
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

    let accesses: Vec<u64> = references
        .iter()
        .filter(|reference| {
            matches!(reference.kind, ReferenceKind::Read | ReferenceKind::Write)
                && !named
                    .iter()
                    .any(|(_, address)| *address == reference.address)
        })
        .map(|reference| reference.address)
        .collect();
    let mut noted = Vec::new();

    for address in accesses {
        if let Some(register) = program.peripheral_register(address)
            && !noted.contains(&address)
        {
            noted.push(address);
            shown.push_str(if noted.len() == 1 { "  ; " } else { ", " });
            let start = shown.len();
            let name = name(program, knowledge, register.address).unwrap_or(&register.name);
            shown.push_str(name);

            // Only a mapped register has a place in the listing to go to.
            if program.regions.iter().any(|r| r.contains(register.address)) {
                named.push((start..shown.len(), register.address));
            }
            let offset = address - register.address;
            if offset > 0 {
                shown.push_str(&format!("+0x{offset:x}"));
            }
        }
    }
    (shown, named)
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

//
// MARK: Clickable ranges
//

/// Returns the clickable ranges of a data row that show the pointer `target`.
///
/// The ranges cover the stored pointer value and the destination name after the `→` arrow. The
/// result is empty unless `target` is non-null and mapped.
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

/// Kind of address operand that a clickable link refers to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AddressRole {
    /// Branch or call target in code.
    Code,
    /// Memory address that the instruction dereferences (read or write).
    Deref,
    /// Literal data address (for example, a load-effective-address operand).
    Data,
}

/// Highlighted assembly line for an instruction together with its clickable address ranges.
#[derive(Clone, Debug)]
pub struct RenderedInstruction {
    /// Rendered and tokenized line.
    pub line: crate::assembly::Line,
    /// Clickable byte ranges within `line.text`, paired with target address and role.
    pub links: Vec<(std::ops::Range<usize>, u64, AddressRole)>,
}

/// Renders `instruction` with symbol substitutions, exact SLEIGH piece highlighting, and clickable
/// address links.
///
/// Falls back to [`operands`], [`crate::assembly::instruction`], and [`reference_ranges`] when
/// `instruction.operand_pieces` is empty or fails span validation.
pub fn render_instruction(
    program: &Program,
    knowledge: Option<&Knowledge>,
    instruction: &kirin_core::program::Instruction,
    aligned: bool,
) -> RenderedInstruction {
    let original = &*instruction.operands;
    if instruction.operand_pieces.is_empty() {
        return render_instruction_fallback(program, knowledge, instruction, aligned);
    }
    let text = if aligned {
        format!("{:<10} ", instruction.mnemonic)
    } else {
        format!("{} ", instruction.mnemonic)
    };
    let mut line = crate::assembly::Line {
        text,
        tokens: vec![(
            0..instruction.mnemonic.len(),
            crate::assembly::Kind::Mnemonic,
        )],
    };
    let mut links = Vec::new();
    let mut named = Vec::new();
    let references = &instruction.memory_references[..];
    let call = instruction.computed_call();
    let is_known = |target: u64| {
        instruction.target == Some(target)
            || references
                .iter()
                .any(|reference| reference.address == target)
    };
    let mut cursor = 0usize;
    for piece in instruction.operand_pieces.iter() {
        let start = usize::from(piece.start);
        let end = usize::from(piece.end);
        if start != cursor
            || end > original.len()
            || !original.is_char_boundary(start)
            || !original.is_char_boundary(end)
        {
            return render_instruction_fallback(program, knowledge, instruction, aligned);
        }
        let slice = &original[start..end];
        let out_start = line.text.len();
        match piece.kind {
            kirin_core::program::OperandPieceKind::Register { .. } => {
                line.text.push_str(slice);
                line.tokens
                    .push((out_start..line.text.len(), crate::assembly::Kind::Register));
            }
            kirin_core::program::OperandPieceKind::Constant { .. } => {
                line.text.push_str(slice);
                line.tokens
                    .push((out_start..line.text.len(), crate::assembly::Kind::Number));
            }
            kirin_core::program::OperandPieceKind::Address {
                offset,
                code,
                deref,
            } => {
                let role = if code {
                    AddressRole::Code
                } else if deref {
                    AddressRole::Deref
                } else {
                    AddressRole::Data
                };
                let label = (instruction.target == Some(offset))
                    .then(|| operand_name(program, knowledge, offset, call))
                    .flatten()
                    .or_else(|| {
                        references
                            .iter()
                            .any(|reference| reference.address == offset)
                            .then(|| operand_name(program, knowledge, offset, call))
                            .flatten()
                    });
                if let Some(label) = label {
                    line.text.push_str(label);
                    let range = out_start..line.text.len();
                    line.tokens
                        .push((range.clone(), crate::assembly::Kind::Symbol));
                    links.push((range, offset, role));
                    named.push(offset);
                } else {
                    line.text.push_str(slice);
                    let range = out_start..line.text.len();
                    line.tokens
                        .push((range.clone(), crate::assembly::Kind::Number));
                    if is_known(offset) {
                        links.push((range, offset, role));
                    }
                }
            }
            kirin_core::program::OperandPieceKind::Text => {
                line.push_operands(slice);
            }
        }
        cursor = end;
    }
    if cursor != original.len() {
        return render_instruction_fallback(program, knowledge, instruction, aligned);
    }

    let mut noted = Vec::new();
    for reference in references {
        if !matches!(reference.kind, ReferenceKind::Read | ReferenceKind::Write)
            || named.contains(&reference.address)
        {
            continue;
        }
        if let Some(register) = program.peripheral_register(reference.address)
            && !noted.contains(&reference.address)
        {
            noted.push(reference.address);
            let sep = if noted.len() == 1 { "  ; " } else { ", " };
            let sep_start = line.text.len();
            line.text.push_str(sep);
            line.tokens
                .push((sep_start..line.text.len(), crate::assembly::Kind::Comment));
            let name_start = line.text.len();
            let reg_name = name(program, knowledge, register.address).unwrap_or(&register.name);
            line.text.push_str(reg_name);
            let name_range = name_start..line.text.len();
            line.tokens
                .push((name_range.clone(), crate::assembly::Kind::Comment));
            if program.regions.iter().any(|r| r.contains(register.address)) {
                links.push((name_range, register.address, AddressRole::Deref));
            }
            let offset = reference.address - register.address;
            if offset > 0 {
                let off_start = line.text.len();
                line.text.push_str(&format!("+0x{offset:x}"));
                line.tokens
                    .push((off_start..line.text.len(), crate::assembly::Kind::Comment));
            }
        }
    }
    links.sort_by_key(|(range, _, _)| range.start);
    RenderedInstruction { line, links }
}

fn render_instruction_fallback(
    program: &Program,
    knowledge: Option<&Knowledge>,
    instruction: &kirin_core::program::Instruction,
    aligned: bool,
) -> RenderedInstruction {
    let displayed = operands(
        program,
        knowledge,
        instruction.address,
        &instruction.operands,
        instruction.target,
    );
    let line = crate::assembly::instruction(&instruction.mnemonic, &displayed, aligned);
    let links = reference_ranges(program, knowledge, instruction, &line)
        .into_iter()
        .map(|(range, target)| {
            let role = if instruction.target == Some(target) {
                AddressRole::Code
            } else {
                AddressRole::Data
            };
            (range, target, role)
        })
        .collect();
    RenderedInstruction { line, links }
}

/// Returns the clickable ranges in the rendered `line` of `instruction` and their targets.
///
/// Each range must match an analysis fact, which is either the analysis target or a memory
/// reference of the instruction. A number that only looks like an address is never clickable.
/// Relative displacements are plain text.
///
/// # Returns
///
/// Returns an empty list if `line` does not contain the operand text that [`operands`] would
/// produce.
pub fn reference_ranges(
    program: &Program,
    knowledge: Option<&Knowledge>,
    instruction: &kirin_core::program::Instruction,
    line: &crate::assembly::Line,
) -> Vec<(std::ops::Range<usize>, u64)> {
    let (displayed, named) = named_operands(
        program,
        knowledge,
        &instruction.operands,
        instruction.target,
        &instruction.memory_references,
        instruction.computed_call(),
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
    fn register_accesses_without_a_literal_are_noted_after_the_operands() {
        use kirin_core::{data::DataSymbol, program::MemoryReference};
        let mut program = kirin_core::program::sample();
        let register = |address, size, name: &str| DataSymbol {
            address,
            size,
            name: name.into(),
        };
        program.peripheral_registers = std::sync::Arc::new(vec![
            register(0x4002_1000, 4, "RCC_CR"),
            register(0x4002_1004, 2, "RCC_CFGR"),
        ]);
        let access = |address, kind| MemoryReference {
            address,
            kind,
            size: 2,
        };
        let shown = |operands: &str, references: &[MemoryReference]| {
            named_operands(&program, None, operands, None, references, false)
        };

        // Unmapped registers have no place in the listing, so their notes are not links.
        let (text, ranges) = shown(
            "r0, [r1, #0x2]",
            &[access(0x4002_1002, ReferenceKind::Read)],
        );
        assert_eq!(text, "r0, [r1, #0x2]  ; RCC_CR+0x2");
        assert!(ranges.is_empty());
        let both = [
            access(0x4002_1000, ReferenceKind::Read),
            access(0x4002_1004, ReferenceKind::Write),
        ];
        assert_eq!(shown("r0, [r1]", &both).0, "r0, [r1]  ; RCC_CR, RCC_CFGR");

        // A literal already names the register, and forming an address is not an access.
        let read = [access(0x4002_1000, ReferenceKind::Read)];
        assert_eq!(shown("eax, [0x40021000]", &read).0, "eax, [RCC_CR]");
        let formed = [access(0x4002_1000, ReferenceKind::Address)];
        assert_eq!(shown("r1, #0x4002", &formed).0, "r1, #0x4002");
    }
    #[test]
    fn pointer_rows_link_their_value_and_destination_when_mapped() {
        let program = kirin_core::program::sample();
        let line = crate::assembly::data("dat_10", "ptr 0x1000  ; → main");
        let ranges = data_reference_ranges(&program, &line, 0x1000);
        let texts: Vec<_> = ranges.iter().map(|(r, _)| &line.text[r.clone()]).collect();
        assert_eq!(texts, ["0x1000", "main"]);
        assert!(ranges.iter().all(|(_, target)| *target == 0x1000));
        assert!(data_reference_ranges(&program, &line, 0).is_empty());
        assert!(data_reference_ranges(&program, &line, 0x1800).is_empty());
    }

    #[test]
    fn calls_through_an_import_slot_name_the_import() {
        use kirin_core::{
            linkage::{Import, SymbolKind},
            program::{MemoryReference, ReferenceKind},
        };
        let mut program = kirin_core::program::sample();
        program.linkage.imports.push(Import {
            name: "_write".into(),
            library: None,
            kind: SymbolKind::Function,
            slot: Some(0x2000),
            stub: None,
            demangled: Some("write".into()),
            address: None,
        });
        std::sync::Arc::make_mut(&mut program.data).retain(|data| data.address != 0x2000);
        std::sync::Arc::make_mut(&mut program.data).push(kirin_core::program::DefinedData {
            address: 0x2000,
            bytes: vec![0; 8],
            label: "__imp_write".into(),
            display: String::new(),
            kind: Default::default(),
        });
        std::sync::Arc::make_mut(&mut program.data).sort_by_key(|data| data.address);
        let index = program
            .instructions
            .iter()
            .position(|instruction| instruction.target == Some(0x1040))
            .unwrap();
        let instruction = &mut program.instructions[index];
        instruction.operands = "qword ptr [0x2000]".into();
        instruction.target = None;
        instruction.reference_kind = ReferenceKind::Unknown;
        instruction.memory_references = vec![MemoryReference {
            address: 0x2000,
            kind: ReferenceKind::Read,
            size: 8,
        }]
        .into();
        let address = instruction.address;
        let shown = |program: &Program| {
            let instruction = &program.instructions[index];
            operands(program, None, address, &instruction.operands, None)
        };
        assert_eq!(shown(&program), "qword ptr [__imp_write]");

        program.instructions[index].reference_kind = ReferenceKind::Call;
        assert_eq!(shown(&program), "qword ptr [write]");
        let instruction = &program.instructions[index];
        let line = crate::assembly::instruction(&instruction.mnemonic, &shown(&program), true);
        let ranges = reference_ranges(&program, None, instruction, &line);
        assert_eq!(ranges.len(), 1);
        assert_eq!(&line.text[ranges[0].0.clone()], "write");
        assert_eq!(ranges[0].1, 0x2000);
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
            crate::assembly::instruction(
                &instruction.mnemonic,
                &named_operands(
                    &program,
                    None,
                    &instruction.operands,
                    instruction.target,
                    &instruction.memory_references,
                    instruction.computed_call(),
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
        let named = |text| named_operands(&program, None, text, None, &references, false);
        let (shown, ranges) = named("rdi, 0x2000");

        assert_eq!(shown, "rdi, greeting");
        assert_eq!(ranges, [(5..13, 0x2000)]);

        // Not referenced, part of a longer word, or a displacement.
        assert_eq!(
            named("0x1040, x0x2000, [rip + 0x20]").0,
            "0x1040, x0x2000, [rip + 0x20]"
        );
        assert_eq!(named("[0x2000], 0x2000").0, "[greeting], greeting");

        // With no name for the address, the number is left as written.
        let unnamed = [reference(0x2001)];
        assert_eq!(
            named_operands(&program, None, "0x2001", None, &unnamed, false).0,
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

    #[test]
    fn render_instruction_keeps_register_tokens_and_address_roles_with_symbols() {
        use kirin_core::program::{MemoryReference, OperandPiece, OperandPieceKind};
        let mut program = kirin_core::program::sample();
        // A RISC-V architecture is not handled by the text tokenizer's register table.
        program.architecture = "RISCV:LE:64:default".into();
        program.labels.insert(0x2000, "greeting".into());
        let mut instruction = program.instructions[0].clone();
        instruction.mnemonic = "ld".into();
        instruction.operands = "a0, [0x2000], 0x2000".into();
        instruction.target = None;
        instruction.memory_references = vec![MemoryReference {
            address: 0x2000,
            kind: ReferenceKind::Read,
            size: 8,
        }]
        .into();
        let pieces = [
            OperandPiece {
                start: 0,
                end: 2,
                kind: OperandPieceKind::Register {
                    offset: 0x50,
                    size: 8,
                },
            },
            OperandPiece {
                start: 2,
                end: 5,
                kind: OperandPieceKind::Text,
            },
            OperandPiece {
                start: 5,
                end: 11,
                kind: OperandPieceKind::Address {
                    offset: 0x2000,
                    code: false,
                    deref: true,
                },
            },
            OperandPiece {
                start: 11,
                end: 14,
                kind: OperandPieceKind::Text,
            },
            OperandPiece {
                start: 14,
                end: 20,
                kind: OperandPieceKind::Constant { value: 0x2000 },
            },
        ];

        instruction.operand_pieces = kirin_core::encoding::OperandPieces::encode(&pieces);

        let rendered = render_instruction(&program, None, &instruction, false);
        assert_eq!(rendered.line.text, "ld a0, [greeting], 0x2000");
        // The RISC-V register remains tokenized as a Register despite symbol substitution.
        assert!(rendered.line.tokens.iter().any(|(range, kind)| {
            *kind == crate::assembly::Kind::Register && &rendered.line.text[range.clone()] == "a0"
        }));
        // Only the Address piece is clickable; the Constant with the same value is not.
        assert_eq!(rendered.links.len(), 1);
        let (range, target, role) = &rendered.links[0];
        assert_eq!(&rendered.line.text[range.clone()], "greeting");
        assert_eq!(*target, 0x2000);
        assert_eq!(*role, AddressRole::Deref);
    }
}
