//! The engine reads a raw image through an ELF container generated from its
//! interpretation, so Kuna's ordinary object loader sees what the user chose:
//! one segment per region with its permissions, zero-filled memory, parts of
//! the file left out or mapped twice, and the entry's instruction set as a
//! mapping hint rather than a mode painted over the whole image. That is what
//! lets discovery follow ARM/Thumb interworking, bound function extents and
//! keep strings in data regions, on every architecture the catalog offers.
//!
//! Containers are derived data, keyed by the raw image's identity (which
//! covers the source hash and every setting) and rebuilt when missing.
use crate::{Cancellation, Error, Result};
use kirin_domain::raw_image::{RawImage, RawRegion};
use std::{
    ffi::OsString,
    io::Write,
    path::{Path, PathBuf},
};

/// What Kuna is asked to read for a program, and the flags that go with it.
pub(crate) struct Input {
    pub path: PathBuf,
    pub args: Vec<OsString>,
    /// A decode container's layout, from which a window gets a slice.
    slices: Option<std::sync::Arc<Slices>>,
}

/// What a decode container holds, so a window can be read from a slice of
/// it: the engine's load scans its whole input (entries, strings), so a
/// 64 KiB window of 40 MiB of code cost 0.7 s, against 0.2 s from a slice.
struct Slices {
    header: Header,
    regions: Vec<RawRegion>,
    source: PathBuf,
    identity: String,
    /// The decode container's name, which names its slices.
    stem: String,
}

/// Slices are aligned in the address space and this long, plus `MARGIN`:
/// the largest window and the longest instruction, so a window up to 64 KiB
/// starting anywhere in a slice lies within it with every byte it decodes.
const SLICE: u64 = 1 << 20;
const MARGIN: u64 = 64 * 1024 + 64;

impl Input {
    pub fn args(&self) -> impl Iterator<Item = &std::ffi::OsStr> {
        self.args.iter().map(OsString::as_os_str)
    }

    /// The input to decode `range` from: for a decode container, the slice
    /// holding the range, written the first time a window needs it; else
    /// this input. A slice holds the same bytes at the same addresses under
    /// the same ELF header, so the engine decodes them alike.
    pub fn window(&self, range: &std::ops::Range<u64>, cancel: &Cancellation) -> Result<Input> {
        let whole = || Input {
            path: self.path.clone(),
            args: self.args.clone(),
            slices: None,
        };
        let Some(slices) = &self.slices else {
            return Ok(whole());
        };
        let start = range.start - range.start % SLICE;
        let end = start.saturating_add(SLICE + MARGIN);
        if range.end.saturating_sub(range.start) > MARGIN - 64 || range.end > end - 64 {
            return Ok(whole());
        }
        let regions: Vec<RawRegion> = slices
            .regions
            .iter()
            .filter_map(|region| {
                let address = region.address?;
                let from = address.max(start);
                let to = address.saturating_add(region.length).min(end);
                (from < to).then(|| RawRegion {
                    offset: region.offset + (from - address),
                    length: to - from,
                    address: Some(from),
                    ..region.clone()
                })
            })
            .collect();
        if regions.is_empty() {
            return Ok(whole());
        }
        let plan = Plan::layout(slices.header, None, regions, None)?;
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

/// The engine input for `program`, loaded from `source`. Objects are read as
/// they are; a raw image is read through its container.
pub(crate) fn input(
    source: &Path,
    program: &kirin_domain::program::Program,
    cancel: &Cancellation,
) -> Result<Input> {
    match &program.raw_image {
        None => Ok(Input {
            slices: None,
            path: source.into(),
            // A static library's member is selected by the engine.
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
    let plan = Plan::new(raw, length)?;
    let hash = image
        .strip_prefix("sha256:")
        .filter(|hash| hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or_else(|| Error::Protocol("Invalid raw image identity".into()))?;
    let directory = directory();
    let path = directory.join(format!("{hash}.elf"));
    if !plan.matches(&path) {
        let source = crate::source::verified(source, &raw.source_identity, cancel)?;
        let others = crate::raw_image::other_files(raw)?;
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

/// The engine input for decoding `program`'s code. A native ELF is read
/// through a container of its own executable memory, at the same addresses
/// and under the same ELF machine (a PE's: `pe_header`), so the engine
/// picks the same language:
/// decoding needs only bytes at addresses, while loading the whole file
/// (symbols, debug info, runtime metadata) costs seconds per run on a large
/// binary (2.9 s against 0.07 s for one window of a 113 MB Go executable).
/// Discovery, strings and decompiling read the file itself ([`input`]).
/// 32-bit ARM keeps the file: its decoding follows the ARM/Thumb context
/// that load-time discovery sets from the file's mapping symbols.
pub(crate) fn decode_input(
    source: &Path,
    program: &kirin_domain::program::Program,
    cancel: &Cancellation,
) -> Result<Input> {
    if program.raw_image.is_some()
        || program.member.is_some()
        || program.relocatable
        // ARM's mapping symbols, which set ARM or Thumb, stay in the file.
        || program.arm32()
    {
        return input(source, program, cancel);
    }
    let Some(header) = elf_header(source)?.or(pe_header(source)?) else {
        return input(source, program, cancel);
    };
    let regions = executable_regions(program);
    if regions.is_empty() {
        return input(source, program, cancel);
    }
    // Named by the file and the layout, so a different reading of the same
    // file gets its own container.
    let mut hash = <sha2::Sha256 as sha2::Digest>::new();
    sha2::Digest::update(&mut hash, b"kirin.decode-input.v1\0");
    sha2::Digest::update(&mut hash, program.image.as_bytes());
    for region in &regions {
        sha2::Digest::update(
            &mut hash,
            format!(
                "\0{:x},{:x},{:x}",
                region.address.unwrap_or_default(),
                region.offset,
                region.length
            )
            .as_bytes(),
        );
    }
    let plan = Plan::layout(header, None, regions.clone(), None)?;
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

/// The ELF header a PE file's code decodes under: the ELF machine of its
/// COFF machine, for which the engine picks the same processor language
/// (the compiler specification differs, which a decode does not read).
/// The whole file costs 0.57 s a window on a 10 MB PE, a slice 0.16 s.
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

/// The class, byte order, machine and flags of an ELF file.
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

/// The file-backed executable memory of a program read from its own file,
/// as regions at their addresses with their file offsets.
fn executable_regions(program: &kirin_domain::program::Program) -> Vec<RawRegion> {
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
                address: Some(start),
                initialized: None,
                source: None,
            });
        }
    }
    regions
}

fn directory() -> PathBuf {
    if let Some(path) = std::env::var_os("KIRIN_ENGINE_INPUTS") {
        return path.into();
    }
    std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("LOCALAPPDATA").map(PathBuf::from))
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache")))
        .unwrap_or_else(std::env::temp_dir)
        .join("kirin/engine-inputs-v1")
}

/// ELF machine values Kuna's loader recognizes for a catalog processor. Any
/// other processor is still loaded under the explicit `--target` language.
fn machine(target: &str, wide: bool) -> (u16, u32) {
    let processor = target.split(':').next().unwrap_or_default();
    match processor {
        "x86" if wide => (62, 0),
        "x86" => (3, 0),
        // EABI version 5, as toolchains emit; without it Kuna assumes an older ABI.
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

/// The ELF header fields that choose the engine's language.
#[derive(Clone, Copy)]
struct Header {
    wide: bool,
    big: bool,
    machine: u16,
    flags: u32,
}

/// A container's layout, computed without reading the source.
struct Plan {
    wide: bool,
    big: bool,
    machine: u16,
    flags: u32,
    entry: u64,
    segments: Vec<Segment>,
    sections: Vec<Section>,
    symbols: Vec<Symbol>,
    names: Vec<u8>,
    strings: Vec<u8>,
    tables: u64,
    headers: u64,
    length: u64,
}
struct Segment {
    region: RawRegion,
    start: u64,
    /// Where the region's file bytes go in the container.
    offset: u64,
}
struct Section {
    name: u32,
    kind: u32,
    flags: u64,
    address: u64,
    offset: u64,
    size: u64,
    link: u32,
    info: u32,
    align: u64,
    entry_size: u64,
}
struct Symbol {
    name: u32,
    value: u64,
    section: u16,
}

const SEGMENT_ALIGN: u64 = 16;
const PT_LOAD: u32 = 1;
const SHT_PROGBITS: u32 = 1;
const SHT_SYMTAB: u32 = 2;
const SHT_STRTAB: u32 = 3;
const SHT_NOBITS: u32 = 8;
const SHF_WRITE: u64 = 1;
const SHF_ALLOC: u64 = 2;
const SHF_EXECINSTR: u64 = 4;

impl Plan {
    fn new(raw: &RawImage, length: u64) -> Result<Self> {
        let (target, isa) = raw
            .target_settings()
            .map_err(|e| Error::Unsupported(e.into()))?;
        let wide = raw.address_bits().is_some_and(|bits| bits > 32);
        let (machine, flags) = machine(target, wide);
        let mut regions = raw.mapped_regions(length);
        // Absent means the imported file, however the region names it.
        for region in &mut regions {
            region.source = region.other_source(raw).map(str::to_owned);
            region.address = Some(region.start(raw.base));
        }
        // The entry's instruction set, as an ARM mapping symbol (at the first
        // code without an entry). Kuna follows mode switches from there,
        // unlike `--isa`, which paints every byte.
        let mapping = target
            .starts_with("ARM:")
            .then_some(if isa == Some("thumb") {
                &b"$t\0"[..]
            } else {
                &b"$a\0"[..]
            });
        Self::layout(
            Header {
                wide,
                big: target.split(':').nth(1) == Some("BE"),
                machine,
                flags,
            },
            raw.entry,
            regions,
            mapping,
        )
    }

    /// The layout of `regions` (each at its `address`, reading its file
    /// bytes from `offset`), with an optional ARM mapping symbol at the
    /// entry (else the first code).
    fn layout(
        header_fields: Header,
        entry: Option<u64>,
        mut regions: Vec<RawRegion>,
        mapping: Option<&'static [u8]>,
    ) -> Result<Self> {
        let Header {
            wide,
            big,
            machine,
            flags,
        } = header_fields;
        let (header, program_header, section_header) =
            if wide { (64, 56, 64) } else { (52, 32, 40) };
        regions.sort_by_key(|r| r.start(0));
        let mut names = vec![0u8];
        let mut name = |text: &str| {
            let at = names.len() as u32;
            names.extend_from_slice(text.as_bytes());
            names.push(0);
            at
        };
        let mut cursor = header + program_header * regions.len() as u64;
        let mut segments = Vec::new();
        let mut sections = vec![Section {
            name: 0,
            kind: 0,
            flags: 0,
            address: 0,
            offset: 0,
            size: 0,
            link: 0,
            info: 0,
            align: 0,
            entry_size: 0,
        }];
        for region in regions {
            let start = region.start(0);
            // Offsets agree with addresses modulo the segment alignment.
            cursor += start.wrapping_sub(cursor) % SEGMENT_ALIGN;
            let flags = SHF_ALLOC
                | if region.writable { SHF_WRITE } else { 0 }
                | if region.executable { SHF_EXECINSTR } else { 0 };
            let loaded = region.file_length();
            let label = name(&region.name);
            if loaded > 0 {
                sections.push(Section {
                    name: label,
                    kind: SHT_PROGBITS,
                    flags,
                    address: start,
                    offset: cursor,
                    size: loaded,
                    link: 0,
                    info: 0,
                    align: 1,
                    entry_size: 0,
                });
            }
            if loaded < region.length {
                sections.push(Section {
                    name: label,
                    kind: SHT_NOBITS,
                    flags,
                    address: start + loaded,
                    offset: cursor + loaded,
                    size: region.length - loaded,
                    link: 0,
                    info: 0,
                    align: 1,
                    entry_size: 0,
                });
            }
            segments.push(Segment {
                region,
                start,
                offset: cursor,
            });
            cursor += loaded;
        }
        let mut strings = vec![0u8];
        let mut symbols = Vec::new();
        let code = |s: &Section| s.kind == SHT_PROGBITS && s.flags & SHF_EXECINSTR != 0;
        let marked = match entry {
            Some(entry) => sections
                .iter()
                .position(|s| code(s) && s.address <= entry && entry - s.address < s.size)
                .map(|index| (index, entry)),
            None => sections
                .iter()
                .position(code)
                .map(|index| (index, sections[index].address)),
        };
        if let Some(symbol) = mapping
            && let Some((index, value)) = marked
        {
            symbols.push(Symbol {
                name: strings.len() as u32,
                value,
                section: u16::try_from(index)
                    .map_err(|_| Error::Unsupported("Too many memory regions".into()))?,
            });
            strings.extend_from_slice(symbol);
        }
        let symtab = name(".symtab");
        let strtab = name(".strtab");
        let shstrtab = name(".shstrtab");
        let symbol_size: u64 = if wide { 24 } else { 16 };
        let tables = cursor.next_multiple_of(8);
        let symbols_at = tables;
        let strings_at = symbols_at + symbol_size * (symbols.len() as u64 + 1);
        let names_at = strings_at + strings.len() as u64;
        let headers = (names_at + names.len() as u64).next_multiple_of(8);
        let first_table = sections.len() as u32;
        sections.push(Section {
            name: symtab,
            kind: SHT_SYMTAB,
            flags: 0,
            address: 0,
            offset: symbols_at,
            size: strings_at - symbols_at,
            link: first_table + 1,
            // Every symbol is local.
            info: symbols.len() as u32 + 1,
            align: 8,
            entry_size: symbol_size,
        });
        sections.push(Section {
            name: strtab,
            kind: SHT_STRTAB,
            flags: 0,
            address: 0,
            offset: strings_at,
            size: strings.len() as u64,
            link: 0,
            info: 0,
            align: 1,
            entry_size: 0,
        });
        sections.push(Section {
            name: shstrtab,
            kind: SHT_STRTAB,
            flags: 0,
            address: 0,
            offset: names_at,
            size: names.len() as u64,
            link: 0,
            info: 0,
            align: 1,
            entry_size: 0,
        });
        if sections.len() >= 0xff00 {
            return Err(Error::Unsupported("Too many memory regions".into()));
        }
        let length = headers + section_header * sections.len() as u64;
        Ok(Self {
            wide,
            big,
            machine,
            flags,
            entry: entry.unwrap_or(0),
            segments,
            sections,
            symbols,
            names,
            strings,
            tables,
            headers,
            length,
        })
    }

    /// A container already written for this identity; its name covers the content.
    fn matches(&self, path: &Path) -> bool {
        let Ok(mut file) = std::fs::File::open(path) else {
            return false;
        };
        let mut header = Vec::new();
        file.metadata().is_ok_and(|m| m.len() == self.length)
            && std::io::Read::read_to_end(&mut std::io::Read::take(&mut file, 64), &mut header)
                .is_ok()
            && header == self.header()[..header.len()]
    }

    fn header(&self) -> Vec<u8> {
        let mut out = Writer::new(self.big, self.wide);
        out.bytes(b"\x7fELF");
        out.bytes(&[
            if self.wide { 2 } else { 1 },
            if self.big { 2 } else { 1 },
            1,
            0,
        ]);
        out.bytes(&[0; 8]);
        out.u16(2); // executable
        out.u16(self.machine);
        out.u32(1);
        out.word(self.entry);
        out.word(if self.wide { 64 } else { 52 });
        out.word(self.headers);
        out.u32(self.flags);
        out.u16(if self.wide { 64 } else { 52 });
        out.u16(if self.wide { 56 } else { 32 });
        out.u16(self.segments.len() as u16);
        out.u16(if self.wide { 64 } else { 40 });
        out.u16(self.sections.len() as u16);
        out.u16(self.sections.len() as u16 - 1);
        for segment in &self.segments {
            let region = &segment.region;
            let flags = u32::from(region.readable) << 2
                | u32::from(region.writable) << 1
                | u32::from(region.executable);
            out.u32(PT_LOAD);
            if self.wide {
                out.u32(flags);
            }
            out.word(segment.offset);
            out.word(segment.start);
            out.word(segment.start);
            out.word(region.file_length());
            out.word(region.length);
            if !self.wide {
                out.u32(flags);
            }
            out.word(SEGMENT_ALIGN);
        }
        out.buffer
    }

    /// Writes the container: `primary` is the imported file, `others` every
    /// other file a region reads.
    fn write(
        &self,
        primary: &[u8],
        others: &std::collections::BTreeMap<String, kirin_domain::bytes::Bytes>,
        out: &mut impl Write,
    ) -> Result<()> {
        let mut written = 0u64;
        let mut emit = |out: &mut dyn Write, bytes: &[u8], at: u64| -> Result<()> {
            if at < written {
                return Err(Error::Protocol("Container layout overlaps".into()));
            }
            out.write_all(&vec![0; (at - written) as usize])?;
            out.write_all(bytes)?;
            written = at + bytes.len() as u64;
            Ok(())
        };
        emit(out, &self.header(), 0)?;
        for segment in &self.segments {
            let start = usize::try_from(segment.region.offset)
                .map_err(|_| Error::Unsupported("File offset exceeds this platform".into()))?;
            let end = start
                + usize::try_from(segment.region.file_length())
                    .map_err(|_| Error::Unsupported("Region exceeds this platform".into()))?;
            let source: &[u8] = match &segment.region.source {
                None => primary,
                Some(id) => others.get(id).ok_or_else(|| {
                    Error::Protocol("A region reads a file that is unavailable".into())
                })?,
            };
            let bytes = source
                .get(start..end)
                .ok_or_else(|| Error::Protocol("Region lies outside the file".into()))?;
            emit(out, bytes, segment.offset)?;
        }
        let mut tables = Writer::new(self.big, self.wide);
        let symbol = |tables: &mut Writer, name: u32, value: u64, section: u16| {
            tables.u32(name);
            if tables.wide {
                tables.bytes(&[0, 0]);
                tables.u16(section);
                tables.word(value);
                tables.word(0);
            } else {
                tables.word(value);
                tables.word(0);
                tables.bytes(&[0, 0]);
                tables.u16(section);
            }
        };
        symbol(&mut tables, 0, 0, 0);
        for s in &self.symbols {
            symbol(&mut tables, s.name, s.value, s.section);
        }
        tables.bytes(&self.strings);
        tables.bytes(&self.names);
        emit(out, &tables.buffer, self.tables)?;
        let mut headers = Writer::new(self.big, self.wide);
        for s in &self.sections {
            headers.u32(s.name);
            headers.u32(s.kind);
            headers.word(s.flags);
            headers.word(s.address);
            headers.word(s.offset);
            headers.word(s.size);
            headers.u32(s.link);
            headers.u32(s.info);
            headers.word(s.align);
            headers.word(s.entry_size);
        }
        emit(out, &headers.buffer, self.headers)?;
        if written != self.length {
            return Err(Error::Protocol(
                "Container length disagrees with its layout".into(),
            ));
        }
        Ok(())
    }
}

struct Writer {
    big: bool,
    wide: bool,
    buffer: Vec<u8>,
}
impl Writer {
    fn new(big: bool, wide: bool) -> Self {
        Self {
            big,
            wide,
            buffer: Vec::new(),
        }
    }
    fn bytes(&mut self, bytes: &[u8]) {
        self.buffer.extend_from_slice(bytes);
    }
    fn u16(&mut self, value: u16) {
        let bytes = if self.big {
            value.to_be_bytes()
        } else {
            value.to_le_bytes()
        };
        self.bytes(&bytes);
    }
    fn u32(&mut self, value: u32) {
        let bytes = if self.big {
            value.to_be_bytes()
        } else {
            value.to_le_bytes()
        };
        self.bytes(&bytes);
    }
    /// An address-sized field. ELF32 fields were validated to fit.
    fn word(&mut self, value: u64) {
        if self.wide {
            let bytes = if self.big {
                value.to_be_bytes()
            } else {
                value.to_le_bytes()
            };
            self.bytes(&bytes);
        } else {
            self.u32(value as u32);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use object::{Object, ObjectSection, ObjectSegment, ObjectSymbol};

    fn raw(target: &str, isa: Option<&str>, regions: Vec<RawRegion>) -> RawImage {
        RawImage {
            target: target.into(),
            isa: isa.map(str::to_owned),
            base: 0x8000,
            entry: Some(0x8004),
            block_name: "image".into(),
            writable: false,
            source_identity: String::new(),
            regions,
        }
    }
    fn region(name: &str, offset: u64, length: u64, executable: bool) -> RawRegion {
        RawRegion {
            name: name.into(),
            offset,
            length,
            readable: true,
            writable: !executable,
            executable,
            address: None,
            initialized: None,
            source: None,
        }
    }
    fn build(raw: &RawImage, source: &[u8]) -> Vec<u8> {
        let plan = Plan::new(raw, source.len() as u64).unwrap();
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
                        address: Some(0x2_0000),
                        initialized: Some(0x8),
                        source: None,
                        ..region("data", 0x30, 0x100, false)
                    },
                ],
            );
            let bytes = build(&raw, &source);
            let file = object::File::parse(bytes.as_slice()).unwrap();
            assert_eq!(file.is_little_endian(), !big);
            assert_eq!(file.entry(), 0x8004);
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
                object::SectionFlags::Elf { sh_flags } if sh_flags & SHF_EXECINSTR != 0
            ));
            let symbols: Vec<_> = file
                .symbols()
                .map(|s| (s.name().unwrap().to_owned(), s.address()))
                .collect();
            if big {
                assert!(symbols.is_empty());
            } else {
                assert_eq!(symbols, [("$t".to_owned(), 0x8004)]);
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
        let image = crate::raw_image::identity(&raw).unwrap();
        // SAFETY: tests that read this variable run in this process only here.
        unsafe { std::env::set_var("KIRIN_ENGINE_INPUTS", dir.path().join("inputs")) };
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
        other.address = Some(0x9000);
        other.source = Some("sha256:second".into());
        let mut raw = raw(
            "x86:LE:32:default:gcc",
            None,
            vec![region("code", 0, 0x20, true), other],
        );
        raw.source_identity = "sha256:primary".into();
        let plan = Plan::new(&raw, primary.len() as u64).unwrap();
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
