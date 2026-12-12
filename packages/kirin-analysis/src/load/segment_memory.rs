//! Virtual memory of program segments.
//!
//! The loader maps the segments of a program and their sections into virtual memory.
//!
//! For ELF, these are the `PT_LOAD` segments and the allocated sections. For Mach-O, they are the
//! segments and their sections. A view that maps other file bytes than the primary mapping is
//! stored as an overlay.

use crate::{Error, Result};
use kirin_core::bytes::Bytes;
use kirin_core::program::{MemoryBlock, MemoryOverlay, Region};
use object::{Object, ObjectSection, ObjectSegment, SectionFlags, SegmentFlags};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Permissions {
    read: bool,
    write: bool,
    execute: bool,
}

#[derive(Clone, Debug)]
struct Mapping {
    name: String,
    start: u64,
    end: u64,
    file_offset: u64,
    file_size: u64,
    permissions: Permissions,
    segment: bool,

    /// If true, the permissions of the segment are narrowed to those of this mapping.
    ///
    /// This is true for sections. For example, Mach-O `__cstring` in an executable `__TEXT` and ELF
    /// `.rodata` in an executable `PT_LOAD` are not executable.
    narrows: bool,
}

impl Mapping {
    fn file_at(&self, address: u64) -> Option<u64> {
        (address - self.start < self.file_size).then(|| self.file_offset + address - self.start)
    }
}

#[derive(Clone)]
struct Piece {
    owner: usize,
    start: u64,
    end: u64,
    file_offset: u64,
    file_size: u64,
    permissions: Permissions,
}

fn invalid(message: impl Into<String>) -> Error {
    Error::Unsupported(message.into())
}

//
// MARK: Formats
//
/// Maps the `PT_LOAD` segments and allocated sections of an ELF image.
///
/// Returns the primary regions and memory. Views that conflict with the primary mapping are
/// returned as overlays.
pub(crate) fn elf(
    object: &object::File<'_>,
    bytes: &Bytes,
) -> Result<(Vec<Region>, Vec<MemoryBlock>, Vec<MemoryOverlay>)> {
    let mut mappings = Vec::new();

    for (index, segment) in object.segments().enumerate() {
        if segment.size() == 0 {
            continue;
        }
        let SegmentFlags::Elf { p_flags } = segment.flags() else {
            continue;
        };
        let (file_offset, file_size) = segment.file_range();
        mappings.push(Mapping {
            name: format!("Segment {index}"),
            start: segment.address(),
            end: segment
                .address()
                .checked_add(segment.size())
                .ok_or_else(|| invalid("ELF segment address overflow"))?,
            file_offset,
            file_size,
            permissions: Permissions {
                read: p_flags & object::elf::PF_R != 0,
                write: p_flags & object::elf::PF_W != 0,
                execute: p_flags & object::elf::PF_X != 0,
            },
            segment: true,
            narrows: false,
        });
    }

    if mappings.is_empty() {
        return Err(invalid(
            "ELF has no load segments; relocatable object loading is not supported",
        ));
    }

    for section in object.sections() {
        let SectionFlags::Elf { sh_flags } = section.flags() else {
            continue;
        };
        if section.size() == 0 || sh_flags & u64::from(object::elf::SHF_ALLOC) == 0 {
            continue;
        }
        if sh_flags & u64::from(object::elf::SHF_COMPRESSED) != 0 {
            return Err(invalid(
                "Compressed allocated ELF sections are not supported",
            ));
        }
        let (file_offset, file_size) = section.file_range().unwrap_or((0, 0));
        mappings.push(Mapping {
            name: section
                .name()
                .map_err(|e| invalid(format!("Invalid ELF section name: {e}")))?
                .to_owned(),
            start: section.address(),
            end: section
                .address()
                .checked_add(section.size())
                .ok_or_else(|| invalid("ELF section address overflow"))?,
            file_offset,
            file_size,
            permissions: Permissions {
                read: true,
                write: sh_flags & u64::from(object::elf::SHF_WRITE) != 0,
                execute: sh_flags & u64::from(object::elf::SHF_EXECINSTR) != 0,
            },
            segment: false,
            narrows: true,
        });
    }

    resolve_mappings(&mappings, bytes, "elf")
}

/// Maps the segments of a Mach-O image, split at their sections.
///
/// Sections are executable only when they contain instructions, so strings and constants in
/// `__TEXT` are not executable.
pub(crate) fn macho(
    object: &object::File<'_>,
    bytes: &Bytes,
) -> Result<(Vec<Region>, Vec<MemoryBlock>, Vec<MemoryOverlay>)> {
    use object::macho;
    let mut mappings = Vec::new();

    for (index, segment) in object.segments().enumerate() {
        let SegmentFlags::MachO { initprot, .. } = segment.flags() else {
            continue;
        };

        // The reserved page zero has no access and no content.
        if segment.size() == 0 || initprot == 0 {
            continue;
        }
        let (file_offset, file_size) = segment.file_range();
        mappings.push(Mapping {
            name: segment
                .name()
                .ok()
                .flatten()
                .filter(|name| !name.is_empty())
                .map_or_else(|| format!("Segment {index}"), str::to_owned),
            start: segment.address(),
            end: segment
                .address()
                .checked_add(segment.size())
                .ok_or_else(|| invalid("Mach-O segment address overflow"))?,
            file_offset,
            file_size: file_size.min(segment.size()),
            permissions: Permissions {
                read: initprot & macho::VM_PROT_READ != 0,
                write: initprot & macho::VM_PROT_WRITE != 0,
                execute: initprot & macho::VM_PROT_EXECUTE != 0,
            },
            segment: true,
            narrows: false,
        });
    }

    if mappings.is_empty() {
        return Err(invalid("This Mach-O image has no mapped segments"));
    }

    for section in object.sections() {
        let SectionFlags::MachO { flags } = section.flags() else {
            continue;
        };
        if section.size() == 0 {
            continue;
        }
        let zero_fill = matches!(
            flags & macho::SECTION_TYPE,
            macho::S_ZEROFILL | macho::S_GB_ZEROFILL | macho::S_THREAD_LOCAL_ZEROFILL
        );
        let (file_offset, file_size) = match section.file_range() {
            Some(range) if !zero_fill => range,
            _ => (0, 0),
        };
        let instructions =
            flags & (macho::S_ATTR_PURE_INSTRUCTIONS | macho::S_ATTR_SOME_INSTRUCTIONS) != 0;
        mappings.push(Mapping {
            name: section
                .name()
                .map_err(|e| invalid(format!("Invalid Mach-O section name: {e}")))?
                .to_owned(),
            start: section.address(),
            end: section
                .address()
                .checked_add(section.size())
                .ok_or_else(|| invalid("Mach-O section address overflow"))?,
            file_offset,
            file_size,
            permissions: Permissions {
                read: true,
                write: true,
                execute: instructions,
            },
            segment: false,
            narrows: true,
        });
    }

    resolve_mappings(&mappings, bytes, "macho")
}

//
// MARK: Resolution
//

fn resolve_mappings(
    mappings: &[Mapping],
    bytes: &Bytes,
    format: &str,
) -> Result<(Vec<Region>, Vec<MemoryBlock>, Vec<MemoryOverlay>)> {
    // The sweep visits each mapping start, end, and initialized-tail boundary. Its work grows
    // with the number of mappings and overlaps, not with the size of the address space.
    let mut events: BTreeMap<u64, Vec<(usize, bool)>> = BTreeMap::new();

    for (index, mapping) in mappings.iter().enumerate() {
        if mapping.end <= mapping.start || mapping.file_size > mapping.end - mapping.start {
            return Err(invalid(format!("Invalid {format} mapping size")));
        }
        if mapping.file_size > 0
            && mapping
                .file_offset
                .checked_add(mapping.file_size)
                .is_none_or(|end| end > bytes.len() as u64)
        {
            return Err(invalid(format!(
                "Mapping {} extends beyond the input file",
                mapping.name
            )));
        }
        events.entry(mapping.start).or_default().push((index, true));
        events.entry(mapping.end).or_default().push((index, false));

        if mapping.file_size > 0 && mapping.file_size < mapping.end - mapping.start {
            events.entry(mapping.start + mapping.file_size).or_default();
        }
    }
    let mut segments = BTreeSet::new();
    let mut sections = BTreeSet::new();
    let mut primary = Vec::new();
    let mut alternatives: BTreeMap<usize, Vec<Piece>> = BTreeMap::new();
    let mut events = events.into_iter().peekable();

    while let Some((start, changes)) = events.next() {
        for (index, add) in changes {
            let active = if mappings[index].segment {
                &mut segments
            } else {
                &mut sections
            };
            if add {
                active.insert(index);
            } else {
                active.remove(&index);
            }
        }

        let Some(&(end, _)) = events.peek() else {
            break;
        };

        let Some(&backing) = segments.last() else {
            // No segment contains this range, so only sections map it. Those views are stored as
            // overlays, not as part of the primary mapping.
            let mut seen = BTreeSet::new();

            for &index in sections.iter().rev() {
                let mapping = &mappings[index];
                if seen.insert(mapping.file_at(start)) {
                    push_piece(
                        alternatives.entry(index).or_default(),
                        Piece {
                            owner: index,
                            start,
                            end,
                            file_offset: mapping
                                .file_at(start)
                                .unwrap_or(mapping.file_offset + mapping.file_size),
                            file_size: if mapping.file_at(start).is_some() {
                                end - start
                            } else {
                                0
                            },
                            permissions: mapping.permissions,
                        },
                    );
                }
            }
            continue;
        };
        let backing_map = &mappings[backing];
        let file_at = backing_map.file_at(start);

        // The owner of this range is a section only if that section maps the same file bytes as the
        // segment. Other views are stored as overlays and never replace the primary bytes.
        let owner = sections
            .iter()
            .rev()
            .find(|&&index| mappings[index].file_at(start) == file_at)
            .copied()
            .unwrap_or(backing);
        let piece = |owner, mapping: &Mapping, permissions| Piece {
            owner,
            start,
            end,
            file_offset: mapping
                .file_at(start)
                .unwrap_or(mapping.file_offset + mapping.file_size),
            file_size: if mapping.file_at(start).is_some() {
                end - start
            } else {
                0
            },
            permissions,
        };
        push_piece(
            &mut primary,
            piece(
                owner,
                backing_map,
                narrowed(backing_map.permissions, &mappings[owner]),
            ),
        );
        let mut seen = BTreeSet::from([file_at]);

        for &index in sections.iter().rev().chain(segments.iter().rev()) {
            if seen.insert(mappings[index].file_at(start)) {
                push_piece(
                    alternatives.entry(index).or_default(),
                    piece(
                        index,
                        &mappings[index],
                        if mappings[index].segment {
                            mappings[index].permissions
                        } else {
                            narrowed(backing_map.permissions, &mappings[index])
                        },
                    ),
                );
            }
        }
    }
    let (regions, memory) = materialize(&primary, mappings, bytes);
    let overlays = alternatives
        .into_iter()
        .map(|(index, pieces)| {
            let (regions, memory) = materialize(&pieces, mappings, bytes);
            MemoryOverlay {
                name: mappings[index].name.clone(),
                address_space: format!("{format}.overlay.{index}"),
                regions,
                memory,
            }
        })
        .collect();

    Ok((regions, memory, overlays))
}

// Returns the permissions of `segment`. If `owner.narrows` is true, they are narrowed to the
// permissions of `owner`.
fn narrowed(segment: Permissions, owner: &Mapping) -> Permissions {
    if !owner.narrows {
        return segment;
    }
    Permissions {
        read: segment.read && owner.permissions.read,
        write: segment.write && owner.permissions.write,
        execute: segment.execute && owner.permissions.execute,
    }
}

fn push_piece(pieces: &mut Vec<Piece>, piece: Piece) {
    if let Some(last) = pieces.last_mut()
        && last.owner == piece.owner
        && last.end == piece.start
        && last.permissions == piece.permissions
        && (piece.file_size == 0
            || (last.file_size == last.end - last.start
                && last.file_offset + last.file_size == piece.file_offset))
    {
        last.end = piece.end;
        last.file_size += piece.file_size;
    } else {
        pieces.push(piece);
    }
}

fn materialize(
    pieces: &[Piece],
    mappings: &[Mapping],
    bytes: &Bytes,
) -> (Vec<Region>, Vec<MemoryBlock>) {
    let mut regions = Vec::with_capacity(pieces.len());
    let mut memory = Vec::with_capacity(pieces.len());

    for piece in pieces {
        regions.push(Region {
            name: mappings[piece.owner].name.clone(),
            start: piece.start,
            length: piece.end - piece.start,
            readable: piece.permissions.read,
            writable: piece.permissions.write,
            executable: piece.permissions.execute,
        });
        let initialized = if piece.file_size == 0 {
            Bytes::default()
        } else {
            // Ranges were validated against the file when mappings were resolved.
            bytes
                .slice(piece.file_offset as usize..(piece.file_offset + piece.file_size) as usize)
                .expect("validated file range")
        };
        memory.push(MemoryBlock {
            start: piece.start,
            length: piece.end - piece.start,
            file_offset: piece.file_offset,
            source: None,
            bytes: initialized,
        });
    }

    (regions, memory)
}

#[cfg(test)]
mod tests {
    use super::*;
    const RX: Permissions = Permissions {
        read: true,
        write: false,
        execute: true,
    };
    const RW: Permissions = Permissions {
        read: true,
        write: true,
        execute: false,
    };
    fn map(
        name: &str,
        start: u64,
        end: u64,
        offset: u64,
        file_size: u64,
        segment: bool,
    ) -> Mapping {
        Mapping {
            name: name.into(),
            start,
            end,
            file_offset: offset,
            file_size,
            permissions: if segment { RX } else { RW },
            segment,
            narrows: false,
        }
    }

    #[test]
    fn mach_o_sections_narrow_their_segment() {
        let section = |name: &str, start, end, execute| Mapping {
            permissions: Permissions {
                read: true,
                write: true,
                execute,
            },
            narrows: true,
            ..map(name, start, end, start - 0x1000, end - start, false)
        };
        let mappings = vec![
            map("__TEXT", 0x1000, 0x3000, 0, 0x2000, true),
            section("__text", 0x1400, 0x2000, true),
            section("__cstring", 0x2000, 0x2400, false),
        ];
        let (regions, _, overlays) =
            resolve_mappings(&mappings, &Bytes::from(vec![0; 0x2000]), "macho").unwrap();
        let seen: Vec<_> = regions
            .iter()
            .map(|r| {
                (
                    r.name.as_str(),
                    r.start,
                    r.readable,
                    r.writable,
                    r.executable,
                )
            })
            .collect();
        assert_eq!(
            seen,
            [
                ("__TEXT", 0x1000, true, false, true),
                ("__text", 0x1400, true, false, true),
                ("__cstring", 0x2000, true, false, false),
                ("__TEXT", 0x2400, true, false, true),
            ]
        );
        assert!(overlays.is_empty());
    }

    #[test]
    fn sections_split_segments_reuse_file_mapping_and_inherit_permissions() {
        let mappings = vec![
            map("load", 0x400000, 0x404000, 0, 0x4000, true),
            map(".text", 0x400200, 0x402000, 0x200, 0x1e00, false),
            map(".rodata", 0x402000, 0x403000, 0x2000, 0x1000, false),
        ];
        let bytes: Vec<_> = (0..0x4000).map(|i| i as u8).collect();
        let (regions, memory, overlays) =
            resolve_mappings(&mappings, &Bytes::from(bytes.clone()), "elf").unwrap();
        assert_eq!(
            regions
                .iter()
                .map(|r| (r.name.as_str(), r.start, r.length))
                .collect::<Vec<_>>(),
            vec![
                ("load", 0x400000, 0x200),
                (".text", 0x400200, 0x1e00),
                (".rodata", 0x402000, 0x1000),
                ("load", 0x403000, 0x1000)
            ]
        );
        assert!(
            regions
                .iter()
                .all(|r| r.readable && !r.writable && r.executable)
        );
        assert!(overlays.is_empty());
        assert_eq!(
            memory.iter().map(|b| b.bytes.len()).sum::<usize>(),
            bytes.len()
        );

        for block in memory {
            assert_eq!(
                &*block.bytes,
                &bytes[block.file_offset as usize..(block.file_offset + block.length) as usize]
            );
        }
    }

    #[test]
    fn preserves_zero_fill_and_conflicting_file_offsets_as_overlays() {
        let mappings = vec![
            map("load", 0x1000, 0x1100, 0, 0x80, true),
            map(".data", 0x1020, 0x1080, 0x20, 0x60, false),
            map(".bss", 0x1080, 0x10f0, 0, 0, false),
            map("alternative", 0x1040, 0x1060, 0xa0, 0x20, false),
            map(".tbss", 0x1060, 0x1070, 0, 0, false),
        ];
        let bytes: Vec<_> = (0..0xc0).map(|i| i as u8).collect();
        let (regions, memory, overlays) =
            resolve_mappings(&mappings, &Bytes::from(bytes.clone()), "elf").unwrap();
        assert_eq!(regions.iter().map(|r| r.length).sum::<u64>(), 0x100);
        assert_eq!(memory.iter().map(|m| m.bytes.len()).sum::<usize>(), 0x80);
        assert_eq!(overlays.len(), 2);
        assert_eq!(overlays[0].name, "alternative");
        assert_eq!(&*overlays[0].memory[0].bytes, &bytes[0xa0..0xc0]);
        assert!(overlays[0].regions[0].executable);
        assert!(!overlays[0].regions[0].writable);
        assert_eq!(overlays[1].name, ".tbss");
        assert!(overlays[1].memory[0].bytes.is_empty());
        assert_eq!(overlays[1].memory[0].length, 0x10);
        assert_ne!(overlays[0].address_space, overlays[1].address_space);
    }

    #[test]
    fn later_sections_win_and_segment_conflicts_do_not_duplicate_primary_bytes() {
        let mappings = vec![
            map("early", 0x1000, 0x1040, 0, 0x40, true),
            map("late", 0x1020, 0x1060, 0x60, 0x40, true),
            map("first-name", 0x1020, 0x1030, 0x60, 0x10, false),
            map("last-name", 0x1020, 0x1030, 0x60, 0x10, false),
        ];
        let (regions, memory, overlays) =
            resolve_mappings(&mappings, &Bytes::from([0; 0xa0]), "elf").unwrap();
        assert_eq!(regions[1].name, "last-name");
        assert_eq!(memory.iter().map(|b| b.length).sum::<u64>(), 0x60);
        assert_eq!(overlays.len(), 1);
        assert_eq!(overlays[0].name, "early");
        assert_eq!(overlays[0].memory[0].start, 0x1020);
        assert_eq!(overlays[0].memory[0].file_offset, 0x20);
    }

    #[test]
    fn alternative_aliases_reuse_bytes_with_later_names_winning() {
        let mappings = vec![
            map("load", 0x1000, 0x1040, 0, 0x40, true),
            map("early", 0x1000, 0x1040, 0x40, 0x40, false),
            map("late", 0x1010, 0x1030, 0x50, 0x20, false),
        ];
        let (_, _, overlays) = resolve_mappings(&mappings, &Bytes::from([0; 0x80]), "elf").unwrap();
        assert_eq!(
            overlays
                .iter()
                .flat_map(|o| &o.memory)
                .map(|b| b.bytes.len())
                .sum::<usize>(),
            0x40
        );
        assert_eq!(overlays[0].memory.len(), 2);
        assert_eq!(overlays[1].regions[0].name, "late");
    }

    #[test]
    fn allocated_sections_outside_load_segments_are_inspectable_overlays() {
        let mappings = vec![
            map("load", 0x1000, 0x1040, 0, 0x40, true),
            map("outside", 0x2000, 0x2020, 0x40, 0x20, false),
        ];
        let (regions, memory, overlays) =
            resolve_mappings(&mappings, &Bytes::from([0; 0x60]), "elf").unwrap();
        assert_eq!(regions.len(), 1);
        assert_eq!(memory[0].length, 0x40);
        assert_eq!(overlays[0].regions[0].start, 0x2000);
        assert_eq!(overlays[0].memory[0].bytes.len(), 0x20);
    }

    #[test]
    fn validates_bounds_without_allocating_zero_filled_virtual_memory() {
        assert!(
            resolve_mappings(
                &[map("bad", 0x1000, 0x1010, 0, 17, true)],
                &Bytes::from([0; 17]),
                "elf"
            )
            .is_err()
        );
        assert!(
            resolve_mappings(
                &[map("bad", 0x1000, 0x1010, u64::MAX, 16, true)],
                &Bytes::from([0; 16]),
                "elf"
            )
            .is_err()
        );
        let (regions, memory, _) = resolve_mappings(
            &[map("huge", 0x1000, 1 << 40, 0, 1, true)],
            &Bytes::from([42]),
            "elf",
        )
        .unwrap();
        assert_eq!(regions.len(), 1);
        assert_eq!(memory[0].bytes.len(), 1);
        assert_eq!(memory[0].length, (1 << 40) - 0x1000);
    }

    #[test]
    fn handles_large_section_inventories_with_one_copy_of_each_primary_byte() {
        let count = 10_000;
        let mut mappings = vec![map(
            "segment",
            0x1000,
            0x1000 + count * 16,
            0,
            count * 16,
            true,
        )];
        mappings.extend((0..count).map(|i| {
            map(
                &format!("section{i}"),
                0x1000 + i * 16,
                0x1010 + i * 16,
                i * 16,
                16,
                false,
            )
        }));
        let (regions, memory, overlays) =
            resolve_mappings(&mappings, &Bytes::from(vec![0; count as usize * 16]), "elf").unwrap();
        assert_eq!(regions.len(), count as usize);
        assert_eq!(
            memory.iter().map(|b| b.bytes.len()).sum::<usize>(),
            count as usize * 16
        );
        assert!(overlays.is_empty());
    }

    #[test]
    #[ignore = "requires installed ELF binaries"]
    fn installed_elfs_have_section_names_and_segment_mapping_bytes() {
        for path in ["/usr/bin/ls", "/usr/bin/bash", "/usr/local/bin/keyd"] {
            let bytes = Bytes::from(std::fs::read(path).unwrap());
            let program =
                crate::load::container::inspect(std::path::Path::new(path), &bytes).unwrap();
            assert!(program.regions.iter().any(|r| r.name == ".text"), "{path}");
            assert!(program.regions.iter().any(|r| r.name == ".bss"), "{path}");
            assert!(
                program
                    .regions
                    .windows(2)
                    .all(|p| p[0].end().unwrap() <= p[1].start)
            );

            for block in &program.memory {
                assert_eq!(
                    &*block.bytes,
                    &bytes[block.file_offset as usize
                        ..block.file_offset as usize + block.bytes.len()]
                );
            }
            program.check().unwrap();
        }
    }
}
