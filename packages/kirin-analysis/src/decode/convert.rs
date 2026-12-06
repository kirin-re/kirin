//! Converts the engine listing into instructions and their flow.
//!
//! This covers operands and references, the addresses that instructions form, and
//! delay-slot branches split from their slots.

use super::{computed::resolve_computed, flow};
use crate::{Cancellation, Error, Kuna, Result, kuna::wire};
use kirin_core::program::{Instruction, MemoryReference, Program, ReferenceKind};
use std::{ffi::OsStr, ops::Range};

/// Smallest constant treated as an address.
///
/// Smaller constants are offsets and small integers far more often than addresses, even
/// when an image maps its first page.
const MIN_CONSTANT_ADDRESS: u64 = 0x1000;

/// Converts a single engine instruction into an instruction and its flow.
///
/// # Errors
///
/// Returns `Error::Protocol` if the bytes disagree with the size or the instruction lies
/// outside `range`.
pub(crate) fn convert(
    instruction: wire::Instruction,
    architecture: &str,
    range: Range<u64>,
) -> Result<(Instruction, flow::Flow)> {
    let bytes = wire::hex_bytes(&instruction.bytes)?;
    if bytes.is_empty() || bytes.len() as u64 != instruction.size {
        return Err(Error::Protocol(
            "Instruction size disagrees with its bytes".into(),
        ));
    }
    let end = instruction
        .address
        .checked_add(instruction.size)
        .ok_or_else(|| Error::Protocol("Instruction address overflow".into()))?;

    if instruction.address < range.start || end > range.end {
        return Err(Error::Protocol(
            "Kuna returned an instruction outside the requested range".into(),
        ));
    }
    let flow = instruction.flow();
    let memory_references = instruction.memory_references(architecture);
    let (target, reference_kind) = match flow {
        flow::Flow::Call(target) => (Some(target), ReferenceKind::Call),
        flow::Flow::Jump(target) => (Some(target), ReferenceKind::Branch),
        flow::Flow::Conditional(target) => (Some(target), ReferenceKind::ConditionalBranch),
        _ if instruction.ops.iter().any(|op| op.opcode == "CALLIND") => (None, ReferenceKind::Call),
        _ => (None, ReferenceKind::Unknown),
    };
    Ok((
        Instruction {
            address: instruction.address,
            bytes: bytes.into(),
            mnemonic: instruction.mnemonic.into(),
            operands: instruction.operands.into(),
            target,
            memory_references: memory_references.into(),
            reference_kind,
        },
        flow,
    ))
}

impl Kuna {
    /// Splits each branch that p-code bundles with its delay slot into two instructions.
    ///
    /// The split follows what plain disassembly shows (`split_bundles`). Instruction sets
    /// without delay slots are returned unchanged without an engine run.
    pub(crate) fn unbundle(
        &self,
        engine: &crate::kuna::input::Input,
        program: &Program,
        isa: Option<&str>,
        decoded: Vec<(Instruction, flow::Flow)>,
        cancel: &Cancellation,
    ) -> Result<Vec<(Instruction, flow::Flow)>> {
        if !has_delay_slots(&program.architecture) || decoded.is_empty() {
            return Ok(decoded);
        }
        let start = decoded[0].0.address;
        let last = &decoded[decoded.len() - 1].0;
        let end = last.address + last.bytes.len() as u64;
        let range = format!("0x{start:x}-0x{end:x}");
        let limit = (end - start).to_string();
        let isa = crate::decode::isa::args(isa);
        let listing: wire::PlainListing = self.query(
            &[
                OsStr::new("disassemble"),
                engine.path.as_os_str(),
                OsStr::new(&range),
                OsStr::new("--as"),
                OsStr::new("code"),
                OsStr::new("--count"),
                OsStr::new(&limit),
                OsStr::new("--bytes"),
                OsStr::new(&limit),
                OsStr::new("--json"),
            ]
            .into_iter()
            .chain(engine.args())
            .chain(
                crate::decode::isa::decode_mode(program)
                    .iter()
                    .map(|arg| arg.as_os_str()),
            )
            .chain(isa.iter().map(|arg| arg.as_os_str()))
            .collect::<Vec<_>>(),
            cancel,
        )?;

        Ok(split_bundles(decoded, &listing.instructions))
    }
}

/// Converts a contiguous engine listing for `requested` into instructions and their flow.
///
/// # Errors
///
/// Returns `Error::Protocol` if the listing has gaps or its bytes disagree with the
/// loaded image.
pub(super) fn convert_instructions(
    instructions: Vec<wire::Instruction>,
    program: &Program,
    requested: Range<u64>,
) -> Result<Vec<(Instruction, flow::Flow)>> {
    let mut decoded = Vec::with_capacity(instructions.len());
    let mut cursor = requested.start;

    // Code at absolute addresses: a raw image, or an object that Kirin laid out.
    let raw = program.raw_image.is_some() || program.relocatable;
    let mut propagator = crate::decode::constprop::Propagator::new(program.layout.big_endian);
    let memory = memory_reader(program);

    for instruction in instructions {
        let resolved = propagator.step(&instruction, &memory);
        let formed = propagator.formed().to_vec();
        let (indexed, constants) = if raw {
            (
                instruction.indexed_accesses(),
                instruction.constant_addresses(),
            )
        } else {
            (vec![], vec![])
        };
        let (mut instruction, mut flow) =
            convert(instruction, &program.architecture, requested.clone())?;
        resolve_computed(program, &mut instruction, &mut flow, resolved);
        add_formed(program, &mut instruction, &formed);

        // Without object metadata or position-independent code, or after the relocations
        // of an object are applied, an immediate inside the mapped image is how code names
        // its data. An indexed access at such an immediate gives the element width of the
        // table.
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
                "Kuna returned noncontiguous instructions for linear decoding".into(),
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

/// Adds the addresses that `instruction` formed from propagated values as references.
///
/// The addresses come from `constprop::Formed`. A read or write is an access, so it is kept
/// even outside mapped memory, where the memory-mapped registers of a device usually lie.
/// An address that is only formed may be any constant, so it is kept only when mapped.
pub(crate) fn add_formed(
    program: &Program,
    instruction: &mut Instruction,
    formed: &[crate::decode::constprop::Formed],
) {
    use crate::decode::constprop::Formed;

    for &formed in formed {
        let (address, kind, size) = match formed {
            Formed::Read(address, size) => (address, ReferenceKind::Read, size),
            Formed::Write(address, size) => (address, ReferenceKind::Write, size),
            Formed::Address(address) => (address, ReferenceKind::Address, 0),
        };
        let kept = address >= MIN_CONSTANT_ADDRESS
            && (kind != ReferenceKind::Address
                || program.contains_range(&(address..address.saturating_add(1))));
        let references = &mut instruction.memory_references;

        if kept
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
}

/// Returns `true` if branches in `architecture` have delay slots.
///
/// P-code lifts such a branch together with its slot as a single instruction.
pub(crate) fn has_delay_slots(architecture: &str) -> bool {
    let architecture = architecture.to_ascii_lowercase();
    ["mips", "sparc", "pa-risc", "superh"]
        .iter()
        .any(|prefix| architecture.starts_with(prefix))
}

/// Splits bundles in `decoded` where `plain` shows a branch followed by its delay slot.
///
/// `plain` is the disassembly of the same bytes. The transfer happens after the slot, so
/// the slot takes the flow of the bundle and the branch flows into the slot. The branch
/// keeps its target, text and references.
pub(crate) fn split_bundles(
    decoded: Vec<(Instruction, flow::Flow)>,
    plain: &[wire::PlainInstruction],
) -> Vec<(Instruction, flow::Flow)> {
    let at: std::collections::HashMap<u64, &wire::PlainInstruction> =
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
                };
                out.push((instruction, flow::Flow::Next));
                out.push((slot, flow));
            }
            _ => out.push((instruction, flow)),
        }
    }

    out
}

/// Returns a reader of unsigned integers from the image for `constprop`.
///
/// The reader takes an address and a size of 1 to 8 bytes.
pub(crate) fn memory_reader(program: &Program) -> impl Fn(u64, u64) -> Option<u64> + '_ {
    move |address, size| {
        if size == 0 || size > 8 {
            return None;
        }
        let bytes: Option<Vec<u8>> = (0..size)
            .map(|o| program.byte_at(address.checked_add(o)?))
            .collect();
        kirin_core::data::Scalar::Unsigned(size as u8).read(&bytes?, program.layout)
    }
}
