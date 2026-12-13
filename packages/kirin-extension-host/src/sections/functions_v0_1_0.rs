//! Adapter for `kirin:extension/functions@0.1.0`.

use crate::{
    State,
    sections::unexpected,
    worlds::v0_1_0::kirin::extension::{common, functions},
};
use kirin_extension_protocol::{Call, Return, functions as proto};

fn function_of(function: proto::Function) -> functions::Function {
    functions::Function {
        entry: function.entry,
        name: function.name,
        extent: common::AddressRange {
            start: function.extent.start,
            end: function.extent.end,
        },
        noreturn: function.noreturn,
    }
}

impl functions::Host for State {
    fn functions(&mut self, start: u64, limit: u32) -> wasmtime::Result<Vec<functions::Function>> {
        match self.call(Call::Functions(proto::Call::Functions { start, limit }))? {
            Return::Functions(proto::Return::Functions(functions)) => {
                Ok(functions.into_iter().map(function_of).collect())
            }
            other => Err(unexpected(other)),
        }
    }

    fn function_at(&mut self, address: u64) -> wasmtime::Result<Option<functions::Function>> {
        match self.call(Call::Functions(proto::Call::FunctionAt(address)))? {
            Return::Functions(proto::Return::Function(function)) => Ok(function.map(function_of)),
            other => Err(unexpected(other)),
        }
    }

    fn function_blocks(&mut self, entry: u64) -> wasmtime::Result<Vec<common::AddressRange>> {
        match self.call(Call::Functions(proto::Call::FunctionBlocks(entry)))? {
            Return::Functions(proto::Return::Blocks(blocks)) => Ok(blocks
                .into_iter()
                .map(|range| common::AddressRange {
                    start: range.start,
                    end: range.end,
                })
                .collect()),
            other => Err(unexpected(other)),
        }
    }
}
