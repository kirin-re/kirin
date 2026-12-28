//! Conversion of the engine listing into instructions and their flow.
//!
//! Conversion sets the operands of each instruction and the references that those operands contain.
//! It also splits delay-slot branches from their slots. The references that follow from earlier
//! instructions come from the reference walk (`walked`).

use super::{flow, pcode};
use crate::{Cancellation, Engine, Error, Result, engine::server};
use kirin_core::program::{Instruction, MemoryReference, Program, ReferenceKind};
use kirin_engine_protocol::{Answer, Opcode, PlainInstruction, Request};
use std::{ops::Range, time::Duration};

/// Smallest constant treated as an address.
///
/// Smaller constants are usually offsets or small integers, even when an image maps its
/// first page.
const MIN_CONSTANT_ADDRESS: u64 = 0x1000;

/// Converts a single engine instruction into an instruction and its flow.
///
/// # Errors
///
/// Returns `Error::Protocol` if the instruction has no bytes or lies outside `range`.
pub(crate) fn convert(
    instruction: pcode::Instruction,
    architecture: &str,
    range: Range<u64>,
) -> Result<(Instruction, flow::Flow)> {
    if instruction.bytes.is_empty() {
        return Err(Error::Protocol(
            "The engine lifted an instruction without bytes".into(),
        ));
    }
    let end = instruction
        .address
        .checked_add(instruction.size)
        .ok_or_else(|| Error::Protocol("Instruction address overflow".into()))?;

    if instruction.address < range.start || end > range.end {
        return Err(Error::Protocol(
            "The engine lifted an instruction outside the requested range".into(),
        ));
    }
    let flow = instruction.flow();
    let memory_references = instruction.memory_references(architecture);
    let filler = super::filler::fills(&instruction);
    let (target, reference_kind) = match flow {
        flow::Flow::Call(target) => (Some(target), ReferenceKind::Call),
        flow::Flow::Jump(target) => (Some(target), ReferenceKind::Branch),
        flow::Flow::Conditional(target) => (Some(target), ReferenceKind::ConditionalBranch),
        _ if instruction
            .ops
            .iter()
            .any(|op| op.opcode == Opcode::Callind) =>
        {
            (None, ReferenceKind::Call)
        }
        _ => (None, ReferenceKind::Unknown),
    };
    Ok((
        Instruction {
            address: instruction.address,
            bytes: instruction.bytes.into(),
            mnemonic: instruction.mnemonic.into(),
            operands: instruction.operands.into(),
            target,
            memory_references: memory_references.into(),
            reference_kind,
            filler,
            operand_pieces: instruction.operand_pieces,
        },
        flow,
    ))
}

impl Engine {
    /// Splits each branch that p-code bundles with its delay slot into two instructions.
    ///
    /// The split points come from plain disassembly on `decoder` (`split_bundles`). Instruction
    /// sets without delay slots are returned unchanged without an engine request.
    pub(crate) fn unbundle(
        &self,
        decoder: &server::Key,
        program: &Program,
        decoded: Vec<(Instruction, flow::Flow)>,
        cancel: &Cancellation,
    ) -> Result<Vec<(Instruction, flow::Flow)>> {
        if !has_delay_slots(&program.architecture) || decoded.is_empty() {
            return Ok(decoded);
        }
        let start = decoded[0].0.address;
        let last = &decoded[decoded.len() - 1].0;
        let length = last.address + last.bytes.len() as u64 - start;
        let window = kirin_engine_protocol::Window {
            start,
            count: Some(u32::try_from(length).unwrap_or(u32::MAX)),
            bytes: Some(length),
        };
        let request = Request::Disassemble(window);
        let (answer, _) = server::ask(decoder, request, cancel, Duration::from_secs(120), false)?;
        let Answer::Disassembled(plain) = answer else {
            return Err(crate::engine::unexpected());
        };

        Ok(split_bundles(decoded, &plain))
    }
}

/// Converts a contiguous engine listing for `requested` into instructions and their flow.
///
/// # Errors
///
/// Returns `Error::Protocol` if the listing has gaps or its bytes disagree with the
/// loaded image.
pub(super) fn convert_instructions(
    instructions: Vec<pcode::Instruction>,
    program: &Program,
    requested: Range<u64>,
) -> Result<Vec<(Instruction, flow::Flow)>> {
    let mut decoded = Vec::with_capacity(instructions.len());
    let mut cursor = requested.start;

    for instruction in instructions {
        let (indexed, constants) = if !program.position_independent {
            (
                instruction.indexed_accesses(),
                instruction.constant_addresses(),
            )
        } else {
            (vec![], vec![])
        };
        let (mut instruction, flow) =
            convert(instruction, &program.architecture, requested.clone())?;

        // Outside position-independent code, data addresses appear in code as immediates inside the
        // mapped image. The size of an indexed access at such an immediate is the element width of
        // the table.
        let mapped = |address: u64| {
            address >= MIN_CONSTANT_ADDRESS
                && address
                    .checked_add(1)
                    .is_some_and(|end| program.contains_range(&(address..end)))
        };
        let references = &mut instruction.memory_references;

        for (address, write, size) in indexed {
            let kind = if write {
                ReferenceKind::Write
            } else {
                ReferenceKind::Read
            };
            if mapped(address)
                && !references
                    .iter()
                    .any(|r| r.address == address && r.kind == kind)
            {
                references.push(MemoryReference {
                    address,
                    kind,
                    size: u8::try_from(size).unwrap_or(0),
                });
            }
        }

        for address in constants {
            if mapped(address) && !references.iter().any(|r| r.address == address) {
                references.push(MemoryReference {
                    address,
                    kind: ReferenceKind::Address,
                    size: 0,
                });
            }
        }

        if instruction.address != cursor {
            return Err(Error::Protocol(
                "The engine lifted noncontiguous instructions for linear decoding".into(),
            ));
        }
        cursor += instruction.bytes.len() as u64;

        if instruction.bytes.iter().enumerate().any(|(offset, byte)| {
            program.byte_at(instruction.address + offset as u64) != Some(*byte)
        }) {
            return Err(Error::Protocol(
                "Decoded bytes disagree with the loaded image".into(),
            ));
        }
        decoded.push((instruction, flow));
    }

    Ok(decoded)
}

/// Returns `true` if branches in `architecture` have delay slots.
///
/// The lifter bundles such a branch with its delay slot as a single instruction.
pub(crate) fn has_delay_slots(architecture: &str) -> bool {
    let architecture = architecture.to_ascii_lowercase();
    ["mips", "sparc", "pa-risc", "superh"]
        .iter()
        .any(|prefix| architecture.starts_with(prefix))
}

/// Splits each bundle in `decoded` where `plain` has a branch followed by its delay slot.
///
/// `plain` is the disassembly of the same bytes. The control transfer happens after the slot. The
/// slot is given the flow of the bundle. The branch falls through to the slot and keeps its target,
/// text, and references.
pub(crate) fn split_bundles(
    decoded: Vec<(Instruction, flow::Flow)>,
    plain: &[PlainInstruction],
) -> Vec<(Instruction, flow::Flow)> {
    let at: std::collections::HashMap<u64, &PlainInstruction> =
        plain.iter().map(|i| (i.address, i)).collect();
    let mut out = Vec::with_capacity(decoded.len());

    for (mut instruction, flow) in decoded {
        let size = instruction.bytes.len() as u64;
        let first = at.get(&instruction.address).map(|i| i.size);
        let slot = first.and_then(|first| at.get(&(instruction.address + first)));

        match (first, slot) {
            (Some(first), Some(slot)) if first < size && first + slot.size == size => {
                let bytes = instruction.bytes.split_off(first as usize);
                let slot = Instruction {
                    address: instruction.address + first,
                    bytes,
                    mnemonic: slot.mnemonic.as_str().into(),
                    operands: slot.operands.as_str().into(),
                    target: None,
                    reference_kind: ReferenceKind::Unknown,
                    memory_references: Default::default(),
                    // A delay slot always runs, so it never fills space.
                    filler: false,
                    operand_pieces: Default::default(),
                };
                out.push((instruction, flow::Flow::Next));
                out.push((slot, flow));
            }
            _ => out.push((instruction, flow)),
        }
    }

    out
}
