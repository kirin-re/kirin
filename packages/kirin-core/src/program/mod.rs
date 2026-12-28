//! Immutable snapshots of one analysis of a program.
//!
//! Kirin builds each [`Program`] snapshot from loader metadata and engine analysis results. The
//! instruction list, function index, and other large fields are shared between clones so that
//! cloning a program is cheap.
//!
//! The `instructions` and `references` submodules provide the shared storage for those parts.

mod instructions;
mod peripherals;
mod references;

pub use instructions::Instructions;
pub use references::{InstructionReference, InstructionReferences, WalkedInstruction, WalkedTable};

use crate::{
    Location,
    data::{DataLayout, DataType},
};

use serde::{Deserialize, Serialize};
use std::ops::Range;

//
// MARK: Image model
//
/// Memory region of the loaded image.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Region {
    /// Name of the region. For a section, this is the section name (e.g. `.text`).
    pub name: String,
    /// Address of the first byte.
    pub start: u64,
    /// Length in bytes.
    pub length: u64,
    /// If true, the region can be read. A deserialized region without this field is readable.
    #[serde(default = "default_readable")]
    pub readable: bool,
    /// If true, the region can be written.
    #[serde(default)]
    pub writable: bool,
    /// If true, the region can be executed.
    pub executable: bool,
}

fn default_readable() -> bool {
    true
}

impl Region {
    /// Returns the exclusive end address, or `None` if it overflows.
    pub fn end(&self) -> Option<u64> {
        self.start.checked_add(self.length)
    }

    /// Returns `true` if `address` lies inside the region.
    pub fn contains(&self, address: u64) -> bool {
        address >= self.start && address - self.start < self.length
    }
}

/// Section of a relocatable object and the address where the engine placed it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObjectSection {
    /// Index of the section in the object file.
    pub index: usize,
    /// Address where the engine placed the section.
    pub start: u64,

    /// Length of the section in memory.
    ///
    /// The engine limits the length of a section that has no bytes in the file.
    pub length: u64,
}

/// Block of loaded memory. It consists of bytes from a file followed by an implicit zero-filled
/// tail.
///
/// An address outside every block is unavailable, not zero.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MemoryBlock {
    /// Starting address of the block.
    pub start: u64,

    /// Length of the block in memory. It includes the zero-filled tail after `bytes`.
    pub length: u64,
    /// Offset in the source file that `start` maps to.
    pub file_offset: u64,

    /// Content identity (`sha256:<hex>`) of the file that contains `file_offset`.
    ///
    /// `None` means the primary binary.
    #[serde(default)]
    pub source: Option<String>,

    /// Bytes of the block from the file.
    ///
    /// Usually a range of the memory-mapped source file, so no bytes are copied.
    pub bytes: crate::bytes::Bytes,
}

/// Bytes that the loader writes over the file's bytes at load time. A relocated pointer is one
/// example.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoadFixup {
    /// Address the loader writes `bytes` to.
    pub address: u64,
    /// Bytes written at `address`.
    pub bytes: Vec<u8>,
}

/// Kind of access to an address by an instruction or a data item.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ReferenceKind {
    /// Kind not known. This is the default.
    #[default]
    Unknown,
    /// Calls a function.
    Call,
    /// Jumps unconditionally.
    Branch,
    /// Jumps only when a condition holds.
    ConditionalBranch,
    /// Reads memory at the address.
    Read,
    /// Writes memory at the address.
    Write,

    /// Forms an address without dereferencing its contents.
    Address,

    /// Stores the address as a pointer value in defined data.
    Pointer,
}

/// Memory access made by an instruction.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryReference {
    /// Address of the memory the instruction accesses.
    pub address: u64,
    /// Kind of access.
    pub kind: ReferenceKind,

    /// Number of bytes accessed.
    ///
    /// Zero if the size is unknown or if the instruction only forms an address.
    #[serde(default)]
    pub size: u8,
}

/// Decoded machine instruction.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Instruction {
    /// Starting address of the instruction.
    pub address: u64,
    /// Encoded bytes of the instruction.
    pub bytes: crate::encoding::InstructionBytes,
    /// Mnemonic such as `mov`.
    ///
    /// It is stored as an `Arc<str>` so that cloned snapshots and their listing rows share the
    /// text.
    pub mnemonic: std::sync::Arc<str>,
    /// Operand text such as `rbp, rsp`.
    pub operands: std::sync::Arc<str>,

    /// Target address of the instruction, such as the destination of a branch or call.
    pub target: Option<u64>,

    /// Kind of reference that `target` is.
    ///
    /// A `Call` without a `target` is a computed call, which goes through a pointer in memory or in
    /// a register.
    #[serde(default)]
    pub reference_kind: ReferenceKind,
    /// Memory accesses the instruction makes.
    #[serde(default)]
    pub memory_references: crate::encoding::References,

    /// If true, the instruction only fills space. Alignment padding is one example.
    ///
    /// Analysis determines this from the instruction's p-code so that the same rule applies to every
    /// instruction set. An instruction is filler if it changes no register, flag, or memory, as
    /// `nop` does. It is also filler if it only raises a trap and execution does not continue after
    /// it, as with x86 `int3` and ARM `udf`.
    #[serde(default)]
    pub filler: bool,

    /// Compact encoded operand pieces tiling `operands`.
    #[serde(default)]
    pub operand_pieces: crate::encoding::OperandPieces,
}

/// Byte span and kind of one piece of an instruction's operand text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OperandPiece {
    /// Byte start offset within [`Instruction::operands`].
    pub start: u16,
    /// Byte end offset within [`Instruction::operands`].
    pub end: u16,
    /// What the piece denotes.
    pub kind: OperandPieceKind,
}

/// Category of an [`OperandPiece`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum OperandPieceKind {
    /// Literal text such as punctuation, size keywords, or condition names.
    Text,
    /// Register name as printed by SLEIGH, with its register-space storage.
    Register {
        /// Byte offset within the processor's `"register"` address space.
        offset: u64,
        /// Register width in bytes.
        size: u32,
    },
    /// Scalar immediate encoded by the instruction.
    Constant {
        /// SLEIGH's signed 64-bit constant value.
        value: i64,
    },
    /// Memory or branch target address.
    Address {
        /// Target byte offset.
        offset: u64,
        /// If true, the address refers to code rather than data.
        code: bool,
        /// If true, the instruction dereferences the address.
        deref: bool,
    },
}

impl Instruction {
    /// Returns `true` if the instruction calls an address that it computes, as `call [slot]` does.
    pub fn computed_call(&self) -> bool {
        self.reference_kind == ReferenceKind::Call && self.target.is_none()
    }
}

/// Function found by analysis.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Function {
    /// Name of the function. `name_source` is the origin of the name.
    pub name: String,
    /// Starting address of the function.
    pub start: u64,

    /// Exclusive end of the function extent.
    pub end: u64,
    /// Basic blocks of the function.
    pub blocks: Vec<Block>,

    /// Instruction set that analysis chose for the function.
    ///
    /// This is set on a target with several instruction sets. On ARM, it is `"arm"` or `"thumb"`.
    /// If `None`, the function uses the default instruction set of the image.
    #[serde(default)]
    pub isa: Option<String>,

    /// If true, the function never returns. A call to it therefore does not fall through.
    ///
    /// The engine reports some of these functions, for example the import stub of `exit`. Analysis
    /// infers the others from their blocks.
    #[serde(default)]
    pub noreturn: bool,

    /// Origin of `name`.
    ///
    /// User renames are stored in project knowledge and override this name.
    #[serde(default)]
    pub name_source: NameSource,
}

/// Origin of a function's name.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum NameSource {
    /// Name that analysis generated (`sub_401000`, or `entry` in a raw image).
    ///
    /// The function has no name of its own.
    #[default]
    Generated,

    /// Name from the symbols of the program.
    ///
    /// The symbols come from symbol tables, exports, loader labels, and metadata that the engine
    /// reads. The Go function table is one such source of metadata.
    Symbol,

    /// Name from the debug info of the program.
    Debug,

    /// Name from a signature file match. The match is stored in `Program::library_functions`.
    Library,
}

impl NameSource {
    /// Returns `true` for [`NameSource::Generated`].
    pub fn is_generated(&self) -> bool {
        *self == Self::Generated
    }
}

/// Basic block of a function. The block spans `start..end`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Block {
    /// Starting address of the block.
    pub start: u64,
    /// Exclusive end address of the block.
    pub end: u64,
    /// Edges that leave the block.
    pub edges: Vec<Edge>,

    /// If true, the block ends in a predicated return such as ARM `popeq {r4,pc}`.
    ///
    /// Such a block still has an edge to the next block, so its edges alone do not show that it can
    /// leave the function.
    pub predicated_return: bool,
}

/// Control-flow edge from a basic block.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Edge {
    /// Start of the destination block.
    pub destination: u64,

    /// Kind of flow along the edge. Examples are `jump`, `true`, and `false`.
    pub label: String,
}

/// Data item defined at an address.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DefinedData {
    /// Starting address of the item.
    pub address: u64,
    /// Bytes of the item.
    pub bytes: Vec<u8>,
    /// Label of the item.
    pub label: String,

    /// Listing text of the value.
    pub display: String,
    /// Type that `bytes` are read as.
    #[serde(default)]
    pub kind: DataType,
}

/// Alternative mapping of memory that the loader reported in another address space.
///
/// Analysis facts in `Program` apply only to its primary address space. The bytes of an overlay can
/// be inspected without being rebound to the primary space.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MemoryOverlay {
    /// Name of the mapping.
    pub name: String,
    /// Address space of the overlay.
    pub address_space: String,
    /// Regions of the overlay's address space.
    pub regions: Vec<Region>,
    /// Memory blocks of the overlay's address space.
    pub memory: Vec<MemoryBlock>,
}

/// Member of a static library (`ar` archive) that a program was loaded from.
///
/// The program's bytes come from the archive, while its identity comes from the member.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ArchiveMember {
    /// Content identity of the containing archive.
    pub archive: String,

    /// Selector that the engine uses to find the member.
    ///
    /// This is the member name, or `name#K` for the K-th of several members with one name.
    pub selector: String,
}

//
// MARK: Program snapshot
//

/// Immutable snapshot of a loaded and analyzed program.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Program {
    /// Loader configuration of a raw image. It is `None` for a recognized format.
    #[serde(default)]
    pub raw_image: Option<crate::raw_image::RawImage>,

    /// Archive member that the program was loaded from. It is set only for a member of a static
    /// library.
    #[serde(default)]
    pub member: Option<ArchiveMember>,

    /// Content identity of the program in the form `sha256:<hex>`.
    pub id: String,
    /// Name of the loaded file.
    pub name: String,
    /// Name of the program's primary address space (`ram` for a loaded program).
    pub address_space: String,
    /// Architecture name from the loader (`Arm` for 32-bit ARM).
    pub architecture: String,

    /// Address the program view selects when the program first opens.
    ///
    /// It is the container entry point, the first executable region of a relocatable object
    /// or a raw image, or the entry set in the analysis options for a raw image.
    pub entry: u64,

    /// Engine language used to decode the program, in the form
    /// `processor:endian:size:variant:compiler`.
    ///
    /// Engine discovery reports it. It is `None` before analysis and when discovery found no
    /// functions. It is also `None` for a raw image, whose target comes from the memory map.
    #[serde(default)]
    pub language: Option<String>,

    /// Pointer width and byte order used to interpret data.
    #[serde(default)]
    pub layout: DataLayout,

    /// Revision of the snapshot. A snapshot that replaces an earlier one has a higher revision.
    pub revision: u64,

    /// Primary ranges whose backing differs from the original loader mapping.
    ///
    /// Disassembly and decompilation are unavailable inside them.
    #[serde(default)]
    pub analysis_exclusions: Vec<Range<u64>>,
    /// Regions of the primary address space.
    pub regions: Vec<Region>,
    /// Overlays of other address spaces. Alternative ELF mappings are stored as overlays.
    #[serde(default)]
    pub overlays: Vec<MemoryOverlay>,
    /// Mapped bytes of the program.
    ///
    /// The blocks are ranges of the memory-mapped source file, so they are not stored in the
    /// analysis cache. They are rebuilt from the source file when a cached analysis is restored.
    #[serde(skip)]
    pub memory: Vec<MemoryBlock>,

    /// Load-time fixups, which are bytes that differ from the file. They are sorted by address.
    ///
    /// `memory` already contains them. They are also stored here because `memory` is rebuilt from
    /// the source file when a cached analysis is restored.
    #[serde(default)]
    pub load_fixups: Vec<LoadFixup>,
    /// Loader facts about data that analysis uses to rebuild automatic data.
    #[serde(default)]
    pub evidence: crate::data::DataEvidence,

    /// Imports and exports from the loader's metadata.
    #[serde(default)]
    pub linkage: crate::linkage::Linkage,
    /// Functions that analysis found. They are indexed for [`Program::function_at`].
    pub functions: Functions,
    /// Decoded instructions sorted by address. [`Program::byte_at`] and other lookups depend on
    /// this order.
    pub instructions: Instructions,

    /// References of the instructions that the engine's reference walk found.
    #[serde(default)]
    pub references: InstructionReferences,

    /// Defined data items sorted by address.
    ///
    /// The list is shared between clones of the program. Code that changes it copies it first with
    /// [`Arc::make_mut`].
    ///
    /// [`Arc::make_mut`]: std::sync::Arc::make_mut
    pub data: std::sync::Arc<Vec<DefinedData>>,

    /// Types of the program, taken from the debug info by [`Program::set_debug`].
    ///
    /// Classification adds the user types from project knowledge on top of them. The field is never
    /// stored in the analysis cache, because it is derived from `debug` and the project database.
    #[serde(skip)]
    pub types: std::sync::Arc<crate::types::TypeTable>,

    /// Debug info of the program (types, signatures, globals, and locals).
    ///
    /// `Knowledge::types` combines debug and user types. Analysis caches this field and rebuilds
    /// it.
    #[serde(default)]
    pub debug: std::sync::Arc<crate::types::DebugInfo>,

    /// User analysis seeds used to start this analysis, matching `Knowledge::seeds`.
    ///
    /// Each seed is an address with an optional instruction set. The field is derived state. If the
    /// project no longer has the same seeds, the analysis is rebuilt.
    #[serde(default)]
    pub seeds: std::collections::BTreeMap<u64, Option<String>>,

    /// Addresses inside functions, other than their starts, where control flow enters.
    ///
    /// Other code jumps to these addresses inside the unwind extent of a function. For example, a
    /// hot function jumps into the cold fragment (`name.cold`) that the compiler split off. The
    /// engine makes each such target a function. Kirin attaches each target to the unwind
    /// entry's function and also decodes from each target. The loader finds these addresses, and
    /// analysis rebuilds them.
    #[serde(default)]
    pub inner_entries: std::collections::BTreeSet<u64>,

    /// Loader symbol names keyed by address.
    ///
    /// Besides the names of functions and data, the map contains plain labels (e.g. the
    /// untyped labels of an assembly file).
    #[serde(default)]
    pub labels: std::collections::BTreeMap<u64, String>,

    /// Laid-out sections of a relocatable object. Entries are sorted by address.
    ///
    /// A relocatable object has no addresses of its own. Its memory is read from the file at these
    /// places. The list is empty for every other program.
    #[serde(default)]
    pub object_sections: Vec<ObjectSection>,

    /// If true, code accesses its data only through PC-relative addresses.
    ///
    /// This is true for an ELF shared object or PIE. In other programs, an immediate inside the
    /// mapped image is an address. These include raw images, laid-out objects, fixed-address ELF
    /// executables, and PE images.
    #[serde(default)]
    pub position_independent: bool,

    /// Options of the automatic analysis that produced this snapshot.
    ///
    /// It is `None` while the program is only loaded and discovery has not run yet. A loaded
    /// program has its bytes, regions, and loader symbols.
    #[serde(default)]
    pub analysis: Option<crate::analysis::AnalysisOptions>,

    /// Functions whose names come from a signature match rather than the loader.
    ///
    /// Keyed by start address.
    #[serde(default)]
    pub library_functions: std::collections::BTreeMap<u64, crate::analysis::LibraryMatch>,

    /// Function starts already matched against the configured signature files.
    ///
    /// Background decoding matches again only once it finds other starts.
    #[serde(default)]
    pub identified: std::collections::BTreeSet<u64>,

    /// Addresses that the user named. The listing shows a label row above the instruction at
    /// each one.
    ///
    /// Classification fills this from the project, so it is not part of a saved analysis.
    #[serde(skip)]
    pub user_labels: std::collections::BTreeSet<u64>,

    /// Peripheral registers from the configured SVD file. Entries are sorted by address.
    ///
    /// Each one is a data symbol whose size is the register width. The decompiler reads the same
    /// file and gives the registers the same names.
    #[serde(default)]
    pub peripheral_registers: std::sync::Arc<Vec<crate::data::DataSymbol>>,
}

/// Instruction or data item of a program. [`Program::objects`] returns these.
///
/// Each object borrows its item, so sorting a list of objects copies no instruction or data text.
#[derive(Clone, Copy, Debug)]
pub enum AnalysisObject<'a> {
    /// Instruction at a given index in the program's instruction list.
    Instruction(usize, &'a Instruction),
    /// Data item defined at the address.
    Data(&'a DefinedData),
}

impl AnalysisObject<'_> {
    /// Returns the address of the object.
    pub fn address(&self) -> u64 {
        match self {
            Self::Instruction(_, value) => value.address,
            Self::Data(value) => value.address,
        }
    }

    /// Returns the length of the object in bytes.
    pub fn length(&self) -> u64 {
        match self {
            Self::Instruction(_, value) => value.bytes.len() as u64,
            Self::Data(value) => value.bytes.len() as u64,
        }
    }
}

impl Program {
    /// Returns the content identity of the file backing this program's bytes.
    pub fn source_identity(&self) -> &str {
        if let Some(member) = &self.member {
            return &member.archive;
        }
        self.raw_image
            .as_ref()
            .map_or(&self.id, |raw| &raw.source_identity)
    }
}

impl Program {
    //
    // MARK: Image queries
    //
    /// Reads the byte at `address` from the loaded image.
    ///
    /// Zero fill defined by the loader counts as part of the image. When no memory block contains
    /// the address, the byte is read from a decoded instruction or data item instead.
    pub fn byte_at(&self, address: u64) -> Option<u8> {
        if !self.regions.iter().any(|region| region.contains(address)) {
            return None;
        }

        if let Some(block) = self
            .memory
            .iter()
            .find(|block| address >= block.start && address - block.start < block.length)
        {
            let offset = address - block.start;
            return Some(
                usize::try_from(offset)
                    .ok()
                    .and_then(|offset| block.bytes.get(offset))
                    .copied()
                    .unwrap_or(0),
            );
        }

        // Decoded rows are sorted and do not overlap, so a binary search finds the row. Missing
        // backing is common in firmware MMIO regions. Scanning every decoded object for each
        // displayed unknown byte would make those views stall after analysis.
        let instruction = self.instructions.partition_point(|i| i.address <= address);

        instruction
            .checked_sub(1)
            .and_then(|index| {
                let instruction = &self.instructions[index];
                address
                    .checked_sub(instruction.address)
                    .and_then(|offset| usize::try_from(offset).ok())
                    .and_then(|offset| instruction.bytes.get(offset))
                    .copied()
            })
            .or_else(|| {
                let data = self.data.partition_point(|data| data.address <= address);
                data.checked_sub(1).and_then(|index| {
                    let data = &self.data[index];
                    address
                        .checked_sub(data.address)
                        .and_then(|offset| usize::try_from(offset).ok())
                        .and_then(|offset| data.bytes.get(offset))
                        .copied()
                })
            })
    }

    /// Returns the entry point that the analysis options set for a raw image.
    pub fn raw_entry(&self) -> Option<u64> {
        self.raw_image.as_ref()?;
        self.analysis.as_ref()?.entry
    }

    /// Returns `true` for 32-bit ARM.
    ///
    /// In a raw image, the architecture is a Sleigh language ID such as `ARM:LE:32:v8`. In
    /// other programs, it is the loader architecture `Arm`.
    pub fn arm32(&self) -> bool {
        self.architecture.starts_with("ARM") || self.architecture == "Arm"
    }

    /// Returns the data item starting at `address` (data items are sorted by address).
    pub fn data_at(&self, address: u64) -> Option<&DefinedData> {
        let index = self.data.partition_point(|d| d.address < address);
        self.data.get(index).filter(|d| d.address == address)
    }

    /// Returns the bytes in `range`.
    ///
    /// The bytes are borrowed when one memory block contains the whole range. Otherwise they are
    /// copied with `Program::read`.
    pub fn bytes(&self, range: Range<u64>) -> Option<std::borrow::Cow<'_, [u8]>> {
        let index = self
            .memory
            .partition_point(|block| block.start <= range.start)
            .checked_sub(1)?;
        let block = &self.memory[index];
        let from = usize::try_from(range.start - block.start).ok()?;
        let to = usize::try_from(range.end.checked_sub(block.start)?).ok()?;
        if from <= to && to <= block.bytes.len() && (to as u64) <= block.length {
            return Some(std::borrow::Cow::Borrowed(&block.bytes[from..to]));
        }
        self.read(range).map(std::borrow::Cow::Owned)
    }

    /// Copies the bytes of mapped `range`. Zero fill defined by the loader is included.
    ///
    /// Returns `None` if any byte of the range lies outside every memory block.
    pub fn read(&self, range: Range<u64>) -> Option<Vec<u8>> {
        let mut result =
            Vec::with_capacity(usize::try_from(range.end.checked_sub(range.start)?).ok()?);
        let mut cursor = range.start;
        let mut index = self
            .memory
            .partition_point(|block| block.start <= cursor)
            .checked_sub(1)?;

        while cursor < range.end {
            let block = self.memory.get(index)?;
            let offset = cursor
                .checked_sub(block.start)
                .filter(|o| *o < block.length)?;
            let end = range.end.min(block.start + block.length);
            let stored = usize::try_from(offset).ok()?.min(block.bytes.len());
            let stored_end = usize::try_from(end - block.start)
                .ok()?
                .min(block.bytes.len());
            result.extend_from_slice(&block.bytes[stored..stored_end]);
            result.resize(
                result.len() + (end - cursor) as usize - (stored_end - stored),
                0,
            );
            cursor = end;
            index += 1;
        }

        Some(result)
    }

    /// Sets the debug-info layer and copies its types into `types`.
    ///
    /// Classification adds user types on top of these types.
    pub fn set_debug(&mut self, debug: std::sync::Arc<crate::types::DebugInfo>) {
        self.types = std::sync::Arc::new(debug.types.clone());
        self.debug = debug;
    }

    /// Returns `address` as a location in this program's image and address space.
    pub fn location(&self, address: u64) -> Location {
        Location {
            program: self.id.clone(),
            address_space: self.address_space.clone(),
            virtual_address: address,
        }
    }

    /// Looks up the function containing `address` in the function index.
    ///
    /// When function extents overlap, the function with the latest start address is returned.
    pub fn function_at(&self, address: u64) -> Option<&Function> {
        self.functions.at(address)
    }

    /// Returns the end of the contiguous mapped run containing `address`.
    ///
    /// Regions are sorted by start in loader and composed snapshots. Two regions with different
    /// names still form one run when they touch. If `executable` is true, the run includes only
    /// executable regions.
    pub fn mapped_end(&self, address: u64, executable: bool) -> Option<u64> {
        let index = self
            .regions
            .iter()
            .position(|r| r.contains(address) && (!executable || r.executable))?;
        let mut end = self.regions[index].end()?;

        for region in &self.regions[index + 1..] {
            if region.start != end || (executable && !region.executable) {
                break;
            }
            end = region.end()?;
        }
        Some(end)
    }

    /// Returns `true` if a data item overlaps `range`.
    pub fn data_overlaps(&self, range: &Range<u64>) -> bool {
        // Items are sorted and do not overlap, so only the last item starting before
        // `range.end` can reach into the range.
        let index = self.data.partition_point(|d| d.address < range.end);
        self.data[..index]
            .last()
            .is_some_and(|d| d.address.saturating_add(d.bytes.len() as u64) > range.start)
    }

    /// Returns `true` if `range` lies entirely in one contiguous mapped run.
    pub fn contains_range(&self, range: &Range<u64>) -> bool {
        !range.is_empty()
            && self
                .mapped_end(range.start, false)
                .is_some_and(|end| range.end <= end)
    }

    /// Returns the instructions and data items of the program in address order.
    pub fn objects(&self) -> Box<dyn Iterator<Item = AnalysisObject<'_>> + '_> {
        // Sorted instructions and data are merged. Otherwise both are collected and sorted.
        let instructions = self
            .instructions
            .iter()
            .enumerate()
            .map(|(index, instruction)| AnalysisObject::Instruction(index, instruction));
        if self.instructions.is_sorted_by_key(|i| i.address)
            && self.data.is_sorted_by_key(|d| d.address)
        {
            let mut instructions = instructions.peekable();
            let mut data = self.data.iter().peekable();
            Box::new(std::iter::from_fn(move || {
                match (instructions.peek(), data.peek()) {
                    (Some(instruction), Some(item)) if item.address < instruction.address() => {
                        data.next().map(AnalysisObject::Data)
                    }
                    (Some(_), _) => instructions.next(),
                    (None, _) => data.next().map(AnalysisObject::Data),
                }
            }))
        } else {
            let mut objects: Vec<_> = instructions
                .chain(self.data.iter().map(AnalysisObject::Data))
                .collect();
            objects.sort_unstable_by_key(AnalysisObject::address);
            Box::new(objects.into_iter())
        }
    }

    /// Checks the invariants that listings and views of the program rely on.
    ///
    /// Objects outside every mapped region are not listed, so they are not checked.
    ///
    /// # Errors
    ///
    /// Returns a message if any of these hold:
    ///
    /// - A region or memory block is empty, overflows its address space, or overlaps another.
    /// - A memory block or an analysis object crosses an unmapped boundary.
    /// - Analysis objects overlap.
    /// - An instruction or data item is empty, or array data does not match its type.
    pub fn check(&self) -> Result<(), &'static str> {
        let mut regions: Vec<_> = self.regions.iter().collect();
        regions.sort_by_key(|r| r.start);
        let mut previous_end = None;

        for region in &regions {
            let end = region.end().ok_or("Region address overflow")?;
            if region.length == 0 {
                return Err("Empty mapped region");
            }
            if previous_end.is_some_and(|previous| previous > region.start) {
                return Err("Mapped regions overlap");
            }
            previous_end = Some(end);
        }

        // Adjacent regions count as one mapping. A block or object may cross from one region into
        // the next but never across a hole. The binary search also avoids comparing every
        // block with every region.
        let containing = |address: u64| {
            regions
                .partition_point(|r| r.start <= address)
                .checked_sub(1)
                .filter(|&index| regions[index].contains(address))
        };
        let covered = |start: u64, end: u64| {
            let Some(index) = containing(start) else {
                return false;
            };
            let mut limit = regions[index].end().unwrap();

            for region in &regions[index + 1..] {
                if end <= limit {
                    break;
                }
                if region.start != limit {
                    return false;
                }
                limit = region.end().unwrap();
            }
            end <= limit
        };
        let mut memory: Vec<_> = self.memory.iter().collect();
        memory.sort_by_key(|block| block.start);
        let mut memory_end = None;

        for block in memory {
            let end = block
                .start
                .checked_add(block.length)
                .ok_or("Memory address overflow")?;
            if block.length == 0 || block.bytes.len() as u64 > block.length {
                return Err("Invalid memory block length");
            }
            if memory_end.is_some_and(|previous| previous > block.start) {
                return Err("Memory regions overlap");
            }
            if !covered(block.start, end) {
                return Err("Memory block outside mapped region");
            }
            memory_end = Some(end);
        }

        if self.instructions.iter().any(|i| i.bytes.is_empty()) {
            return Err("Empty instruction");
        }
        for data in self.data.iter() {
            if data.bytes.is_empty() {
                return Err("Empty data object");
            }
            if let DataType::Array { .. } = data.kind
                && data.kind.unit(self.layout, &self.types) != Some(data.bytes.len() as u64)
            {
                return Err("Array data does not match its type");
            }
        }

        let mut object_end = 0;
        for object in self.objects() {
            let address = object.address();
            if containing(address).is_none() {
                continue;
            }
            let end = address
                .checked_add(object.length())
                .ok_or("Object address overflow")?;
            if address < object_end || !covered(address, end) {
                return Err("Analysis objects overlap or cross an unmapped boundary");
            }
            object_end = end;
        }
        Ok(())
    }
}

/// Creates a small hand-written program for unit tests and examples.
#[cfg(any(test, feature = "sample"))]
pub fn sample() -> Program {
    let instruction = |address, bytes: &[u8], mnemonic: &str, operands: &str, target| Instruction {
        address,
        bytes: bytes.into(),
        mnemonic: mnemonic.into(),
        operands: operands.into(),
        target,
        memory_references: Default::default(),
        reference_kind: match address {
            0x1007 => ReferenceKind::ConditionalBranch,
            0x1009 => ReferenceKind::Call,
            _ => ReferenceKind::Unknown,
        },
        filler: mnemonic == "nop",
        operand_pieces: Default::default(),
    };
    // The reference walk reports jumps as `Branch`, whether or not they are conditional.
    let walked = |source, target, kind| InstructionReference {
        source,
        target,
        kind,
    };
    Program {
        references: InstructionReferences::complete(
            vec![
                walked(0x1007, 0x1012, ReferenceKind::Branch),
                walked(0x1009, 0x1040, ReferenceKind::Call),
            ],
            vec![],
        ),
        object_sections: vec![],
        position_independent: false,
        labels: Default::default(),
        analysis: None,
        library_functions: Default::default(),
        identified: Default::default(),
        user_labels: Default::default(),
        peripheral_registers: Default::default(),
        seeds: Default::default(),
        inner_entries: Default::default(),
        types: Default::default(),
        debug: Default::default(),
        raw_image: None,
        member: None,
        id: "kirin.sample.v1".into(),
        name: "Sample program".into(),
        address_space: "ram".into(),
        architecture: "x86-64 (fixture)".into(),
        entry: 0x1000,
        language: None,
        layout: DataLayout::default(),
        revision: 1,
        analysis_exclusions: vec![],
        memory: vec![],
        load_fixups: vec![],
        evidence: Default::default(),
        linkage: Default::default(),
        overlays: vec![],
        regions: vec![
            Region {
                name: ".text".into(),
                start: 0x1000,
                length: 0x80,
                readable: true,
                writable: false,
                executable: true,
            },
            Region {
                name: ".rodata".into(),
                start: 0x2000,
                length: 0x40,
                readable: true,
                writable: false,
                executable: false,
            },
        ],
        functions: vec![
            Function {
                name: "main".into(),
                start: 0x1000,
                end: 0x1013,
                isa: None,
                noreturn: false,
                name_source: Default::default(),
                blocks: vec![
                    Block {
                        start: 0x1000,
                        end: 0x1009,
                        edges: vec![
                            Edge {
                                destination: 0x1009,
                                label: "false".into(),
                            },
                            Edge {
                                destination: 0x1012,
                                label: "true".into(),
                            },
                        ],
                        predicated_return: false,
                    },
                    Block {
                        start: 0x1009,
                        end: 0x1012,
                        edges: vec![Edge {
                            destination: 0x1012,
                            label: "fallthrough".into(),
                        }],
                        predicated_return: false,
                    },
                    Block {
                        start: 0x1012,
                        end: 0x1013,
                        edges: vec![],
                        predicated_return: false,
                    },
                ],
            },
            Function {
                name: "helper".into(),
                start: 0x1040,
                end: 0x1046,
                isa: None,
                noreturn: false,
                name_source: Default::default(),
                blocks: vec![Block {
                    start: 0x1040,
                    end: 0x1046,
                    edges: vec![],
                    predicated_return: false,
                }],
            },
        ]
        .into(),
        instructions: vec![
            instruction(0x1000, &[0x55], "push", "rbp", None),
            instruction(0x1001, &[0x48, 0x89, 0xe5], "mov", "rbp, rsp", None),
            instruction(0x1004, &[0x85, 0xff], "test", "edi, edi", None),
            instruction(0x1006, &[0x90], "nop", "", None),
            instruction(0x1007, &[0x74, 0x09], "je", "0x1012", Some(0x1012)),
            instruction(
                0x1009,
                &[0xe8, 0x32, 0, 0, 0],
                "call",
                "helper",
                Some(0x1040),
            ),
            instruction(0x100e, &[0x31, 0xc0], "xor", "eax, eax", None),
            instruction(0x1010, &[0x90], "nop", "", None),
            instruction(0x1011, &[0x5d], "pop", "rbp", None),
            instruction(0x1012, &[0xc3], "ret", "", None),
            instruction(0x1040, &[0xb8, 0x2a, 0, 0, 0], "mov", "eax, 42", None),
            instruction(0x1045, &[0xc3], "ret", "", None),
        ]
        .into(),
        data: vec![DefinedData {
            address: 0x2000,
            bytes: b"Hello, Kirin!\0".to_vec(),
            label: "greeting".into(),
            display: "\"Hello, Kirin!\"".into(),
            kind: DataType::default(),
        }]
        .into(),
    }
}

//
// MARK: Function index
//
/// Functions of a program, indexed for [`Program::function_at`].
///
/// The list and its index are shared between clones, so cloning a program does not copy its
/// functions. Mutable access copies the list if a clone shares it and drops the index so that no
/// edit can leave the index stale. The next lookup rebuilds the index.
#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Functions {
    list: std::sync::Arc<Vec<Function>>,
    #[serde(skip)]
    index: std::sync::OnceLock<std::sync::Arc<FunctionIndex>>,
}

/// Index of function extents sorted by start. A tree of their maximum ends is stored with them.
///
/// With the tree, a lookup can skip extents that have already ended, even inside a much longer
/// outer function.
struct FunctionIndex {
    /// Start, end, and list position of each function in order of start.
    ///
    /// Functions with the same start appear in list order.
    extents: Vec<(u64, u64, usize)>,

    /// Maximum end of each node in a complete binary tree. The leaves start at `reach.len() / 2`.
    reach: Vec<u64>,
}

impl Functions {
    /// Builds the lookup index before publishing a snapshot to the UI.
    pub fn prepare_index(&self) {
        self.index();
    }

    fn index(&self) -> &FunctionIndex {
        self.index.get_or_init(|| {
            let mut extents: Vec<_> = self
                .list
                .iter()
                .enumerate()
                .map(|(position, f)| (f.start, f.end, position))
                .collect();
            if !extents.is_sorted_by_key(|e| e.0) {
                extents.sort_by_key(|e| (e.0, e.2));
            }
            let leaves = extents.len().next_power_of_two();
            let mut reach = vec![0; leaves * 2];

            for (index, extent) in extents.iter().enumerate() {
                reach[leaves + index] = extent.1;
            }
            for node in (1..leaves).rev() {
                reach[node] = reach[node * 2].max(reach[node * 2 + 1]);
            }
            std::sync::Arc::new(FunctionIndex { extents, reach })
        })
    }

    /// Returns the function containing `address` with the latest start address.
    ///
    /// If several functions start at that address, the last one in the list is returned.
    pub fn at(&self, address: u64) -> Option<&Function> {
        let index = self.index();
        let limit = index.extents.partition_point(|e| e.0 <= address);
        let position = index.covering(1, 0, index.reach.len() / 2, limit, address)?;
        Some(&self.list[index.extents[position].2])
    }

    /// Returns the lowest function start address strictly greater than `address`.
    pub fn next_start(&self, address: u64) -> Option<u64> {
        let index = self.index();
        let cursor = index.extents.partition_point(|e| e.0 <= address);
        index.extents.get(cursor).map(|e| e.0)
    }

    /// Returns the highest function start address strictly less than `address`.
    pub fn previous_start(&self, address: u64) -> Option<u64> {
        let index = self.index();
        let cursor = index.extents.partition_point(|e| e.0 < address);
        cursor.checked_sub(1).map(|cursor| index.extents[cursor].0)
    }

    /// Returns the first function in the list that starts at `address`.
    pub fn starting_at(&self, address: u64) -> Option<&Function> {
        let index = self.index();
        let cursor = index.extents.partition_point(|e| e.0 < address);
        index
            .extents
            .get(cursor)
            .filter(|e| e.0 == address)
            .map(|e| &self.list[e.2])
    }
}

impl FunctionIndex {
    // Returns the rightmost extent before `limit` whose end exceeds `address`.
    fn covering(
        &self,
        node: usize,
        low: usize,
        high: usize,
        limit: usize,
        address: u64,
    ) -> Option<usize> {
        if low >= limit || self.reach[node] <= address {
            return None;
        }
        if high - low == 1 {
            return Some(low);
        }
        let middle = low + (high - low) / 2;
        self.covering(node * 2 + 1, middle, high, limit, address)
            .or_else(|| self.covering(node * 2, low, middle, limit, address))
    }
}

impl std::fmt::Debug for Functions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.list.fmt(f)
    }
}

impl std::ops::Deref for Functions {
    type Target = Vec<Function>;
    fn deref(&self) -> &Vec<Function> {
        &self.list
    }
}

impl std::ops::DerefMut for Functions {
    fn deref_mut(&mut self) -> &mut Vec<Function> {
        self.index.take();
        std::sync::Arc::make_mut(&mut self.list)
    }
}

impl From<Vec<Function>> for Functions {
    fn from(list: Vec<Function>) -> Self {
        Self {
            list: std::sync::Arc::new(list),
            index: Default::default(),
        }
    }
}

impl FromIterator<Function> for Functions {
    fn from_iter<I: IntoIterator<Item = Function>>(iter: I) -> Self {
        Vec::from_iter(iter).into()
    }
}

impl IntoIterator for Functions {
    type Item = Function;
    type IntoIter = std::vec::IntoIter<Function>;
    fn into_iter(self) -> Self::IntoIter {
        std::sync::Arc::unwrap_or_clone(self.list).into_iter()
    }
}

impl<'a> IntoIterator for &'a Functions {
    type Item = &'a Function;
    type IntoIter = std::slice::Iter<'a, Function>;
    fn into_iter(self) -> Self::IntoIter {
        self.list.iter()
    }
}

impl<'a> IntoIterator for &'a mut Functions {
    type Item = &'a mut Function;
    type IntoIter = std::slice::IterMut<'a, Function>;
    fn into_iter(self) -> Self::IntoIter {
        self.index.take();
        std::sync::Arc::make_mut(&mut self.list).iter_mut()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn decoded_byte_fallback_preserves_interiors_and_holes() {
        let mut program = sample();
        program.memory.clear();

        for address in 0xff0..0x2050 {
            let expected = program
                .regions
                .iter()
                .any(|r| r.contains(address))
                .then(|| {
                    program
                        .instructions
                        .iter()
                        .find_map(|i| {
                            address
                                .checked_sub(i.address)
                                .and_then(|offset| i.bytes.get(offset as usize))
                                .copied()
                        })
                        .or_else(|| {
                            program.data.iter().find_map(|d| {
                                address
                                    .checked_sub(d.address)
                                    .and_then(|offset| d.bytes.get(offset as usize))
                                    .copied()
                            })
                        })
                })
                .flatten();
            assert_eq!(program.byte_at(address), expected, "{address:x}");
        }
        assert_eq!(program.byte_at(0x1003), Some(0xe5));
        assert_eq!(program.byte_at(0x1013), None);
        assert_eq!(program.byte_at(0x2001), Some(b'e'));
        assert_eq!(program.byte_at(0x203f), None);
    }

    #[test]
    fn unavailable_bytes_do_not_scan_the_instruction_inventory() {
        let mut program = sample();
        program.memory.clear();
        program.regions[0].length = 1 << 24;
        let prototype = program.instructions[0].clone();
        program.instructions = (0..100_000)
            .map(|index| {
                let mut instruction = prototype.clone();
                instruction.address = 0x1000 + index * 4;
                instruction
            })
            .collect();
        let start = std::time::Instant::now();

        for address in 0x100000..0x101000 {
            assert_eq!(std::hint::black_box(&program).byte_at(address), None);
        }
        assert!(start.elapsed() < std::time::Duration::from_secs(1));
    }

    #[test]
    fn indexed_function_lookup_matches_a_scan_and_follows_edits() {
        let function = |start: u64, end: u64, name: &str| Function {
            name: name.into(),
            start,
            end,
            blocks: vec![],
            isa: None,
            noreturn: false,
            name_source: Default::default(),
        };
        let scan = |functions: &[Function], address: u64| {
            functions
                .iter()
                .filter(|f| f.start <= address && address < f.end)
                .max_by_key(|f| f.start)
                .map(|f| f.name.clone())
        };

        // The extents nest and overlap, one is empty, two share a start, and the list is unsorted.
        let list = vec![
            function(0x100, 0x200, "a"),
            function(0x400, 0x420, "f"),
            function(0x120, 0x140, "b"),
            function(0x130, 0x180, "c"),
            function(0x130, 0x150, "d"),
            function(0x300, 0x300, "empty"),
            function(0x10, 0x1000, "outer"),
        ];
        let mut functions: Functions = list.clone().into();

        for address in 0..0x1100 {
            assert_eq!(
                functions.at(address).map(|f| f.name.clone()),
                scan(&list, address),
                "0x{address:x}"
            );
        }

        // An edit in place drops the index.
        assert!(functions.at(0x1000).is_none());
        functions
            .iter_mut()
            .find(|f| f.name == "outer")
            .unwrap()
            .end = 0x2000;
        assert_eq!(functions.at(0x1000).map(|f| f.name.as_str()), Some("outer"));
        functions[0].end = 0x100;
        assert_eq!(functions.at(0x1f0).map(|f| f.name.as_str()), Some("outer"));
        functions.clear();
        assert!(functions.at(0x130).is_none());
    }

    #[test]
    fn function_lookup_skips_many_expired_inner_extents() {
        let prototype = sample().functions[0].clone();
        let mut functions: Functions = (0..100_000)
            .map(|index| {
                let mut function = prototype.clone();
                function.start = index * 4;
                function.end = if index == 0 { u64::MAX } else { index * 4 + 2 };
                function
            })
            .collect();

        for address in [400_000, 1_000_000, u64::MAX - 1] {
            assert_eq!(functions.at(address).map(|f| f.start), Some(0));
        }
        assert!(functions.at(u64::MAX).is_none());

        for index in [1, 50_000, 99_999] {
            assert_eq!(functions.at(index * 4).map(|f| f.start), Some(index * 4));
            assert_eq!(functions.at(index * 4 + 2).map(|f| f.start), Some(0));
        }
        let clone = functions.clone();
        functions[0].end = 1;
        assert!(functions.at(400_000).is_none());
        assert_eq!(clone.at(400_000).map(|f| f.start), Some(0));
    }

    #[test]
    fn memory_reads_file_bytes_zero_fill_and_gaps_without_allocating_the_tail() {
        let mut program = sample();
        program.memory = vec![MemoryBlock {
            start: 0x1000,
            length: 0x80,
            file_offset: 0x200,
            source: None,
            bytes: vec![0xaa, 0xbb].into(),
        }];
        assert!(program.check().is_ok());
        assert_eq!(program.byte_at(0x1000), Some(0xaa));
        assert_eq!(program.byte_at(0x1001), Some(0xbb));
        assert_eq!(program.byte_at(0x1002), Some(0));
        assert_eq!(program.byte_at(0x107f), Some(0));
        assert_eq!(program.byte_at(0x1080), None);
        assert_eq!(program.byte_at(u64::MAX), None);
        assert_eq!(program.byte_at(0x2000), Some(b'H'));
        assert_eq!(program.byte_at(0x203f), None);
        program.memory[0].length = 1;
        assert!(program.check().is_err());
        program.memory[0].start = u64::MAX;
        assert!(program.check().is_err());
    }

    #[test]
    fn malformed_ranges_are_rejected() {
        let mut program = sample();
        program.instructions[1].address = 0x1000;
        assert!(program.check().is_err());
        program.regions[0].start = u64::MAX;
        assert!(program.check().is_err());
    }

    #[test]
    fn check_skips_unmapped_objects_and_rejects_overlapping_ones() {
        let mut program = sample();
        let unmapped = program
            .regions
            .iter()
            .map(|region| region.end().unwrap())
            .max()
            .unwrap()
            + 0x100;
        let mut stray = program.instructions[0].clone();
        stray.address = unmapped;
        program.instructions.push(stray);
        assert_eq!(program.check(), Ok(()));

        let mut overlapping = sample();
        std::sync::Arc::make_mut(&mut overlapping.data)[0].address =
            overlapping.instructions[0].address;
        assert_eq!(
            overlapping.check(),
            Err("Analysis objects overlap or cross an unmapped boundary")
        );
    }
}
