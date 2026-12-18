//! Service for the `program` extension API interface.

use crate::extensions::session::{PAGE, Session};
use kirin_core::linkage::SymbolKind as CoreSymbolKind;
use kirin_extension_protocol::{
    CallError,
    program::{
        Call, Export, Import, PeripheralRegister, ProgramInfo, Region, Return, StringItem,
        SymbolKind,
    },
};
use std::collections::HashMap;

/// Longest range that one `ReadBytes` call reads.
const MOST_BYTES: u64 = 16 << 20;

fn map_symbol_kind(kind: CoreSymbolKind) -> SymbolKind {
    match kind {
        CoreSymbolKind::Function => SymbolKind::Function,
        CoreSymbolKind::Data => SymbolKind::Data,
        CoreSymbolKind::Unknown => SymbolKind::Unknown,
    }
}

impl Session<'_> {
    pub(crate) fn answer_program(&mut self, call: Call) -> Return {
        let program = self.program;
        match call {
            Call::Info => Return::Info(ProgramInfo {
                name: program.name.clone(),
                architecture: program.architecture.clone(),
                language: program.language.clone(),
                pointer_size: program.layout.pointer_bytes,
                big_endian: program.layout.big_endian,
                entry: program.entry,
            }),
            Call::Regions => Return::Regions(
                program
                    .regions
                    .iter()
                    .map(|region| Region {
                        name: region.name.clone(),
                        range: region.start..region.start.saturating_add(region.length),
                        readable: region.readable,
                        writable: region.writable,
                        executable: region.executable,
                    })
                    .collect(),
            ),
            Call::ReadBytes(range) => Return::Bytes(if range.end < range.start {
                Err(CallError::Invalid(tr!("extension-range-reversed")))
            } else if range.end - range.start > MOST_BYTES {
                Err(CallError::Invalid(tr!("extension-range-too-long")))
            } else {
                program
                    .read(range)
                    .ok_or_else(|| CallError::Invalid(tr!("address-not-mapped-here")))
            }),
            Call::Name(address) => Return::Name(self.name(address)),
            Call::Imports => {
                let resolved = crate::linkage::resolve(program);
                let by_index: HashMap<usize, u64> = resolved
                    .imports
                    .into_iter()
                    .map(|r| (r.import, r.address))
                    .collect();
                let imports = program
                    .linkage
                    .imports
                    .iter()
                    .enumerate()
                    .map(|(index, imp)| Import {
                        name: imp.name.clone(),
                        demangled: imp.demangled.clone(),
                        library: imp.library.clone(),
                        kind: map_symbol_kind(imp.kind),
                        address: by_index.get(&index).copied().or(imp.address),
                        slot: imp.slot,
                        stub: imp.stub,
                    })
                    .collect();
                Return::Imports(imports)
            }
            Call::Exports => {
                let exports = program
                    .linkage
                    .exports
                    .iter()
                    .map(|exp| Export {
                        name: exp.name.clone(),
                        demangled: exp.demangled.clone(),
                        address: exp.address,
                        kind: map_symbol_kind(exp.kind),
                    })
                    .collect();
                Return::Exports(exports)
            }
            Call::Strings { start, limit } => {
                let rows = crate::strings::rows(program, self.references, Some(self.knowledge));
                let pos = rows.partition_point(|r| r.address < start);
                let items = rows[pos..]
                    .iter()
                    .take(limit.min(PAGE) as usize)
                    .map(|row| StringItem {
                        address: row.address,
                        length: row.length,
                        encoding: row.encoding_label().to_owned(),
                        text: row.text.clone(),
                        label: row.label.clone(),
                        region: row.region.clone(),
                        references: row.references.min(u32::MAX as usize) as u32,
                    })
                    .collect();
                Return::Strings(items)
            }
            Call::Peripherals => {
                let items = program
                    .peripheral_registers
                    .iter()
                    .map(|reg| PeripheralRegister {
                        name: reg.name.clone(),
                        address: reg.address,
                        size: reg.size,
                    })
                    .collect();
                Return::Peripherals(items)
            }
        }
    }
}
