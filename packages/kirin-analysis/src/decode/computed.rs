//! Computed calls and jumps: targets the constant propagator found, and
//! jump tables read from the image.
use super::flow;
use kirin_model::program::{Instruction, Program, ReferenceKind};
use std::{collections::BTreeMap, ops::Range};

/// Gives a call or jump through a register its target, where constants
/// loaded just before it name an executable address (`constprop`).
pub(crate) fn resolve_computed(
    program: &Program,
    instruction: &mut Instruction,
    flow: &mut flow::Flow,
    resolved: Option<crate::decode::constprop::Resolved>,
) {
    use crate::decode::constprop::Resolved;
    let Some(resolved) = resolved else {
        return;
    };
    // An ARM address's bit 0 selects Thumb; the instruction is at the even one.
    let thumb_bit = program.arm32();
    let address = |target: u64| if thumb_bit { target & !1 } else { target };
    let executable = |target: u64| program.mapped_end(target, true).is_some();
    match (resolved, &*flow) {
        (Resolved::Call(target), flow::Flow::Next) if executable(address(target)) => {
            *flow = flow::Flow::Call(address(target));
            instruction.target = Some(address(target));
            instruction.reference_kind = ReferenceKind::Call;
        }
        (Resolved::LinkedJump(target), flow::Flow::Jump(jump)) if target == *jump => {
            *flow = flow::Flow::Call(target);
            instruction.reference_kind = ReferenceKind::Call;
        }
        // A branch to the next instruction reads as a skip within it, or as
        // a predicated branch.
        (Resolved::LinkedJump(target), flow::Flow::Next | flow::Flow::Conditional(_))
            if target == instruction.address + instruction.bytes.len() as u64 =>
        {
            *flow = flow::Flow::Call(target);
            instruction.target = Some(target);
            instruction.reference_kind = ReferenceKind::Call;
        }
        (Resolved::Jump(target), flow::Flow::Indirect) if executable(address(target)) => {
            *flow = flow::Flow::Jump(address(target));
            instruction.target = Some(address(target));
            instruction.reference_kind = ReferenceKind::Branch;
        }
        // A table is believed only when every entry names executable code.
        (Resolved::Table { targets, bytes }, flow::Flow::Indirect)
            if !targets.is_empty() && targets.iter().all(|t| executable(address(*t))) =>
        {
            let mut targets: Vec<u64> = targets.into_iter().map(address).collect();
            targets.sort_unstable();
            targets.dedup();
            *flow = flow::Flow::Table(std::sync::Arc::new(flow::Table { targets, bytes }));
        }
        _ => {}
    }
}

/// A computed jump's table: its bytes and the targets it names.
pub(super) struct Table {
    pub(super) bytes: Range<u64>,
    pub(super) targets: Vec<u64>,
}

/// Targets of a computed jump through a table. Two forms need no data flow:
/// absolute code addresses, named by the pointer-sized read at or just before
/// the jump, whose entries run while they are decoded instruction starts in
/// the function's extent; and byte or halfword offsets right after the jump
/// that the jump itself reads, counted in halfwords from the table (Thumb
/// `tbb`/`tbh`), which end where the first target begins. Other offset
/// tables are not resolved.
pub(super) fn jump_table(
    program: &Program,
    decoded: &BTreeMap<u64, (Instruction, flow::Flow)>,
    jump: u64,
    extent: Range<u64>,
) -> Option<Table> {
    if let Some(table) = offset_table(program, decoded, jump, &extent) {
        return Some(table);
    }
    let width = u64::from(program.layout.pointer_bytes);
    let mut cursor = Some(jump);
    let mut table = None;
    for _ in 0..4 {
        let Some((instruction, _)) = cursor.and_then(|a| decoded.get(&a)) else {
            break;
        };
        table = instruction
            .memory_references
            .iter()
            .find(|r| r.kind == ReferenceKind::Read && u64::from(r.size) == width)
            .map(|r| r.address);
        if table.is_some() {
            break;
        }
        cursor = decoded
            .range(..instruction.address)
            .next_back()
            .filter(|(a, (i, _))| **a + i.bytes.len() as u64 == instruction.address)
            .map(|(a, _)| *a);
    }
    let table = table?;
    let mut targets = Vec::new();
    for index in 0..1024 {
        let entry = table + index * width;
        let bytes: Option<Vec<u8>> = (0..width).map(|o| program.byte_at(entry + o)).collect();
        let Some(value) =
            bytes.and_then(|b| kirin_model::data::Scalar::Pointer.read(&b, program.layout))
        else {
            break;
        };
        if !extent.contains(&value) || !decoded.contains_key(&value) {
            break;
        }
        targets.push(value);
    }
    (!targets.is_empty()).then(|| Table {
        bytes: table..table + targets.len() as u64 * width,
        targets,
    })
}

fn offset_table(
    program: &Program,
    decoded: &BTreeMap<u64, (Instruction, flow::Flow)>,
    jump: u64,
    extent: &Range<u64>,
) -> Option<Table> {
    let (instruction, _) = decoded.get(&jump)?;
    let table = jump + instruction.bytes.len() as u64;
    let width = instruction
        .memory_references
        .iter()
        .find(|r| r.kind == ReferenceKind::Read && r.address == table && matches!(r.size, 1 | 2))
        .map(|r| u64::from(r.size))?;
    let read = |address: u64| -> Option<u64> {
        let bytes: Option<Vec<u8>> = (0..width).map(|o| program.byte_at(address + o)).collect();
        kirin_model::data::Scalar::Unsigned(width as u8).read(&bytes?, program.layout)
    };
    let mut targets = Vec::new();
    let mut end = u64::MAX;
    let mut entry = table;
    while entry + width <= end && targets.len() < 1024 {
        let target = table + 2 * read(entry)?;
        if target < entry + width || !extent.contains(&target) {
            break;
        }
        end = end.min(target);
        targets.push(target);
        entry += width;
    }
    (!targets.is_empty()).then_some(Table {
        bytes: table..entry,
        targets,
    })
}
