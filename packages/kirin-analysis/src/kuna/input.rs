//! Chooses and generates the file the engine reads for a program.
//!
//! The engine reads a raw image through a generated ELF container, so the ordinary Kuna
//! object loader sees the memory map the user chose:
//!
//! - one segment per region, with its permissions;
//! - zero-filled memory;
//! - parts of the file left out or mapped twice;
//! - the instruction set of the entry as an ARM mapping symbol, not as a mode applied to
//!   the whole image.
//!
//! This lets discovery follow ARM/Thumb interworking, bound function extents and keep
//! strings in data regions, on every architecture in the target catalog.
//!
//! Decoding of linked ELF and PE programs reads a smaller container that holds only their
//! executable memory (`decode_input`).
//!
//! Containers are derived data. A raw image container is keyed by the raw image identity,
//! which covers the source hash and every setting. Containers are rebuilt when missing.

use crate::{Cancellation, Error, Result};
use kirin_core::raw_image::{RawImage, RawRegion};
use object::{
    Endianness,
    write::{
        StringId,
        elf::{self, SectionIndex},
    },
};
use std::{
    ffi::OsString,
    io::Write,
    path::{Path, PathBuf},
};

/// File the engine is asked to read for a program, with the flags that go with it.
pub(crate) struct Input {
    pub path: PathBuf,
    pub args: Vec<OsString>,

    /// Layout of a decode container, from which a window gets a slice.
    slices: Option<std::sync::Arc<Slices>>,
}

/// Contents of a decode container, kept so a window can be read from a slice of it.
///
/// Engine load scans its whole input for entries and strings. Reading a small window from
/// a slice is several times faster than from a container with tens of megabytes of code.
struct Slices {
    header: Header,
    regions: Vec<RawRegion>,
    source: PathBuf,
    identity: String,

    /// File stem of the decode container, which also names its slices.
    stem: String,
}

/// Alignment and length in bytes of a slice before `MARGIN` is added.
const SLICE: u64 = 1 << 20;

/// Extra bytes at the end of each slice: the largest window plus the longest instruction.
///
/// With this margin, a window of up to 64 KiB starting anywhere in a slice lies within it,
/// with every byte it decodes.
const MARGIN: u64 = 64 * 1024 + 64;

impl Input {
    /// Returns the command-line arguments that read this input.
    pub fn args(&self) -> impl Iterator<Item = &std::ffi::OsStr> {
        self.args.iter().map(OsString::as_os_str)
    }

    /// Returns the input to decode `range` from.
    ///
    /// For a decode container, this is the slice that holds `range`, written the first time
    /// a window needs it. Otherwise it is this input. A slice holds the same bytes at the
    /// same addresses under the same ELF header, so the engine decodes them the same way.
    pub fn window(&self, range: &std::ops::Range<u64>, cancel: &Cancellation) -> Result<Input> {
        let whole = || Input {
            path: self.path.clone(),
            args: self.args.clone(),
            slices: None,
        };
        let Some(slices) = &self.slices else {
            return Ok(whole());
        };

        // A decode server loads its input once, so a slice would only load another program.
        if crate::kuna::server::decodes() {
            return Ok(whole());
        }
        let start = range.start - range.start % SLICE;
        let end = start.saturating_add(SLICE + MARGIN);
        if range.end.saturating_sub(range.start) > MARGIN - 64 || range.end > end - 64 {
            return Ok(whole());
        }
        let regions: Vec<RawRegion> = slices
            .regions
            .iter()
            .filter_map(|region| {
                let address = region.address;
                let from = address.max(start);
                let to = address.saturating_add(region.length).min(end);
                (from < to).then(|| RawRegion {
                    offset: region.offset + (from - address),
                    length: to - from,
                    address: from,
                    ..region.clone()
                })
            })
            .collect();

        if regions.is_empty() {
            return Ok(whole());
        }
        let plan = Plan::layout(slices.header, regions, None)?;
        let path = self
            .path
            .with_file_name(format!("{}.{start:x}.slice.elf", slices.stem));

        if !plan.matches(&path) {
            let source = crate::source::verified(&slices.source, &slices.identity, cancel)?;
            let directory = directory();
            std::fs::create_dir_all(&directory)?;
            let mut file = tempfile::NamedTempFile::new_in(&directory)?;
            {
                let mut out = std::io::BufWriter::new(file.as_file_mut());
                plan.write(&source.bytes, &Default::default(), &mut out)?;
                out.flush()?;
            }

            if cancel.is_cancelled() {
                return Err(Error::Cancelled);
            }

            // Identical content under the same name, so a concurrent writer is harmless.
            file.persist(&path).map_err(|e| Error::Io(e.error))?;
        }
        Ok(Input {
            path,
            args: self.args.clone(),
            slices: None,
        })
    }
}

//
// MARK: Entry points
//
/// Returns the engine input for `program`, loaded from `source`.
///
/// Objects are read as they are. A raw image is read through its container.
pub(crate) fn for_program(
    source: &Path,
    program: &kirin_core::program::Program,
    cancel: &Cancellation,
) -> Result<Input> {
    match &program.raw_image {
        None => Ok(Input {
            slices: None,
            path: source.into(),
            // The engine selects the member of a static library itself.
            args: program
                .member
                .iter()
                .flat_map(|member| [OsString::from("--member"), OsString::from(&member.selector)])
                .collect(),
        }),
        Some(raw) => raw_input(source, raw, &program.image, cancel),
    }
}

pub(crate) fn raw_input(
    source: &Path,
    raw: &RawImage,
    image: &str,
    cancel: &Cancellation,
) -> Result<Input> {
    let (target, _) = raw
        .target_settings()
        .map_err(|e| Error::Unsupported(e.into()))?;
    let length = std::fs::metadata(source)?.len();
    raw.validate_with(length, &crate::source::registered_length)
        .map_err(|e| Error::Unsupported(e.into()))?;
    let plan = Plan::new(raw)?;
    let hash = image
        .strip_prefix("sha256:")
        .filter(|hash| hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or_else(|| Error::Protocol("Invalid raw image identity".into()))?;
    let directory = directory();
    let path = directory.join(format!("{hash}.elf"));

    if !plan.matches(&path) {
        let source = crate::source::verified(source, &raw.source_identity, cancel)?;
        let others = crate::load::raw_image::other_files(raw)?;
        std::fs::create_dir_all(&directory)?;
        let mut file = tempfile::NamedTempFile::new_in(&directory)?;
        {
            let mut out = std::io::BufWriter::new(file.as_file_mut());
            plan.write(&source.bytes, &others, &mut out)?;
            out.flush()?;
        }

        if cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }

        // Identical content under the same name, so a concurrent writer is harmless.
        file.persist(&path).map_err(|e| Error::Io(e.error))?;
    }
    Ok(Input {
        path,
        args: vec!["--target".into(), target.into()],
        slices: None,
    })
}

/// Returns the engine input for decoding the code of `program`.
///
/// Decoding needs only bytes at addresses. Loading the whole file with its symbols, debug
/// info and runtime metadata costs seconds per run on a large binary. A linked ELF or PE
/// program is therefore read through a container of its own executable memory. The
/// container keeps the same addresses and the same ELF machine, so the engine picks the
/// same language. A PE program gets the ELF header from `pe_header`.
///
/// Discovery, strings and decompiling read the file itself (`for_program`). 32-bit ARM also
/// keeps the file, because its decoding follows the ARM/Thumb context that load-time
/// discovery sets from the mapping symbols in the file.
pub(crate) fn decode_input(
    source: &Path,
    program: &kirin_core::program::Program,
    cancel: &Cancellation,
) -> Result<Input> {
    if program.raw_image.is_some()
        || program.member.is_some()
        || program.relocatable

        // ARM mapping symbols, which select ARM or Thumb, exist only in the file.
        || program.arm32()
    {
        return for_program(source, program, cancel);
    }
    let Some(header) = elf_header(source)?.or(pe_header(source)?) else {
        return for_program(source, program, cancel);
    };
    let regions = executable_regions(program);

    if regions.is_empty() {
        return for_program(source, program, cancel);
    }

    // The name covers the file and the layout, so a different reading of the same file
    // gets its own container.
    let mut hash = <sha2::Sha256 as sha2::Digest>::new();
    sha2::Digest::update(&mut hash, b"kirin.decode-input.v1\0");
    sha2::Digest::update(&mut hash, program.image.as_bytes());

    for region in &regions {
        sha2::Digest::update(
            &mut hash,
            format!(
                "\0{:x},{:x},{:x}",
                region.address, region.offset, region.length
            )
            .as_bytes(),
        );
    }
    let plan = Plan::layout(header, regions.clone(), None)?;
    let directory = directory();
    let stem = format!("{:x}", sha2::Digest::finalize(hash));
    let path = directory.join(format!("{stem}.decode.elf"));

    if !plan.matches(&path) {
        let source = crate::source::verified(source, program.source_identity(), cancel)?;
        std::fs::create_dir_all(&directory)?;
        let mut file = tempfile::NamedTempFile::new_in(&directory)?;
        {
            let mut out = std::io::BufWriter::new(file.as_file_mut());
            plan.write(&source.bytes, &Default::default(), &mut out)?;
            out.flush()?;
        }
        if cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        file.persist(&path).map_err(|e| Error::Io(e.error))?;
    }
    Ok(Input {
        path,
        args: vec![],
        slices: Some(std::sync::Arc::new(Slices {
            header,
            regions,
            source: source.into(),
            identity: program.source_identity().into(),
            stem,
        })),
    })
}

//
// MARK: Headers
//
// Returns the ELF header that the code of a PE file decodes under.
//
// The header carries the ELF machine matching the COFF machine, for which the engine picks
// the same processor language. Only the compiler specification differs, and decoding does
// not read it. Decoding a window from a slice is several times faster than from the whole
// PE file.
fn pe_header(path: &Path) -> Result<Option<Header>> {
    let mut head = vec![0u8; 4096];
    let read = std::io::Read::read(&mut std::fs::File::open(path)?, &mut head)?;
    head.truncate(read);
    if !head.starts_with(b"MZ") || head.len() < 0x40 {
        return Ok(None);
    }
    let pe = u32::from_le_bytes(head[0x3c..0x40].try_into().unwrap()) as usize;

    if head.get(pe..pe + 4) != Some(b"PE\0\0".as_slice()) || head.len() < pe + 6 {
        return Ok(None);
    }
    let (wide, machine) = match u16::from_le_bytes([head[pe + 4], head[pe + 5]]) {
        0x8664 => (true, 62),  // x86-64
        0x014c => (false, 3),  // i386
        0xaa64 => (true, 183), // AArch64
        _ => return Ok(None),
    };
    Ok(Some(Header {
        wide,
        big: false,
        machine,
        flags: 0,
    }))
}

// Reads the class, byte order, machine and flags of an ELF file.
fn elf_header(path: &Path) -> Result<Option<Header>> {
    let mut ident = [0u8; 52];
    let mut file = std::fs::File::open(path)?;
    if std::io::Read::read_exact(&mut file, &mut ident).is_err() || &ident[..4] != b"\x7fELF" {
        return Ok(None);
    }
    let (wide, big) = match (ident[4], ident[5]) {
        (1, 1) => (false, false),
        (1, 2) => (false, true),
        (2, 1) => (true, false),
        (2, 2) => (true, true),
        _ => return Ok(None),
    };
    let u16_at = |at: usize| {
        let bytes = [ident[at], ident[at + 1]];
        if big {
            u16::from_be_bytes(bytes)
        } else {
            u16::from_le_bytes(bytes)
        }
    };

    let flags_at = if wide { 48 } else { 36 };
    let bytes: [u8; 4] = ident[flags_at..flags_at + 4].try_into().unwrap();
    Ok(Some(Header {
        wide,
        big,
        machine: u16_at(18),
        flags: if big {
            u32::from_be_bytes(bytes)
        } else {
            u32::from_le_bytes(bytes)
        },
    }))
}

// Returns the file-backed executable memory of a program read from its own file, as regions
// at their addresses with their file offsets.
fn executable_regions(program: &kirin_core::program::Program) -> Vec<RawRegion> {
    let mut regions = Vec::new();

    for block in program.memory.iter().filter(|block| block.source.is_none()) {
        let loaded_end = block.start.saturating_add(block.bytes.len() as u64);

        for region in program.regions.iter().filter(|r| r.executable) {
            let start = region.start.max(block.start);
            let end = region.start.saturating_add(region.length).min(loaded_end);
            if start >= end {
                continue;
            }
            regions.push(RawRegion {
                name: region.name.clone(),
                offset: block.file_offset + (start - block.start),
                length: end - start,
                readable: region.readable,
                writable: region.writable,
                executable: true,
                address: start,
                initialized: None,
                source: None,
            });
        }
    }

    regions
}

fn directory() -> PathBuf {
    crate::paths::cache().join("engine-inputs-v1")
}

// Returns the ELF machine and flags that the Kuna loader recognizes for a catalog processor.
// Any other processor is still loaded under the explicit `--target` language.
fn machine(target: &str, wide: bool) -> (u16, u32) {
    let processor = target.split(':').next().unwrap_or_default();

    match processor {
        "x86" if wide => (62, 0),
        "x86" => (3, 0),
        // EABI version 5, which toolchains emit. Without it, Kuna assumes an older ABI.
        "ARM" => (40, 0x0500_0000),
        "AARCH64" => (183, 0),
        "MIPS" => (8, 0),
        "PowerPC" if wide => (21, 0),
        "PowerPC" => (20, 0),
        "RISCV" => (243, 0),
        "sparc" if wide => (43, 0),
        "sparc" => (2, 0),
        "68000" => (4, 0),
        "SuperH" | "SuperH4" => (42, 0),
        "Xtensa" => (94, 0),
        "TI_MSP430" | "TI_MSP430X" => (105, 0),
        "Loongarch" => (258, 0),
        _ => (0, 0),
    }
}

/// ELF header fields that choose the engine language.
#[derive(Clone, Copy)]
struct Header {
    wide: bool,
    big: bool,
    machine: u16,
    flags: u32,
}

//
// MARK: Layout plan
//
/// Layout of a container, computed without reading the source.
struct Plan {
    header: Header,

    /// Sorted by address.
    regions: Vec<RawRegion>,

    /// ARM mapping symbol (`$a` or `$t`) placed at the first code.
    mapping: Option<&'static [u8]>,
    length: u64,
}

const SEGMENT_ALIGN: u64 = 16;

/// File offsets that `Plan::reserve` chose for each region, and the indexes the write needs.
struct Reserved {
    offsets: Vec<u64>,

    /// Loaded section and zero-filled section for each region.
    sections: Vec<(Option<Section>, Option<Section>)>,
    mapping: Option<(StringId, SectionIndex, u64)>,
}

struct Section {
    name: StringId,
    index: SectionIndex,
}

impl Plan {
    fn new(raw: &RawImage) -> Result<Self> {
        let (target, isa) = raw
            .target_settings()
            .map_err(|e| Error::Unsupported(e.into()))?;
        let wide = raw.address_bits().is_some_and(|bits| bits > 32);
        let (machine, flags) = machine(target, wide);
        let mut regions = raw.regions.clone();

        // `None` means the imported file, however the region names it.
        for region in &mut regions {
            region.source = region.other_source(raw).map(str::to_owned);
        }

        // The instruction set of the image becomes an ARM mapping symbol at the first code.
        // Kuna follows mode switches from there, unlike `--isa`, which forces one mode on
        // every byte.
        let mapping = target
            .starts_with("ARM:")
            .then_some(if isa == Some("thumb") {
                &b"$t"[..]
            } else {
                &b"$a"[..]
            });
        let header = Header {
            wide,
            big: target.split(':').nth(1) == Some("BE"),
            machine,
            flags,
        };

        Self::layout(header, regions, mapping)
    }

    // Computes the layout of `regions`, with an optional ARM mapping symbol at the first
    // code. Each region sits at its `address` and reads its file bytes from `offset`.
    fn layout(
        header: Header,
        mut regions: Vec<RawRegion>,
        mapping: Option<&'static [u8]>,
    ) -> Result<Self> {
        regions.sort_by_key(|r| r.address);

        // Each region needs at most two sections, plus the null section and three tables.
        if regions.len() * 2 + 4 >= 0xff00 {
            return Err(Error::Unsupported("Too many memory regions".into()));
        }
        for region in &regions {
            usize::try_from(region.offset.saturating_add(region.file_length()))
                .map_err(|_| Error::Unsupported("Region exceeds this platform".into()))?;
        }
        let mut plan = Self {
            header,
            regions,
            mapping,
            length: 0,
        };
        let mut sink = object::write::StreamingBuffer::new(std::io::sink());
        let mut writer = elf::Writer::new(plan.endian(), header.wide, &mut sink);
        plan.reserve(&mut writer);
        plan.length = writer.reserved_len() as u64;

        Ok(plan)
    }

    fn endian(&self) -> Endianness {
        if self.header.big {
            Endianness::Big
        } else {
            Endianness::Little
        }
    }

    // Runs the reservation pass, which is identical for measuring and writing.
    fn reserve<'a>(&'a self, w: &mut elf::Writer<'a>) -> Reserved {
        w.reserve_file_header();
        w.reserve_program_headers(self.regions.len() as u32);
        w.reserve_null_section_index();
        let mut offsets = Vec::new();
        let mut sections = Vec::new();

        for region in &self.regions {
            // File offsets must agree with addresses modulo the segment alignment.
            let cursor = w.reserved_len() as u64;
            let offset = cursor + region.address.wrapping_sub(cursor) % SEGMENT_ALIGN;
            w.reserve_until(offset as usize);
            w.reserve(region.file_length() as usize, 1);
            offsets.push(offset);
            let name = w.add_section_name(region.name.as_bytes());
            let mut section = |present: bool| {
                present.then(|| Section {
                    name,
                    index: w.reserve_section_index(),
                })
            };
            let loaded = region.file_length();
            sections.push((section(loaded > 0), section(loaded < region.length)));
        }
        w.reserve_null_symbol_index();
        let mapping = self.mapping.and_then(|symbol| {
            let (region, (code, _)) = self
                .regions
                .iter()
                .zip(&sections)
                .find(|(region, (loaded, _))| region.executable && loaded.is_some())?;
            let index = code.as_ref()?.index;
            w.reserve_symbol_index(Some(index));
            Some((w.add_string(symbol), index, region.address))
        });
        w.reserve_symtab_section_index();
        w.reserve_symtab();
        w.reserve_strtab_section_index();
        w.reserve_strtab();
        w.reserve_shstrtab_section_index();
        w.reserve_shstrtab();
        w.reserve_section_headers();
        Reserved {
            offsets,
            sections,
            mapping,
        }
    }

    // Returns `true` if `path` already holds this container. The file name covers the
    // content, so a matching length and header are enough.
    fn matches(&self, path: &Path) -> bool {
        let Ok(mut file) = std::fs::File::open(path) else {
            return false;
        };
        let mut head = Vec::new();
        let expected = self.head();
        file.metadata().is_ok_and(|m| m.len() == self.length)
            && std::io::Read::read_to_end(
                &mut std::io::Read::take(&mut file, expected.len() as u64),
                &mut head,
            )
            .is_ok()
            && head == expected
    }

    // Returns the file and program headers exactly as `Plan::write` writes them.
    fn head(&self) -> Vec<u8> {
        let mut out = Vec::new();
        let mut buffer = object::write::StreamingBuffer::new(&mut out);
        let mut w = elf::Writer::new(self.endian(), self.header.wide, &mut buffer);
        let reserved = self.reserve(&mut w);

        // `matches` compares only the headers, so no region bytes are written here.
        let _ = self.write_headers(&mut w, &reserved);
        drop(w);
        out
    }

    fn write_headers(&self, w: &mut elf::Writer<'_>, reserved: &Reserved) -> Result<()> {
        w.write_file_header(&elf::FileHeader {
            os_abi: 0,
            abi_version: 0,
            e_type: object::elf::ET_EXEC,
            e_machine: self.header.machine,
            e_entry: 0,
            e_flags: self.header.flags,
        })
        .map_err(|e| Error::Protocol(e.to_string()))?;
        w.write_align_program_headers();

        for (region, &offset) in self.regions.iter().zip(&reserved.offsets) {
            w.write_program_header(&elf::ProgramHeader {
                p_type: object::elf::PT_LOAD,
                p_flags: u32::from(region.readable) << 2
                    | u32::from(region.writable) << 1
                    | u32::from(region.executable),
                p_offset: offset,
                p_vaddr: region.address,
                p_paddr: region.address,
                p_filesz: region.file_length(),
                p_memsz: region.length,
                p_align: SEGMENT_ALIGN,
            });
        }

        Ok(())
    }

    // Writes the container. `primary` is the imported file, and `others` holds every other
    // file a region reads.
    fn write(
        &self,
        primary: &[u8],
        others: &std::collections::BTreeMap<String, kirin_core::bytes::Bytes>,
        out: &mut impl Write,
    ) -> Result<()> {
        let mut buffer = object::write::StreamingBuffer::new(out);
        let mut w = elf::Writer::new(self.endian(), self.header.wide, &mut buffer);
        let reserved = self.reserve(&mut w);
        self.write_headers(&mut w, &reserved)?;

        for (region, &offset) in self.regions.iter().zip(&reserved.offsets) {
            let source: &[u8] = match &region.source {
                None => primary,
                Some(id) => others.get(id).ok_or_else(|| {
                    Error::Protocol("A region reads a file that is unavailable".into())
                })?,
            };
            let start = region.offset as usize;
            let bytes = source
                .get(start..start + region.file_length() as usize)
                .ok_or_else(|| Error::Protocol("Region lies outside the file".into()))?;
            w.pad_until(offset as usize);
            w.write(bytes);
        }
        w.write_null_symbol();

        if let Some((name, section, value)) = reserved.mapping {
            w.write_symbol(&elf::Sym {
                name: Some(name),
                section: Some(section),
                st_info: object::elf::STB_LOCAL << 4 | object::elf::STT_NOTYPE,
                st_other: 0,
                st_shndx: 0,
                st_value: value,
                st_size: 0,
            });
        }
        w.write_strtab();
        w.write_shstrtab();
        w.write_null_section_header();
        let placed = self.regions.iter().zip(&reserved.offsets);

        for ((region, &at), (loaded, zero)) in placed.zip(&reserved.sections) {
            let flags = u64::from(object::elf::SHF_ALLOC)
                | if region.writable {
                    u64::from(object::elf::SHF_WRITE)
                } else {
                    0
                }
                | if region.executable {
                    u64::from(object::elf::SHF_EXECINSTR)
                } else {
                    0
                };
            let file = region.file_length();

            for (section, kind, address, offset, size) in [
                (loaded, object::elf::SHT_PROGBITS, region.address, at, file),
                (
                    zero,
                    object::elf::SHT_NOBITS,
                    region.address + file,
                    at + file,
                    region.length - file,
                ),
            ] {
                if let Some(section) = section {
                    w.write_section_header(&elf::SectionHeader {
                        name: Some(section.name),
                        sh_type: kind,
                        sh_flags: flags,
                        sh_addr: address,
                        sh_offset: offset,
                        sh_size: size,
                        sh_link: 0,
                        sh_info: 0,
                        sh_addralign: 1,
                        sh_entsize: 0,
                    });
                }
            }
        }

        // Every symbol is local, so the local count covers the null and mapping symbols.
        w.write_symtab_section_header(1 + u32::from(reserved.mapping.is_some()));
        w.write_strtab_section_header();
        w.write_shstrtab_section_header();
        if w.len() as u64 != self.length {
            return Err(Error::Protocol(
                "Container length disagrees with its layout".into(),
            ));
        }
        drop(w);
        buffer.result()?;

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use object::{Object, ObjectSection, ObjectSegment, ObjectSymbol};

    fn raw(target: &str, isa: Option<&str>, regions: Vec<RawRegion>) -> RawImage {
        let mut raw = RawImage::whole_file(target, "", 0x8000, 0x20);
        raw.isa = isa.map(str::to_owned);
        if !regions.is_empty() {
            raw.regions = regions;
        }
        raw
    }

    fn region(name: &str, offset: u64, length: u64, executable: bool) -> RawRegion {
        RawRegion {
            name: name.into(),
            offset,
            length,
            readable: true,
            writable: !executable,
            executable,
            address: 0x8000 + offset,
            initialized: None,
            source: None,
        }
    }

    fn build(raw: &RawImage, source: &[u8]) -> Vec<u8> {
        let plan = Plan::new(raw).unwrap();
        let mut out = Vec::new();
        plan.write(source, &Default::default(), &mut out).unwrap();
        assert_eq!(out.len() as u64, plan.length);
        out
    }

    #[test]
    fn regions_become_segments_with_their_bytes_permissions_and_zero_fill() {
        let source: Vec<u8> = (0..0x40).collect();

        for (target, big) in [
            ("ARM:LE:32:v8:default", false),
            ("PowerPC:BE:64:default:default", true),
        ] {
            let raw = raw(
                target,
                target.starts_with("ARM").then_some("thumb"),
                vec![
                    region("code", 0, 0x20, true),
                    RawRegion {
                        address: 0x2_0000,
                        initialized: Some(0x8),
                        source: None,
                        ..region("data", 0x30, 0x100, false)
                    },
                ],
            );
            let bytes = build(&raw, &source);
            let file = object::File::parse(bytes.as_slice()).unwrap();
            assert_eq!(file.is_little_endian(), !big);

            // The loader entry stays zero, since analysis chooses where to start.
            assert_eq!(file.entry(), 0);
            let segments: Vec<_> = file
                .segments()
                .map(|s| (s.address(), s.size(), s.data().unwrap().to_vec()))
                .collect();
            assert_eq!(segments[0], (0x8000, 0x20, source[..0x20].to_vec()));
            assert_eq!(segments[1], (0x2_0000, 0x100, source[0x30..0x38].to_vec()));
            let sections: Vec<_> = file
                .sections()
                .filter(|s| s.address() != 0)
                .map(|s| (s.name().unwrap().to_owned(), s.address(), s.size()))
                .collect();
            assert_eq!(
                sections,
                [
                    ("code".into(), 0x8000, 0x20),
                    ("data".into(), 0x2_0000, 0x8),
                    ("data".into(), 0x2_0008, 0xf8)
                ]
            );
            let code = file.section_by_name("code").unwrap();
            assert!(matches!(
                code.flags(),
                object::SectionFlags::Elf { sh_flags } if sh_flags & u64::from(object::elf::SHF_EXECINSTR) != 0
            ));
            let symbols: Vec<_> = file
                .symbols()
                .map(|s| (s.name().unwrap().to_owned(), s.address()))
                .collect();
            if big {
                assert!(symbols.is_empty());
            } else {
                assert_eq!(symbols, [("$t".to_owned(), 0x8000)]);
            }
        }
    }

    #[test]
    fn containers_are_rebuilt_unless_complete() {
        let dir = tempfile::tempdir().unwrap();
        let source_path = dir.path().join("fw.bin");
        std::fs::write(&source_path, [0x90u8; 0x20]).unwrap();
        let mut raw = raw("x86:LE:32:default:gcc", None, vec![]);
        raw.source_identity =
            crate::source::identity(&source_path, &Cancellation::default()).unwrap();
        let image = crate::load::raw_image::identity(&raw).unwrap();

        // Keeps the generated containers out of the real cache folder on Linux, where the
        // cache folder follows this variable.
        // SAFETY: no other test in this crate reads or writes this variable.
        unsafe { std::env::set_var("XDG_CACHE_HOME", dir.path().join("cache")) };
        let input = raw_input(&source_path, &raw, &image, &Cancellation::default()).unwrap();
        let built = std::fs::read(&input.path).unwrap();
        std::fs::write(&input.path, &built[..built.len() - 1]).unwrap();
        let again = raw_input(&source_path, &raw, &image, &Cancellation::default()).unwrap();
        assert_eq!(std::fs::read(&again.path).unwrap(), built);
        assert_eq!(again.args, ["--target", "x86:LE:32:default:gcc"]);
        std::fs::write(&source_path, [0xc3u8; 0x20]).unwrap();
        std::fs::remove_file(&again.path).unwrap();
        assert!(raw_input(&source_path, &raw, &image, &Cancellation::default()).is_err());
    }

    #[test]
    fn regions_read_bytes_from_their_own_files() {
        let primary: Vec<u8> = (0..0x20).collect();
        let second = vec![0xaa_u8; 0x10];
        let mut other = region("rom", 4, 8, false);
        other.address = 0x9000;
        other.source = Some("sha256:second".into());
        let mut raw = raw(
            "x86:LE:32:default:gcc",
            None,
            vec![region("code", 0, 0x20, true), other],
        );
        raw.source_identity = "sha256:primary".into();
        let plan = Plan::new(&raw).unwrap();
        let mut missing = Vec::new();
        assert!(
            plan.write(&primary, &Default::default(), &mut missing)
                .is_err()
        );
        let others = [("sha256:second".to_owned(), second.clone().into())].into();
        let mut out = Vec::new();
        plan.write(&primary, &others, &mut out).unwrap();
        let file = object::File::parse(&*out).unwrap();
        use object::{Object, ObjectSection};
        let rom = file.section_by_name("rom").unwrap();
        assert_eq!(rom.address(), 0x9000);
        assert_eq!(rom.data().unwrap(), &second[4..12]);
        let code = file.section_by_name("code").unwrap();
        assert_eq!(code.data().unwrap(), &primary[..]);
    }
}
