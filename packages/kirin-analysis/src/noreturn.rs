//! Functions that never return.
//!
//! Infers non-returning functions from their basic blocks and call targets.

use kirin_core::program::{Function, Program, ReferenceKind};
use std::collections::{BTreeMap, BTreeSet};

/// Marks the functions of `program` that never return, and clears the mark on the others.
///
/// A function never returns when every path from its start ends in a loop, or in a call or tail
/// jump to a function that never returns.
///
/// The set of non-returning functions starts with the ones that the engine reports in
/// `Linkage::noreturn`. Functions are added until no more qualify. The result therefore depends
/// only on the program, not on the order in which code was decoded.
///
/// A function without blocks counts as returning. A function also counts as returning if any
/// path leaves it in another way (through a computed jump or by running into the next function).
pub fn infer(program: &mut Program) {
    let exits: Vec<Vec<BlockExit>> = program
        .functions
        .iter()
        .map(|function| block_exits(program, function))
        .collect();
    let mut callers: BTreeMap<u64, Vec<usize>> = BTreeMap::new();
    for (index, blocks) in exits.iter().enumerate() {
        for target in blocks
            .iter()
            .flat_map(|block| block.calls.iter().chain(&block.tail))
        {
            callers.entry(*target).or_default().push(index);
        }
    }

    let mut noreturn: BTreeSet<u64> = program.linkage.noreturn.iter().copied().collect();
    let mut work: Vec<usize> = (0..program.functions.len()).rev().collect();
    let mut queued = vec![true; work.len()];
    while let Some(index) = work.pop() {
        queued[index] = false;
        let function = &program.functions[index];
        if noreturn.contains(&function.start) || returns(function, &exits[index], &noreturn) {
            continue;
        }
        noreturn.insert(function.start);
        for &caller in callers.get(&function.start).into_iter().flatten() {
            if !queued[caller] {
                queued[caller] = true;
                work.push(caller);
            }
        }
    }

    for function in program.functions.iter_mut() {
        function.noreturn = noreturn.contains(&function.start);
    }
}

// Ways in which control leaves a basic block. Only the ones that matter for returning are recorded.
struct BlockExit {
    start: u64,

    // Targets of the direct calls in the block.
    calls: Vec<u64>,

    // Target of a jump out of the function at the end of the block.
    tail: Option<u64>,

    // If true, control leaves the function at the end of the block in another way (e.g. by
    // returning).
    leaves: bool,
    successors: Vec<u64>,
}

fn block_exits(program: &Program, function: &Function) -> Vec<BlockExit> {
    let inside = |address: u64| function.start <= address && address < function.end;
    function
        .blocks
        .iter()
        .map(|block| {
            let first = program
                .instructions
                .partition_point(|i| i.address < block.start);
            let last = program
                .instructions
                .partition_point(|i| i.address < block.end);
            let instructions = &program.instructions[first..last];
            let calls = instructions
                .iter()
                .filter(|i| i.reference_kind == ReferenceKind::Call)
                .filter_map(|i| i.target)
                .collect();
            let tail = instructions.last().and_then(|i| {
                matches!(
                    i.reference_kind,
                    ReferenceKind::Branch | ReferenceKind::ConditionalBranch
                )
                .then_some(i.target?)
                .filter(|target| !inside(*target))
            });
            BlockExit {
                start: block.start,
                calls,
                tail,
                leaves: block.predicated_return || (block.edges.is_empty() && tail.is_none()),
                successors: block.edges.iter().map(|edge| edge.destination).collect(),
            }
        })
        .collect()
}

// Returns `true` if a path from the start of `function` returns, given that the functions in
// `noreturn` never return.
fn returns(function: &Function, blocks: &[BlockExit], noreturn: &BTreeSet<u64>) -> bool {
    let mut pending = vec![function.start];
    let mut seen = BTreeSet::new();
    while let Some(start) = pending.pop() {
        if !seen.insert(start) {
            continue;
        }
        let Ok(index) = blocks.binary_search_by_key(&start, |block| block.start) else {
            return true;
        };
        let block = &blocks[index];
        if block.calls.iter().any(|target| noreturn.contains(target)) {
            continue;
        }
        if block.leaves || block.tail.is_some_and(|target| !noreturn.contains(&target)) {
            return true;
        }
        pending.extend(&block.successors);
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use kirin_core::program::{Block, Edge, Instruction};

    fn instruction(address: u64, kind: ReferenceKind, target: Option<u64>) -> Instruction {
        let mut instruction = kirin_core::program::sample().instructions[0].clone();
        instruction.address = address;
        instruction.bytes = vec![0; 4].into();
        instruction.reference_kind = kind;
        instruction.target = target;
        instruction
    }

    fn function(start: u64, end: u64, blocks: Vec<Block>) -> Function {
        Function {
            name: format!("sub_{start:x}"),
            start,
            end,
            blocks,
            isa: None,
            noreturn: false,
            name_source: Default::default(),
        }
    }

    fn block(start: u64, end: u64, destinations: &[u64]) -> Block {
        Block {
            start,
            end,
            edges: destinations
                .iter()
                .map(|destination| Edge {
                    destination: *destination,
                    label: "jump".into(),
                })
                .collect(),
            predicated_return: false,
        }
    }

    #[test]
    fn noreturn_spreads_through_calls_and_tail_jumps_whatever_the_function_order() {
        use ReferenceKind::{Branch, Call, Unknown};
        let mut program = kirin_core::program::sample();
        // 0x100 calls the engine's noreturn 0x900. 0x200 loops forever. 0x300 tail-jumps to
        // 0x200. 0x400 calls 0x300 and then returns. 0x500 returns on one path only. 0x600
        // returns only through a predicated return, and otherwise calls 0x100.
        program.linkage.noreturn = vec![0x900];
        program.instructions = vec![
            instruction(0x100, Call, Some(0x900)),
            instruction(0x104, Unknown, None),
            instruction(0x200, Branch, Some(0x200)),
            instruction(0x300, Branch, Some(0x200)),
            instruction(0x400, Call, Some(0x300)),
            instruction(0x404, Unknown, None),
            instruction(0x500, ReferenceKind::ConditionalBranch, Some(0x508)),
            instruction(0x504, Call, Some(0x100)),
            instruction(0x508, Unknown, None),
            instruction(0x600, Unknown, None),
            instruction(0x604, Call, Some(0x100)),
        ]
        .into();
        program.functions = vec![
            function(
                0x600,
                0x608,
                vec![
                    Block {
                        predicated_return: true,
                        ..block(0x600, 0x604, &[0x604])
                    },
                    block(0x604, 0x608, &[]),
                ],
            ),
            function(
                0x500,
                0x50c,
                vec![
                    block(0x500, 0x504, &[0x504, 0x508]),
                    block(0x504, 0x508, &[]),
                    block(0x508, 0x50c, &[]),
                ],
            ),
            function(0x400, 0x408, vec![block(0x400, 0x408, &[])]),
            function(0x300, 0x304, vec![block(0x300, 0x304, &[])]),
            function(0x200, 0x204, vec![block(0x200, 0x204, &[0x200])]),
            function(0x100, 0x108, vec![block(0x100, 0x108, &[])]),
        ]
        .into();
        // A mark left from code decoded earlier is cleared.
        program.functions[0].noreturn = true;

        let marked = |program: &mut Program| {
            infer(program);
            program
                .functions
                .iter()
                .filter(|f| f.noreturn)
                .map(|f| f.start)
                .collect::<Vec<_>>()
        };
        assert_eq!(marked(&mut program), [0x400, 0x300, 0x200, 0x100]);
        assert_eq!(marked(&mut program), [0x400, 0x300, 0x200, 0x100]);
    }
}
