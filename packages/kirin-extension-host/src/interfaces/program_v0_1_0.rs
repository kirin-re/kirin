//! Adapter for `kirin:extension/program@0.1.0`.

use crate::{
    State,
    interfaces::{common_v0_1_0::error_of, unexpected},
    worlds::v0_1_0::kirin::extension::{common, program},
};
use kirin_extension_protocol::{Call, Return, program as proto};

impl program::Host for State {
    fn info(&mut self) -> wasmtime::Result<program::ProgramInfo> {
        match self.call(Call::Program(proto::Call::Info))? {
            Return::Program(proto::Return::Info(info)) => Ok(program::ProgramInfo {
                name: info.name,
                architecture: info.architecture,
                language: info.language,
                pointer_size: info.pointer_size,
                big_endian: info.big_endian,
                entry: info.entry,
            }),
            other => Err(unexpected(other)),
        }
    }

    fn regions(&mut self) -> wasmtime::Result<Vec<program::Region>> {
        match self.call(Call::Program(proto::Call::Regions))? {
            Return::Program(proto::Return::Regions(regions)) => Ok(regions
                .into_iter()
                .map(|region| program::Region {
                    name: region.name,
                    range: common::AddressRange {
                        start: region.range.start,
                        end: region.range.end,
                    },
                    readable: region.readable,
                    writable: region.writable,
                    executable: region.executable,
                })
                .collect()),
            other => Err(unexpected(other)),
        }
    }

    fn read_bytes(
        &mut self,
        range: common::AddressRange,
    ) -> wasmtime::Result<Result<Vec<u8>, common::Error>> {
        match self.call(Call::Program(proto::Call::ReadBytes(
            range.start..range.end,
        )))? {
            Return::Program(proto::Return::Bytes(bytes)) => Ok(bytes.map_err(error_of)),
            other => Err(unexpected(other)),
        }
    }

    fn name(&mut self, address: u64) -> wasmtime::Result<Option<String>> {
        match self.call(Call::Program(proto::Call::Name(address)))? {
            Return::Program(proto::Return::Name(text)) => Ok(text),
            other => Err(unexpected(other)),
        }
    }
}
