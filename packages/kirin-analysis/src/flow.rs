//! Basic-block construction from Kuna's decoded p-code flow.

use kirin_model::program::{Block, Edge, Program};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug)]
pub enum Flow {
    Next,
    Call(u64),
    Jump(u64),
    Conditional(u64),
    Stop,

    /// A predicated return: it returns or continues to the next instruction.
    ConditionalReturn,

    /// A computed jump such as a switch dispatch; its successors are unknown.
    Indirect,

    /// A computed jump through a table whose targets are known.
    Table(std::sync::Arc<Table>),
}

/// A switch's dispatch: every target, and the runs of bytes its tables
/// occupy.
#[derive(Debug)]
pub struct Table {
    pub targets: Vec<u64>,
    pub bytes: Vec<std::ops::Range<u64>>,
}

/// Blocks cover a function's decoded instructions, which may leave gaps such
/// as literal pools no flow reaches. A function gets no blocks when its flow
/// names a successor inside it that was not decoded, except after a call (one
/// followed by data does not return) or into `data`, bytes code reads, which
/// flow reaching them only shows is dead (padding after such a call).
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

            // A call followed by bytes that are not code does not return.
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

        // A target into an instruction or an undecoded byte is not a block.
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
