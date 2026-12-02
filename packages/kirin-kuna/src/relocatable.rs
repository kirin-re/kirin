//! Relocatable objects (ELF `.o`, COFF `.obj`), standalone or members of a
//! static library. Their sections have no addresses; the engine loads them into a
//! layout of its own and applies their relocations. Kirin mirrors that
//! layout, checks it against where the engine reports each function on every
//! load, and reads the relocated bytes from the engine.
//!
//! The layout (Kuna 1.1007, every architecture it loads): loaded sections
//! (ELF: allocated; COFF: all but discardable, removed and informational
//! ones) with a size, in section order, each aligned to its own alignment,
//! from `BASE`; zero-filled ones (`.bss`) take their space too. Mach-O
//! objects load elsewhere and are refused. External symbols follow at the next 4 KiB boundary plus
//! 4 KiB, 16 bytes apart; they have addresses but no bytes.
use crate::{Error, Result};
use kirin_domain::{
    bytes::Bytes,
    data::{DataEvidence, DataSymbol},
    linkage::{Export, Import, Linkage, SymbolKind},
    program::{MemoryBlock, Region},
};
use object::{Object, ObjectSection, ObjectSymbol, SectionFlags, SectionIndex, SymbolSection};

pub const BASE: u64 = 0x40_0000;

#[derive(Clone, Debug)]
pub(crate) struct Placed {
    pub index: usize,
    pub start: u64,
}

/// Where the engine places each allocated section.
#[derive(Clone, Debug)]
pub(crate) struct Layout {
    pub sections: Vec<Placed>,
    /// The end of the last section.
    pub end: u64,
    /// The engine places a COFF object's externals without listing them:
    /// Kirin gives them their addresses itself.
    pub unlisted_externals: bool,
}
impl Layout {
    pub fn start_of(&self, index: usize) -> Option<u64> {
        self.sections
            .iter()
            .find(|placed| placed.index == index)
            .map(|placed| placed.start)
    }
}

pub(crate) fn is_relocatable(object: &object::File) -> bool {
    object.kind() == object::ObjectKind::Relocatable
}

/// Whether the engine loads `section`, and if so whether it is writable
/// and executable.
fn placement(section: &object::Section) -> Option<(bool, bool)> {
    if section.size() == 0 {
        return None;
    }
    match section.flags() {
        SectionFlags::Elf { sh_flags } => {
            let flag = |bit: u32| sh_flags & u64::from(bit) != 0;
            flag(object::elf::SHF_ALLOC).then(|| {
                (
                    flag(object::elf::SHF_WRITE),
                    flag(object::elf::SHF_EXECINSTR),
                )
            })
        }
        SectionFlags::Coff { characteristics } => {
            use object::pe::*;
            let flag = |bit: u32| characteristics & bit != 0;
            (!flag(IMAGE_SCN_MEM_DISCARDABLE | IMAGE_SCN_LNK_REMOVE | IMAGE_SCN_LNK_INFO)).then(
                || {
                    (
                        flag(IMAGE_SCN_MEM_WRITE),
                        flag(IMAGE_SCN_MEM_EXECUTE | IMAGE_SCN_CNT_CODE),
                    )
                },
            )
        }
        _ => None,
    }
}
fn allocated(section: &object::Section) -> bool {
    placement(section).is_some()
}

pub(crate) fn layout(object: &object::File) -> Result<Layout> {
    if !matches!(
        object.format(),
        object::BinaryFormat::Elf | object::BinaryFormat::Coff
    ) {
        return Err(Error::Unsupported(format!(
            "{:?} object files are not supported yet; ELF and COFF objects load",
            object.format()
        )));
    }
    let mut at = BASE;
    let mut sections = Vec::new();
    for section in object.sections().filter(allocated) {
        let align = section.align().max(1);
        at = at
            .checked_next_multiple_of(align)
            .and_then(|start| start.checked_add(section.size()).map(|end| (start, end)))
            .map(|(start, end)| {
                sections.push(Placed {
                    index: section.index().0,
                    start,
                });
                end
            })
            .ok_or_else(|| {
                Error::Unsupported("Object sections overflow the address space".into())
            })?;
    }
    if sections.is_empty() {
        return Err(Error::Unsupported(
            "This object file has no allocated sections".into(),
        ));
    }
    Ok(Layout {
        sections,
        end: at,
        unlisted_externals: object.format() == object::BinaryFormat::Coff,
    })
}

/// Regions, placeholder memory (the file's bytes, before relocation), data
/// symbols and linkage of a relocatable object. `offset` is where `bytes`
/// start in the source file (an archive member's offset).
pub(crate) fn inspect(
    object: &object::File,
    bytes: &Bytes,
    offset: u64,
    layout: &Layout,
) -> Result<(Vec<Region>, Vec<MemoryBlock>, DataEvidence, Linkage)> {
    let mut regions = Vec::new();
    let mut memory = Vec::new();
    for placed in &layout.sections {
        let section = object
            .section_by_index(SectionIndex(placed.index))
            .map_err(|e| Error::Unsupported(e.to_string()))?;
        let Some((writable, executable)) = placement(&section) else {
            continue;
        };
        if matches!(section.flags(), SectionFlags::Elf { sh_flags } if sh_flags & u64::from(object::elf::SHF_COMPRESSED) != 0)
        {
            return Err(Error::Unsupported(
                "Compressed allocated ELF sections are not supported".into(),
            ));
        }
        let name = section
            .name()
            .ok()
            .filter(|name| !name.is_empty())
            .map_or_else(|| format!("Section {}", placed.index), str::to_owned);
        regions.push(Region {
            name,
            start: placed.start,
            length: section.size(),
            readable: true,
            writable,
            executable,
        });
        // NOBITS (.bss) reads as zero: a block without bytes.
        let (file_offset, file_size) = match section.kind() {
            object::SectionKind::UninitializedData | object::SectionKind::UninitializedTls => {
                (0, 0)
            }
            _ => section.file_range().unwrap_or((0, 0)),
        };
        let window = usize::try_from(file_offset)
            .ok()
            .zip(usize::try_from(file_size).ok())
            .and_then(|(start, size)| bytes.slice(start..start.checked_add(size)?))
            .ok_or_else(|| Error::Unsupported("Section bytes lie outside the object".into()))?;
        memory.push(MemoryBlock {
            start: placed.start,
            length: section.size(),
            file_offset: offset + file_offset,
            source: None,
            bytes: window,
        });
    }
    let thumb = object.architecture() == object::Architecture::Arm;
    let address = |symbol: &object::Symbol| {
        let SymbolSection::Section(index) = symbol.section() else {
            return None;
        };
        let value = if thumb && symbol.kind() == object::SymbolKind::Text {
            symbol.address() & !1
        } else {
            symbol.address()
        };
        layout.start_of(index.0)?.checked_add(value)
    };
    let mut evidence = DataEvidence::default();
    let mut linkage = Linkage::default();
    for symbol in object.symbols() {
        let Ok(name) = symbol.name() else { continue };
        if name.is_empty()
            || symbol.kind() == object::SymbolKind::Section
            || symbol.kind() == object::SymbolKind::File
        {
            continue;
        }
        let kind = match symbol.kind() {
            object::SymbolKind::Text => SymbolKind::Function,
            object::SymbolKind::Data | object::SymbolKind::Tls => SymbolKind::Data,
            _ => SymbolKind::Unknown,
        };
        if symbol.is_undefined() {
            if symbol.is_global() || symbol.is_weak() {
                linkage.imports.push(Import {
                    name: name.to_owned(),
                    library: None,
                    kind,
                    slot: None,
                    stub: None,
                    demangled: None,
                    address: None,
                });
            }
            continue;
        }
        let Some(at) = address(&symbol) else { continue };
        if kind == SymbolKind::Data {
            evidence.symbols.push(DataSymbol {
                address: at,
                size: symbol.size(),
                name: name.to_owned(),
            });
        }
        if symbol.is_global() && !symbol.is_undefined() {
            linkage.exports.push(Export {
                name: name.to_owned(),
                address: at,
                kind,
                demangled: None,
            });
        }
    }
    evidence.symbols.sort_by_key(|symbol| symbol.address);
    evidence.notes.push(
        "Relocations of object files are not read; stored pointers are not typed automatically"
            .into(),
    );
    linkage
        .exports
        .sort_by(|a, b| a.address.cmp(&b.address).then_with(|| a.name.cmp(&b.name)));
    Ok((regions, memory, evidence, linkage))
}

/// Where the engine reported a function, in the object's own coordinates.
#[derive(Clone, Copy, Debug, serde::Deserialize)]
pub(crate) struct ObjectLocation {
    pub section_index: usize,
    pub offset: u64,
}

/// Checks the layout against where the engine put each function, and gives
/// each external symbol the engine placed its address. Disagreement means
/// the engine lays objects out differently than Kirin expects.
pub(crate) fn reconcile(
    layout: &Layout,
    thumb: bool,
    functions: &[(String, u64, Option<ObjectLocation>)],
    linkage: &mut Linkage,
) -> Result<()> {
    for (name, address, location) in functions {
        match location {
            Some(location) => {
                let offset = if thumb {
                    location.offset & !1
                } else {
                    location.offset
                };
                let expected = layout
                    .start_of(location.section_index)
                    .and_then(|start| start.checked_add(offset));
                if expected != Some(*address) {
                    return Err(Error::Protocol(format!(
                        "The engine placed {name} at 0x{address:x}, where Kirin expected {}; this object's layout is not supported",
                        expected.map_or_else(|| "no section".into(), |at| format!("0x{at:x}"))
                    )));
                }
            }
            None if layout.unlisted_externals => {}
            None => {
                if let Some(import) = linkage
                    .imports
                    .iter_mut()
                    .find(|import| &import.name == name && import.address.is_none())
                {
                    import.address = Some(*address);
                    if import.kind == SymbolKind::Unknown {
                        import.kind = SymbolKind::Function;
                    }
                }
            }
        }
    }
    if layout.unlisted_externals
        && let Some(start) = externals_start(layout)
    {
        // In symbol table order, as the engine places them.
        for (index, import) in linkage
            .imports
            .iter_mut()
            .filter(|import| import.address.is_none())
            .enumerate()
        {
            import.address = start.checked_add(index as u64 * EXTERNAL_STRIDE);
        }
    }
    Ok(())
}

/// Where the engine puts the first external symbol: past the sections, at
/// the next 4 KiB boundary plus 4 KiB.
fn externals_start(layout: &Layout) -> Option<u64> {
    layout
        .end
        .checked_next_multiple_of(0x1000)?
        .checked_add(0x1000)
}

/// A region without bytes where the engine placed external symbols, so
/// references to them lead somewhere, as Ghidra's EXTERNAL block does.
pub(crate) fn add_externals(program: &mut kirin_domain::program::Program) {
    let addresses = program
        .linkage
        .imports
        .iter()
        .filter_map(|import| import.address);
    let (Some(start), Some(last)) = (addresses.clone().min(), addresses.max()) else {
        return;
    };
    program.regions.push(Region {
        name: "External symbols".into(),
        start,
        length: last - start + EXTERNAL_STRIDE,
        readable: false,
        writable: false,
        executable: false,
    });
}
/// How far apart the engine places external symbols.
const EXTERNAL_STRIDE: u64 = 0x10;

/// Replaces the placeholder bytes with the engine's relocated ones, read as
/// one span from `BASE` to the layout's end.
pub(crate) fn relocated(
    memory: &mut [MemoryBlock],
    layout: &Layout,
    start: u64,
    hex: &str,
) -> Result<()> {
    if start != BASE {
        return Err(Error::Protocol(format!(
            "The engine read the object from 0x{start:x}, not 0x{BASE:x}"
        )));
    }
    let bytes = (0..hex.len())
        .step_by(2)
        .map(|i| {
            hex.get(i..i + 2)
                .and_then(|pair| u8::from_str_radix(pair, 16).ok())
                .ok_or_else(|| Error::Protocol("Invalid relocated bytes".into()))
        })
        .collect::<Result<Vec<u8>>>()?;
    if bytes.len() as u64 != layout.end - BASE {
        return Err(Error::Protocol(format!(
            "The engine returned 0x{:x} relocated bytes for a 0x{:x}-byte layout",
            bytes.len(),
            layout.end - BASE
        )));
    }
    let shared = Bytes::new(std::sync::Arc::new(bytes));
    for block in memory {
        if block.bytes.is_empty() {
            continue;
        }
        let from = usize::try_from(block.start - BASE)
            .map_err(|_| Error::Protocol("Layout too large".into()))?;
        block.bytes = shared
            .slice(from..from + block.bytes.len())
            .ok_or_else(|| Error::Protocol("Relocated bytes are shorter than the layout".into()))?;
    }
    Ok(())
}
