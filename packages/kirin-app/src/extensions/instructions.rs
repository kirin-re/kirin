//! Service for the `instructions` extension API interface.

use crate::extensions::{
    functions::function_block_ranges,
    session::{PAGE, Session},
};
use kirin_extension_protocol::instructions::{Call, Instruction, Return};

impl Session<'_> {
    pub(crate) fn answer_instructions(&mut self, call: Call) -> Return {
        let instructions = &self.program.instructions;
        match call {
            Call::Instructions { start, limit } => {
                let first = instructions.partition_point(|i| i.address < start);
                Return::Instructions(
                    instructions[first..]
                        .iter()
                        .take(limit.min(PAGE) as usize)
                        .map(instruction_of)
                        .collect(),
                )
            }
            Call::FunctionInstructions {
                entry,
                start,
                limit,
            } => {
                let Some(function) = self.program.functions.starting_at(entry) else {
                    return Return::Instructions(Vec::new());
                };
                let cap = limit.min(PAGE) as usize;
                let mut page = Vec::new();
                for range in function_block_ranges(function) {
                    if page.len() >= cap {
                        break;
                    }
                    if range.end <= start {
                        continue;
                    }
                    let from = range.start.max(start);
                    let first = instructions.partition_point(|i| i.address < from);
                    for instruction in &instructions[first..] {
                        if instruction.address >= range.end || page.len() >= cap {
                            break;
                        }
                        page.push(instruction_of(instruction));
                    }
                }
                Return::Instructions(page)
            }
        }
    }
}

fn instruction_of(instruction: &kirin_core::program::Instruction) -> Instruction {
    Instruction {
        address: instruction.address,
        bytes: instruction.bytes.as_slice().to_vec(),
        mnemonic: instruction.mnemonic.to_string(),
        operands: instruction.operands.to_string(),
    }
}
