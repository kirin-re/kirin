//! Basic blocks of a function.
//!
//! Basic blocks are built from the control flow of a function's decoded p-code.

use kirin_core::program::{Block, Edge, Function, Program};
use std::collections::{BTreeMap, BTreeSet};

/// Way control leaves a decoded instruction.
#[derive(Clone, Debug)]
pub enum Flow {
    /// Continues to the next instruction.
    Next,

    /// Calls the function at the target and continues to the next instruction.
    Call(u64),

    /// Jumps to the target without continuing to the next instruction.
    Jump(u64),

    /// Jumps to the target or continues to the next instruction.
    Conditional(u64),

    /// Ends the flow. A return is the usual case.
    Stop,

    /// Predicated return that either returns or continues to the next instruction.
    ConditionalReturn,

    /// Computed jump with unknown successors (e.g. an unresolved switch dispatch).
    Indirect,

    /// Computed jump through a table whose targets are known.
    Table(std::sync::Arc<Table>),
}

/// Resolved switch dispatch.
#[derive(Debug)]
pub struct Table {
    /// Every target of the dispatch.
    pub targets: Vec<u64>,
}

/// Builds the basic blocks of `function` in `program` from `flows`.
///
/// The decoded instructions of a function can have gaps between them. A literal pool that no flow
/// reaches is one example. Returns no blocks in these cases:
///
/// - A flow falls through to an undecoded address inside the function. A call does not count, since
///   a call followed by data does not return.
/// - A jump, branch, or table target inside the function is not the start of a decoded instruction.
///
/// A block of only filler that no edge or entry reaches is dropped. The listing still shows its
/// instructions.
pub fn blocks(program: &Program, function: &Function, flows: &BTreeMap<u64, Flow>) -> Vec<Block> {
    let start = program
        .instructions
        .partition_point(|i| i.address < function.start);
    let end = program
        .instructions
        .partition_point(|i| i.address < function.end);
    let instructions = &program.instructions[start..end];

    if instructions
        .first()
        .is_none_or(|i| i.address != function.start)
    {
        return Vec::new();
    }
    let decoded = |address: u64| {
        instructions
            .binary_search_by_key(&address, |i| i.address)
            .is_ok()
    };
    let inside = |address: u64| function.start <= address && address < function.end;
    let mut leaders = BTreeSet::from([function.start]);
    let mut complete = true;

    for (index, instruction) in instructions.iter().enumerate() {
        let next = instruction.address + instruction.bytes.len() as u64;
        let flow = flows
            .get(&instruction.address)
            .cloned()
            .unwrap_or(Flow::Next);

        // Calls are excluded, since a call followed by bytes that are not code does not
        // return.
        let falls_through = matches!(
            flow,
            Flow::Next | Flow::Conditional(_) | Flow::ConditionalReturn
        );
        if falls_through && inside(next) && !decoded(next) {
            complete = false;
        }

        if let Flow::Jump(target) | Flow::Conditional(target) = flow
            && inside(target)
        {
            leaders.insert(target);
        }

        if let Flow::Table(table) = &flow {
            leaders.extend(table.targets.iter().copied().filter(|t| inside(*t)));
        }

        if matches!(
            flow,
            Flow::Jump(_)
                | Flow::Conditional(_)
                | Flow::ConditionalReturn
                | Flow::Stop
                | Flow::Indirect
                | Flow::Table(_)
        ) && inside(next)
            && decoded(next)
        {
            leaders.insert(next);
        }

        // Code after a gap starts a block.
        if let Some(following) = instructions.get(index + 1)
            && following.address != next
        {
            leaders.insert(following.address);
        }
    }

    // A target in the middle of an instruction or at an undecoded byte cannot start a
    // block, so return no blocks for the function.
    if !complete || leaders.iter().any(|address| !decoded(*address)) {
        return Vec::new();
    }
    let leaders: Vec<_> = leaders.into_iter().collect();
    let mut blocks = Vec::new();

    for (index, start) in leaders.iter().copied().enumerate() {
        let limit = leaders.get(index + 1).copied().unwrap_or(function.end);
        let Some(last) = instructions[..instructions.partition_point(|i| i.address < limit)]
            .last()
            .filter(|i| start <= i.address)
        else {
            continue;
        };
        let end = last.address + last.bytes.len() as u64;
        let mut edges = Vec::new();
        let mut add = |destination, label: &str| {
            if leaders.binary_search(&destination).is_ok() {
                edges.push(Edge {
                    destination,
                    label: label.into(),
                });
            }
        };

        let flow = flows.get(&last.address).cloned().unwrap_or(Flow::Next);
        let predicated_return = matches!(flow, Flow::ConditionalReturn);
        match flow {
            Flow::Jump(target) => add(target, "jump"),
            Flow::Conditional(target) => {
                add(target, "true");
                add(end, "false");
            }
            Flow::ConditionalReturn => add(end, "false"),
            Flow::Table(table) => {
                for target in &table.targets {
                    add(*target, "case");
                }
            }
            Flow::Stop | Flow::Indirect => {}
            _ => add(end, "fallthrough"),
        }
        blocks.push(Block {
            start,
            end,
            edges,
            predicated_return,
        });
    }

    let entries: BTreeSet<u64> = program
        .inner_entries
        .range(function.start..function.end)
        .copied()
        .chain(
            program
                .seeds
                .range(function.start..function.end)
                .map(|(seed, _)| *seed),
        )
        .chain([function.start])
        .collect();
    drop_unreached_filler(&mut blocks, &entries, instructions);
    blocks
}

// Removes blocks that contain only filler and that neither an entry nor an edge reaches.
//
// Removing such a block removes its edges. The next filler block may then be unreached. The
// removal repeats until nothing changes.
fn drop_unreached_filler(
    blocks: &mut Vec<Block>,
    entries: &BTreeSet<u64>,
    instructions: &[kirin_core::program::Instruction],
) {
    let filler = |block: &Block| {
        let first = instructions.partition_point(|i| i.address < block.start);
        let last = instructions.partition_point(|i| i.address < block.end);
        instructions[first..last].iter().all(|i| i.filler)
    };
    loop {
        let reached: BTreeSet<u64> = blocks
            .iter()
            .flat_map(|block| block.edges.iter().map(|edge| edge.destination))
            .chain(entries.iter().copied())
            .collect();
        let before = blocks.len();
        blocks.retain(|block| reached.contains(&block.start) || !filler(block));
        if blocks.len() == before {
            break;
        }
    }
}
