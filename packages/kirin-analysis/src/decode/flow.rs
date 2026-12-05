//! Builds basic blocks from the control flow of decoded p-code.

use kirin_core::program::{Block, Edge, Program};
use std::collections::{BTreeMap, BTreeSet};

/// Way control leaves a decoded instruction.
#[derive(Clone, Debug)]
pub enum Flow {
    Next,
    Call(u64),
    Jump(u64),
    Conditional(u64),
    Stop,

    /// Predicated return that either returns or continues to the next instruction.
    ConditionalReturn,

    /// Computed jump with unknown successors, such as an unresolved switch dispatch.
    Indirect,

    /// Computed jump through a table whose targets are known.
    Table(std::sync::Arc<Table>),
}

/// Resolved switch dispatch.
#[derive(Debug)]
pub struct Table {
    /// Every target of the dispatch.
    pub targets: Vec<u64>,

    /// Byte ranges occupied by the dispatch tables.
    pub bytes: Vec<std::ops::Range<u64>>,
}

/// Builds the basic blocks of every function in `program` from `flows`.
///
/// Blocks cover the decoded instructions of a function, which may leave gaps such as
/// literal pools that no flow reaches. A function gets no blocks when its flow falls
/// through to an undecoded address inside it, with two exceptions:
///
/// - After a call, since a call followed by data does not return.
/// - Into `data`, a map from start to end of bytes that code reads. Flow reaching such
///   bytes only shows that the path is dead, such as padding after a call that does not
///   return.
pub fn blocks(program: &mut Program, flows: &BTreeMap<u64, Flow>, data: &BTreeMap<u64, u64>) {
    for function in &mut program.functions {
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
            continue;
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
            let into_data = data
                .range(..=next)
                .next_back()
                .is_some_and(|(_, end)| *end > next);

            if falls_through && inside(next) && !decoded(next) && !into_data {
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
                Flow::Jump(_) | Flow::Conditional(_) | Flow::Stop | Flow::Indirect | Flow::Table(_)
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
        // block, so the function gets no blocks.
        if !complete || leaders.iter().any(|address| !decoded(*address)) {
            continue;
        }
        let leaders: Vec<_> = leaders.into_iter().collect();

        for (index, start) in leaders.iter().copied().enumerate() {
            let limit = leaders.get(index + 1).copied().unwrap_or(function.end);
            let Some(last) = instructions
                .iter()
                .rev()
                .find(|i| start <= i.address && i.address < limit)
            else {
                continue;
            };
            let end = last.address + last.bytes.len() as u64;
            let mut edges = Vec::new();
            let mut add = |destination, label: &str| {
                if leaders.contains(&destination) {
                    edges.push(Edge {
                        destination,
                        label: label.into(),
                    });
                }
            };

            match flows.get(&last.address).cloned().unwrap_or(Flow::Next) {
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
            function.blocks.push(Block { start, end, edges });
        }
    }
}
