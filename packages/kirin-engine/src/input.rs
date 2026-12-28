//! Loading a protocol input through Kuna's command-line loader.
//!
//! The input is converted to the flags that `kuna decompile` would take, so a program loads here
//! exactly as Kuna's own commands load it. A memory map is staged in place of the file.

use kirin_engine_protocol::{Backing, Input, MemoryMap};
use kuna_cli::kirin::Load;
use kuna_console::engine::{ArmIsa, LoadEntry, LoadMap, LoadRegion};
use std::io::{Read, Seek, SeekFrom};
use std::sync::Arc;

/// Builds a Kuna [`Load`] from `input`.
///
/// # Errors
///
/// Returns the parser's error if Kuna rejects an option, or an error if a memory map region
/// cannot be read.
pub fn load(input: &Input) -> Result<Load, String> {
    parse(input, arguments(input))
}

/// Builds a Kuna [`Load`] for `input` from `argv`.
///
/// `argv` contains the flags from [`arguments`] plus any flags added by the calling command.
///
/// # Errors
///
/// Returns the parser's error if Kuna rejects a flag, or an error if a memory map region
/// cannot be read.
pub fn parse(input: &Input, argv: Vec<String>) -> Result<Load, String> {
    let load = Load::parse(&argv)?;
    match &input.memory_map {
        Some(map) => {
            Ok(load.with_memory_map(memory_map(map, input.isa.as_deref(), &input.functions)?))
        }
        None => Ok(load),
    }
}

/// Returns the `kuna decompile` flags that load `input`, with the file first.
pub fn arguments(input: &Input) -> Vec<String> {
    let mut argv = vec![input.file.to_string_lossy().into_owned()];
    if let Some(member) = &input.member {
        argv.extend(["--member".into(), member.clone()]);
    }
    if let Some(isa) = &input.isa {
        argv.extend(["--isa".into(), isa.clone()]);
    }
    if let Some(mode) = &input.mode {
        argv.extend(["--mode".into(), mode.clone()]);
    }
    for (name, value) in &input.options {
        argv.extend(["--option".into(), name.clone(), value.clone()]);
    }
    for start in &input.functions {
        argv.extend(["--define-function".into(), format!("0x{start:x}")]);
    }
    argv
}

// Kuna reads the ARM/Thumb mode of a memory-map load from the map, not from `--isa`.
fn memory_map(
    map: &MemoryMap,
    isa: Option<&str>,
    functions: &[u64],
) -> Result<kuna_cli::kirin::MemoryMap, String> {
    let isa = isa.map(ArmIsa::parse).transpose()?.flatten();
    let mut load = LoadMap::new();
    for region in &map.regions {
        let loaded = match &region.backing {
            Backing::File {
                path,
                offset,
                length,
            } => LoadRegion::bytes(region.address, file_bytes(path, *offset, *length)?),
            Backing::Zero { length, volatile } => {
                LoadRegion::zero_filled(region.address, *length).volatile(*volatile)
            }
        };
        load = load.region(loaded.writable(region.write).executable(region.execute));
    }
    // Kuna needs an entry to load a map. Without declared functions, the start of the first
    // executable region is used as that entry. The load drops it again so that nothing is
    // discovered.
    let view = functions.is_empty();
    let entries: Vec<u64> = if view {
        let code = map.regions.iter().find(|region| region.execute);
        code.map(|region| region.address).into_iter().collect()
    } else {
        functions.to_vec()
    };
    for entry in entries {
        load = load.entry(LoadEntry::new(entry));
    }
    Ok(kuna_cli::kirin::MemoryMap {
        map: load,
        target: map.target.clone(),
        isa,
        view,
    })
}

pub(crate) fn file_bytes(
    path: &std::path::Path,
    offset: u64,
    length: u64,
) -> Result<Arc<[u8]>, String> {
    let fail = |e: std::io::Error| format!("{} at 0x{offset:x}+0x{length:x}: {e}", path.display());
    let size =
        usize::try_from(length).map_err(|_| format!("{}: region too large", path.display()))?;
    let mut file = std::fs::File::open(path).map_err(fail)?;
    file.seek(SeekFrom::Start(offset)).map_err(fail)?;
    let mut bytes = vec![0; size];
    file.read_exact(&mut bytes).map_err(fail)?;
    Ok(bytes.into())
}
