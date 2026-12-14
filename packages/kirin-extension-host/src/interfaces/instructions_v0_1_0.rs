//! Adapter for `kirin:extension/instructions@0.1.0`.

use crate::{State, interfaces::unexpected, worlds::v0_1_0::kirin::extension::instructions};
use kirin_extension_protocol::{Call, Return, instructions as proto};

fn instruction_of(instruction: proto::Instruction) -> instructions::Instruction {
    instructions::Instruction {
        address: instruction.address,
        bytes: instruction.bytes,
        mnemonic: instruction.mnemonic,
        operands: instruction.operands,
    }
}

impl instructions::Host for State {
    fn instructions(
        &mut self,
        start: u64,
        limit: u32,
    ) -> wasmtime::Result<Vec<instructions::Instruction>> {
        match self.call(Call::Instructions(proto::Call::Instructions {
            start,
            limit,
        }))? {
            Return::Instructions(proto::Return::Instructions(instructions)) => {
                Ok(instructions.into_iter().map(instruction_of).collect())
            }
            other => Err(unexpected(other)),
        }
    }

    fn function_instructions(
        &mut self,
        entry: u64,
        start: u64,
        limit: u32,
    ) -> wasmtime::Result<Vec<instructions::Instruction>> {
        match self.call(Call::Instructions(proto::Call::FunctionInstructions {
            entry,
            start,
            limit,
        }))? {
            Return::Instructions(proto::Return::Instructions(instructions)) => {
                Ok(instructions.into_iter().map(instruction_of).collect())
            }
            other => Err(unexpected(other)),
        }
    }
}
