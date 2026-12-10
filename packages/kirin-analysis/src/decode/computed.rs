//! Resolves computed calls and jumps from the targets the constant propagator found.

use super::flow;
use kirin_core::program::{Instruction, Program, ReferenceKind};

/// Gives a call or jump through a register its target when `constprop` resolved one.
///
/// The target must be an executable address. Constants loaded just before the instruction
/// name it. A jump through a pointer at a fixed address, such as a PLT entry's jump through
/// its import slot, ends the flow as a return does.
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

    // Bit 0 of an ARM address selects Thumb, and the instruction sits at the even address.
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

        // A linked branch to the next instruction lifts as a skip within the instruction or
        // as a predicated branch, so it is turned into a call here.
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

        (Resolved::Exit, flow::Flow::Indirect) => *flow = flow::Flow::Stop,

        // A table is trusted only when every entry names executable code.
        (Resolved::Table(targets), flow::Flow::Indirect)
            if !targets.is_empty() && targets.iter().all(|t| executable(address(*t))) =>
        {
            let mut targets: Vec<u64> = targets.into_iter().map(address).collect();
            targets.sort_unstable();
            targets.dedup();
            *flow = flow::Flow::Table(std::sync::Arc::new(flow::Table { targets }));
        }
        _ => {}
    }
}
