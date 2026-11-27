//! Build basic blocks only from Kuna's decoded p-code flow operations.
use kirin_domain::program::{Block, Edge, Program};
use std::collections::{BTreeMap, BTreeSet};
#[derive(Clone, Copy)]
pub enum Flow {
    Next,
    Call(u64),
    Jump(u64),
    Conditional(u64),
    Stop,
    Unknown,
}
pub fn blocks(program: &mut Program, flows: &BTreeMap<u64, Flow>) {
    for function in &mut program.functions {
        let start = program
            .instructions
            .partition_point(|i| i.address < function.start);
        let end = program
            .instructions
            .partition_point(|i| i.address < function.end);
        let instructions = &program.instructions[start..end];
        if instructions
            .iter()
            .any(|i| matches!(flows.get(&i.address), Some(Flow::Unknown)))
        {
            continue;
        }
        let mut cursor = function.start;
        let contiguous = instructions.iter().all(|i| {
            let valid = i.address == cursor;
            cursor = i.address + i.bytes.len() as u64;
            valid
        });
        if !contiguous || cursor != function.end {
            continue;
        }
        let mut leaders = BTreeSet::from([function.start]);
        for instruction in instructions {
            let next = instruction.address + instruction.bytes.len() as u64;
            match flows
                .get(&instruction.address)
                .copied()
                .unwrap_or(Flow::Next)
            {
                Flow::Jump(target) | Flow::Conditional(target) => {
                    if function.start <= target && target < function.end {
                        leaders.insert(target);
                    }
                    if next < function.end {
                        leaders.insert(next);
                    }
                }
                Flow::Stop if next < function.end => {
                    leaders.insert(next);
                }
                _ => {}
            }
        }
        // A target into an instruction is not a valid block boundary.
        if leaders
            .iter()
            .any(|address| !instructions.iter().any(|i| i.address == *address))
        {
            continue;
        }
        let leaders: Vec<_> = leaders.into_iter().collect();
        for (index, start) in leaders.iter().copied().enumerate() {
            let end = leaders.get(index + 1).copied().unwrap_or(function.end);
            let Some(last) = instructions
                .iter()
                .rev()
                .find(|i| start <= i.address && i.address < end)
            else {
                continue;
            };
            let mut edges = Vec::new();
            let mut add = |destination, label: &str| {
                if leaders.contains(&destination) {
                    edges.push(Edge {
                        destination,
                        label: label.into(),
                    });
                }
            };
            match flows.get(&last.address).copied().unwrap_or(Flow::Next) {
                Flow::Jump(target) => add(target, "jump"),
                Flow::Conditional(target) => {
                    add(target, "true");
                    add(end, "false");
                }
                Flow::Stop => {}
                _ => add(end, "fallthrough"),
            }
            function.blocks.push(Block { start, end, edges });
        }
    }
}
