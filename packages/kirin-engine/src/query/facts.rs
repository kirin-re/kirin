//! Load facts: what the loader wrote over the file, and what metadata says about the program.
//!
//! - Fixups are the slots whose loaded bytes differ from the file. For a relocatable object
//!   they are the relocations Kuna applied, found by comparing each laid-out section with its
//!   file content. Otherwise they are the slots that the image's fixup metadata names.
//! - Data pointers are the slots that pointer-relocation metadata lists.
//! - `noreturn` and `function_bodies` are what the load-time passes recorded.

use kirin_core::program::LoadFixup;
use kirin_engine_protocol::{DataPointer, LoadFacts, PointerCoverage};
use kuna_analysis::loader::kuna_dataptrs::{Coverage, data_pointers};
use kuna_analysis::loader::kuna_dynrelocs::fixup_sites;
use kuna_cli::kirin::Load;
use kuna_console::engine::ConsoleProgram;
use object::{Object, ObjectSection, ObjectSegment};

/// Returns the load facts of `prog`, which `load` loaded.
///
/// A memory map has no file metadata, so it lists no fixups or pointers.
pub fn of(prog: &ConsoleProgram, load: &Load, memory_map: bool) -> LoadFacts {
    let mut facts = LoadFacts {
        noreturn: noreturn(prog),
        function_bodies: prog.arch().kuna_function_bodies.clone(),
        ..LoadFacts::default()
    };
    if memory_map {
        return facts;
    }
    let bytes = match load.image_bytes() {
        Ok(bytes) => bytes,
        Err(error) => {
            facts.fixups_incomplete = Some(error);
            return facts;
        }
    };
    let file = match kuna_analysis::loadimage_object::parse_object(&bytes) {
        Ok(file) => file,
        Err(error) => {
            facts.fixups_incomplete = Some(error.to_string());
            return facts;
        }
    };
    if prog.kirin_object_sections().next().is_some() {
        facts.fixups = relocations(prog, &file);
    } else {
        let listed = fixup_sites(&file, &bytes);
        facts.fixups_incomplete = listed.reason.clone();
        facts.fixups = listed
            .sites
            .iter()
            .filter_map(|site| {
                let width = usize::from(site.width);
                let image = prog.read_bytes(site.vma, width)?;
                let in_file = file
                    .segments()
                    .find_map(|segment| segment.data_range(site.vma, width as u64).ok().flatten());
                // Bytes past the segment's file content load as zeroes.
                let changed =
                    in_file.map_or(image.iter().any(|&b| b != 0), |file| file != &image[..]);
                changed.then_some(LoadFixup {
                    address: site.vma,
                    bytes: image,
                })
            })
            .collect();
    }
    facts.fixups.sort_by_key(|fixup| fixup.address);

    let listed = data_pointers(&file, &bytes);
    facts.pointers = listed
        .pointers
        .iter()
        .map(|pointer| DataPointer {
            slot: pointer.slot,
            width: pointer.width,
        })
        .collect();
    facts.pointer_coverage = match listed.coverage {
        Coverage::Complete(_) => PointerCoverage::Complete,
        Coverage::Partial(_) => PointerCoverage::Partial {
            reason: listed.reason,
        },
        Coverage::Unsupported => PointerCoverage::Unsupported {
            reason: listed.reason,
        },
        Coverage::None => PointerCoverage::None,
    };
    facts
}

// Returns the runs of bytes in which each laid-out section of a relocatable object differs
// from its file content: the relocations Kuna applied.
fn relocations(prog: &ConsoleProgram, file: &object::File) -> Vec<LoadFixup> {
    let mut fixups = Vec::new();
    for (index, vma, size) in prog.kirin_object_sections() {
        let Ok(section) = file.section_by_index(object::SectionIndex(index)) else {
            continue;
        };
        // A zero-filled section such as `.bss` has no file content to differ from.
        let Ok(data) = section.data() else { continue };
        let Some(image) = prog.read_bytes(vma, size as usize) else {
            continue;
        };
        let common = data.len().min(image.len());
        let mut at = 0;
        while at < common {
            if data[at] == image[at] {
                at += 1;
                continue;
            }
            let start = at;
            while at < common && data[at] != image[at] {
                at += 1;
            }
            fixups.push(LoadFixup {
                address: vma + start as u64,
                bytes: image[start..at].to_vec(),
            });
        }
    }
    fixups
}

fn noreturn(prog: &ConsoleProgram) -> Vec<u64> {
    let symbols = &prog.arch().symboltab;
    let mut starts: Vec<u64> = prog
        .function_entries()
        .filter(|(_, address)| symbols.function_is_no_return_across_scopes(address))
        .map(|(_, address)| address.get_offset())
        .collect();
    starts.sort_unstable();
    starts.dedup();
    starts
}
