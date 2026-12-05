//! The engine's listing as instructions and their flow: operands and
//! references, the addresses instructions form, and delay-slot branches
//! split from their slots.
use super::{computed::resolve_computed, flow};
use crate::{Cancellation, Error, Kuna, Result, engine::wire};
use kirin_model::program::{Instruction, MemoryReference, Program, ReferenceKind};
use std::{ffi::OsStr, ops::Range};

/// Constants below this are offsets and small integers far more often than
/// addresses, even when an image maps its first page.
const MIN_CONSTANT_ADDRESS: u64 = 0x1000;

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
    /// Splits each branch that p-code bundles with its delay slot into the
    /// two instructions disassembly shows (`split_bundles`).
    pub(crate) fn unbundle(
        &self,
        engine: &crate::engine::input::Input,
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

pub(super) fn convert_instructions(
    instructions: Vec<wire::Instruction>,
    program: &Program,
    requested: Range<u64>,
) -> Result<Vec<(Instruction, flow::Flow)>> {
    let mut decoded = Vec::with_capacity(instructions.len());
    let mut cursor = requested.start;
    // Absolute code: a raw image, or an object Kirin laid out.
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
        // Without object metadata or position-independent code (or with
        // an object's relocations applied), an immediate inside the
        // mapped image is how code names its data;
        // an indexed access at one gives the table's element width.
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

/// Adds the addresses `instruction` formed from propagated values
/// (`constprop::Formed`) that lie in mapped memory as its references.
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
        let mapped = address >= MIN_CONSTANT_ADDRESS
            && address
                .checked_add(size.max(1))
                .is_some_and(|end| program.contains_range(&(address..end)));
        let references = &mut instruction.memory_references;
        if mapped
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

/// Instruction sets whose branches have delay slots: p-code lifts the
/// branch with its slot as one instruction.
pub(crate) fn has_delay_slots(architecture: &str) -> bool {
    let architecture = architecture.to_ascii_lowercase();
    ["mips", "sparc", "pa-risc", "superh"]
        .iter()
        .any(|prefix| architecture.starts_with(prefix))
}

/// Splits bundles in `decoded` where `plain` (disassembly of the same
/// bytes) shows two instructions: the branch, then its delay slot. The
/// transfer happens after the slot, so the slot takes the bundle's flow
/// and the branch flows into it; the branch keeps its target, text and
/// references.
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

/// Reads the image's integers for `constprop`: `size` bytes at an address.
pub(crate) fn memory_reader(program: &Program) -> impl Fn(u64, u64) -> Option<u64> + '_ {
    move |address, size| {
        if size == 0 || size > 8 {
            return None;
        }
        let bytes: Option<Vec<u8>> = (0..size)
            .map(|o| program.byte_at(address.checked_add(o)?))
            .collect();
        kirin_model::data::Scalar::Unsigned(size as u8).read(&bytes?, program.layout)
    }
}
