//! Service for the `program` extension API interface.

use crate::extensions::session::Session;
use kirin_extension_protocol::{
    CallError,
    program::{Call, ProgramInfo, Region, Return},
};

/// Longest range that one `ReadBytes` call reads.
const MOST_BYTES: u64 = 16 << 20;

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
        }
    }
}
