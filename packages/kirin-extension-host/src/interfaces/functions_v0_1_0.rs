//! Adapter for `kirin:extension/functions@0.1.0`.

use crate::{
    State,
    interfaces::{common_v0_1_0::error_of, unexpected},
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

    fn signature(&mut self, entry: u64) -> wasmtime::Result<Option<String>> {
        match self.call(Call::Functions(proto::Call::Signature(entry)))? {
            Return::Functions(proto::Return::Signature(sig)) => Ok(sig),
            other => Err(unexpected(other)),
        }
    }

    fn is_noreturn(&mut self, entry: u64) -> wasmtime::Result<Option<bool>> {
        match self.call(Call::Functions(proto::Call::IsNoreturn(entry)))? {
            Return::Functions(proto::Return::IsNoreturn(nr)) => Ok(nr),
            other => Err(unexpected(other)),
        }
    }

    fn callers(&mut self, entry: u64) -> wasmtime::Result<Vec<u64>> {
        match self.call(Call::Functions(proto::Call::Callers(entry)))? {
            Return::Functions(proto::Return::Addresses(addrs)) => Ok(addrs),
            other => Err(unexpected(other)),
        }
    }

    fn callees(&mut self, entry: u64) -> wasmtime::Result<Vec<u64>> {
        match self.call(Call::Functions(proto::Call::Callees(entry)))? {
            Return::Functions(proto::Return::Addresses(addrs)) => Ok(addrs),
            other => Err(unexpected(other)),
        }
    }

    fn create_function(
        &mut self,
        entry: u64,
        end: Option<u64>,
        name: Option<String>,
    ) -> wasmtime::Result<Result<(), common::Error>> {
        match self.call(Call::Functions(proto::Call::CreateFunction {
            entry,
            end,
            name,
        }))? {
            Return::Functions(proto::Return::Edited(res)) => Ok(res.map_err(error_of)),
            other => Err(unexpected(other)),
        }
    }

    fn delete_function(&mut self, entry: u64) -> wasmtime::Result<Result<(), common::Error>> {
        match self.call(Call::Functions(proto::Call::DeleteFunction(entry)))? {
            Return::Functions(proto::Return::Edited(res)) => Ok(res.map_err(error_of)),
            other => Err(unexpected(other)),
        }
    }

    fn set_signature(
        &mut self,
        entry: u64,
        prototype: String,
    ) -> wasmtime::Result<Result<(), common::Error>> {
        match self.call(Call::Functions(proto::Call::SetSignature {
            entry,
            prototype,
        }))? {
            Return::Functions(proto::Return::Edited(res)) => Ok(res.map_err(error_of)),
            other => Err(unexpected(other)),
        }
    }

    fn set_noreturn(
        &mut self,
        entry: u64,
        noreturn: bool,
    ) -> wasmtime::Result<Result<(), common::Error>> {
        match self.call(Call::Functions(proto::Call::SetNoreturn {
            entry,
            noreturn,
        }))? {
            Return::Functions(proto::Return::Edited(res)) => Ok(res.map_err(error_of)),
            other => Err(unexpected(other)),
        }
    }
}
