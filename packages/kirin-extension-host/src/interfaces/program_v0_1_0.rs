//! Adapter for `kirin:extension/program@0.1.0`.

use crate::{
    State,
    interfaces::{common_v0_1_0::error_of, unexpected},
    worlds::v0_1_0::kirin::extension::{common, program},
};
use kirin_extension_protocol::{Call, Return, program as proto};

fn symbol_kind_from_proto(kind: proto::SymbolKind) -> program::SymbolKind {
    match kind {
        proto::SymbolKind::Function => program::SymbolKind::Function,
        proto::SymbolKind::Data => program::SymbolKind::Data,
        proto::SymbolKind::Unknown => program::SymbolKind::Unknown,
    }
}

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

    fn imports(&mut self) -> wasmtime::Result<Vec<program::ImportSymbol>> {
        match self.call(Call::Program(proto::Call::Imports))? {
            Return::Program(proto::Return::Imports(items)) => Ok(items
                .into_iter()
                .map(|item| program::ImportSymbol {
                    name: item.name,
                    demangled: item.demangled,
                    library: item.library,
                    kind: symbol_kind_from_proto(item.kind),
                    address: item.address,
                    slot: item.slot,
                    stub: item.stub,
                })
                .collect()),
            other => Err(unexpected(other)),
        }
    }

    fn exports(&mut self) -> wasmtime::Result<Vec<program::ExportSymbol>> {
        match self.call(Call::Program(proto::Call::Exports))? {
            Return::Program(proto::Return::Exports(items)) => Ok(items
                .into_iter()
                .map(|item| program::ExportSymbol {
                    name: item.name,
                    demangled: item.demangled,
                    address: item.address,
                    kind: symbol_kind_from_proto(item.kind),
                })
                .collect()),
            other => Err(unexpected(other)),
        }
    }

    fn strings(&mut self, start: u64, limit: u32) -> wasmtime::Result<Vec<program::StringItem>> {
        match self.call(Call::Program(proto::Call::Strings { start, limit }))? {
            Return::Program(proto::Return::Strings(items)) => Ok(items
                .into_iter()
                .map(|item| program::StringItem {
                    address: item.address,
                    length: item.length,
                    encoding: item.encoding,
                    text: item.text,
                    label: item.label,
                    region: item.region,
                    references: item.references,
                })
                .collect()),
            other => Err(unexpected(other)),
        }
    }

    fn peripherals(&mut self) -> wasmtime::Result<Vec<program::PeripheralRegister>> {
        match self.call(Call::Program(proto::Call::Peripherals))? {
            Return::Program(proto::Return::Peripherals(items)) => Ok(items
                .into_iter()
                .map(|item| program::PeripheralRegister {
                    name: item.name,
                    address: item.address,
                    size: item.size,
                })
                .collect()),
            other => Err(unexpected(other)),
        }
    }
}
