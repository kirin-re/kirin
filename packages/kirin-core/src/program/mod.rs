//! Immutable analysis snapshots (`Program`) built from loader metadata and Kuna output.

mod instructions;
mod peripherals;
mod references;

pub use instructions::Instructions;
pub use references::{InstructionReference, InstructionReferences, WalkedInstruction, WalkedTable};

use crate::{
    Location,
    data::{DataLayout, DataType, Scalar},
};

use serde::{Deserialize, Serialize};
use std::ops::Range;

//
// MARK: Image model
//
/// Loader memory region with its permissions.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Region {
    pub name: String,
    pub start: u64,
    pub length: u64,
    #[serde(default = "default_readable")]
    pub readable: bool,
    #[serde(default)]
    pub writable: bool,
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

/// Loaded virtual memory: file-backed bytes followed by an implicit zero-filled tail.
///
/// Addresses that no block covers are unavailable, not zero.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MemoryBlock {
    pub start: u64,

    /// Length of the block in memory, including the zero-filled tail beyond `bytes`.
    pub length: u64,
    pub file_offset: u64,

    /// Content identity (`sha256:<hex>`) of the file `file_offset` refers to.
    ///
    /// `None` means the primary binary.
    #[serde(default)]
    pub source: Option<String>,

    /// Usually a zero-copy window into the mapped source file.
    pub bytes: crate::bytes::Bytes,
}

/// Bytes the loader writes over the file's at load time, such as a relocated pointer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoadFixup {
    pub address: u64,
    pub bytes: Vec<u8>,
}

/// Kind of access an instruction or data item makes to an address.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ReferenceKind {
    #[default]
    Unknown,
    Call,
    Branch,
    ConditionalBranch,
    Read,
    Write,

    /// Forms an address without dereferencing its contents.
    Address,

    /// Stores the address as a pointer value in defined data.
    Pointer,
}

/// Memory access made by an instruction.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryReference {
    pub address: u64,
    pub kind: ReferenceKind,

    /// Number of bytes accessed, or zero when unknown or when only an address is formed.
    #[serde(default)]
    pub size: u8,
}

/// Decoded machine instruction.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Instruction {
    pub address: u64,
    pub bytes: crate::encoding::InstructionBytes,
    // Immutable text is shared by cloned snapshots and their listing rows.
    pub mnemonic: std::sync::Arc<str>,
    pub operands: std::sync::Arc<str>,

    /// Address the instruction refers to, such as a branch or call destination.
    pub target: Option<u64>,

    /// Kind of reference `target` is.
    ///
    /// A `Call` without a `target` is a computed call, such as a call through a pointer in
    /// memory or in a register.
    #[serde(default)]
    pub reference_kind: ReferenceKind,
    #[serde(default)]
    pub memory_references: crate::encoding::References,

    /// If true, the instruction only fills space, as alignment padding does.
    ///
    /// Analysis decides this from what the instruction does, so it holds on every
    /// instruction set. Filler either changes no register, flag or memory, such as `nop`,
    /// or only raises a trap and does not continue, such as x86 `int3` or ARM `udf`.
    #[serde(default)]
    pub filler: bool,
}

impl Instruction {
    /// Returns `true` if the instruction calls an address it computes, such as `call [slot]`.
    pub fn computed_call(&self) -> bool {
        self.reference_kind == ReferenceKind::Call && self.target.is_none()
    }
}

/// Function found by analysis.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Function {
    pub name: String,
    pub start: u64,

    /// Exclusive end of the function extent.
    pub end: u64,
    pub blocks: Vec<Block>,

    /// Instruction set chosen by analysis on a target that has several.
    ///
    /// An example is a Thumb function in an ARM raw image (`"arm"` or `"thumb"`).
    /// `None` follows the image.
    #[serde(default)]
    pub isa: Option<String>,

    /// If true, the function never returns, so a call to it does not fall through.
    ///
    /// The engine names known functions such as the import stub of `exit`. Analysis adds
    /// those whose every path ends in a loop or a call that does not return.
    #[serde(default)]
    pub noreturn: bool,

    /// Origin of `name`.
    ///
    /// User renames live in project knowledge and override this name.
    #[serde(default)]
    pub name_source: NameSource,
}

/// Origin of the name analysis gave a function.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum NameSource {
    /// Name made up by analysis, such as `sub_401000` or `entry` in a raw image.
    ///
    /// The function has no name of its own.
    #[default]
    Generated,

    /// Name from the symbols of the program.
    ///
    /// Covers symbol tables, exports, loader labels, and names the engine reads from
    /// metadata such as the Go function table.
    Symbol,

    /// Name from the debug info of the program.
    Debug,

    /// Name from a signature file match, recorded in `Program::library_functions`.
    Library,
}

impl NameSource {
    /// Returns `true` for [`NameSource::Generated`].
    pub fn is_generated(&self) -> bool {
        *self == Self::Generated
    }
}

/// Basic block of a function, covering `start..end`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Block {
    pub start: u64,
    pub end: u64,
    pub edges: Vec<Edge>,

    /// If true, the block ends in a predicated return, such as ARM `popeq {r4,pc}`.
    ///
    /// Such a block keeps its edge to the next block, so the edges alone do not show that
    /// it can leave the function.
    pub predicated_return: bool,
}

/// Control-flow edge from a basic block.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Edge {
    /// Start of the destination block.
    pub destination: u64,

    /// Kind of flow, such as `jump`, `true` or `false`.
    pub label: String,
}

/// Data item defined at an address.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DefinedData {
    pub address: u64,
    pub bytes: Vec<u8>,
    pub label: String,

    /// Listing text of the value.
    pub display: String,
    #[serde(default)]
    pub kind: DataType,
}

/// Alternative loader description of memory in another address space.
///
/// Analysis facts in `Program` belong only to its primary address space. Overlays keep
/// their bytes inspectable without rebinding them.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MemoryOverlay {
    pub name: String,
    pub address_space: String,
    pub regions: Vec<Region>,
    pub memory: Vec<MemoryBlock>,
}

/// Member of a static library (`ar` archive) that a program was loaded from.
///
/// The bytes of the program are those of the archive. Its identity is that of the member.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ArchiveMember {
    /// Content identity of the containing archive.
    pub archive: String,

    /// Member as the engine selects it.
    ///
    /// This is the member name, or `name#K` for the K-th of several members with one name.
    pub selector: String,
}

/// Immutable snapshot of a loaded and analyzed program.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Program {
    /// Loader configuration of a headerless image, or `None` for a recognized format.
    #[serde(default)]
    pub raw_image: Option<crate::raw_image::RawImage>,

    /// Set for a member of a static library.
    #[serde(default)]
    pub member: Option<ArchiveMember>,

    /// Content identity of the program, such as `sha256:<hex>`.
    pub image: String,
    pub name: String,
    pub address_space: String,
    pub architecture: String,

    /// Address the program view selects when the program first opens.
    ///
    /// It is the container entry point, the first executable region of a relocatable object
    /// or a raw image, or the entry the analysis options name for a raw image.
    pub entry: u64,

    /// Engine language that decodes the program, as `processor:endian:size:variant:compiler`.
    ///
    /// Engine discovery reports it. It is `None` before analysis, for a raw image, whose
    /// memory map names its own target, and when discovery found no functions.
    #[serde(default)]
    pub language: Option<String>,

    /// Pointer width and byte order used to interpret data.
    #[serde(default)]
    pub layout: DataLayout,

    /// Counter incremented each time analysis changes the snapshot.
    pub revision: u64,

    /// Primary ranges whose backing differs from the original loader mapping.
    ///
    /// Disassembly and decompilation are unavailable inside them.
    #[serde(default)]
    pub analysis_exclusions: Vec<Range<u64>>,
    pub regions: Vec<Region>,
    #[serde(default)]
    pub overlays: Vec<MemoryOverlay>,
    /// Mapped bytes, rebuilt from the source file when a cached analysis is restored.
    ///
    /// Blocks are windows into the source file mapping, so the analysis cache leaves them out.
    #[serde(skip)]
    pub memory: Vec<MemoryBlock>,

    /// Load-time fixups whose bytes differ from the file's, sorted by address.
    ///
    /// `memory` already holds them. They are kept here because memory is rebuilt from the
    /// source file when a cached analysis is restored.
    #[serde(default)]
    pub load_fixups: Vec<LoadFixup>,
    #[serde(default)]
    pub evidence: crate::data::DataEvidence,

    /// Imports and exports from the loader's metadata.
    #[serde(default)]
    pub linkage: crate::linkage::Linkage,
    pub functions: Functions,
    pub instructions: Instructions,

    /// References of the instructions, as the engine's reference walk finds them.
    #[serde(default)]
    pub references: InstructionReferences,
    pub data: Vec<DefinedData>,

    /// Types of the program.
    ///
    /// An analysis holds its debug-info types (see [`Program::set_debug`]). Classification
    /// composes the user types from project knowledge over them. Never cached with
    /// analysis, because they derive from `debug` and the project database.
    #[serde(skip)]
    pub types: std::sync::Arc<crate::types::TypeTable>,

    /// Debug info of the program: types beneath user types, signatures and global types.
    ///
    /// `Knowledge::types` composes debug and user types. Cached and rebuilt with analysis.
    #[serde(default)]
    pub debug: std::sync::Arc<crate::types::DebugInfo>,

    /// User analysis seeds this analysis has grown from, as `Knowledge::seeds` lists them.
    ///
    /// Each seed is an address and an optional instruction set. This is derived state: an
    /// analysis whose seeds the project no longer has is rebuilt.
    #[serde(default)]
    pub seeds: std::collections::BTreeMap<u64, Option<String>>,

    /// Flow roots inside functions besides their starts.
    ///
    /// These are places where other code jumps into the unwind extent of a function, as a
    /// hot function does into its compiler-split cold fragment (`name.cold`). The engine
    /// makes each such target a function. Kirin joins it to the function of the unwind
    /// entry and also decodes from it. Loader-derived and rebuilt with analysis.
    #[serde(default)]
    pub inner_entries: std::collections::BTreeSet<u64>,

    /// Loader symbol names keyed by address.
    ///
    /// Includes plain labels, such as the untyped labels of an assembly file, besides the
    /// names that functions and data carry.
    #[serde(default)]
    pub labels: std::collections::BTreeMap<u64, String>,

    /// If true, this is a relocatable object that Kirin laid out and the engine relocated.
    #[serde(default)]
    pub relocatable: bool,

    /// If true, code reaches its data only through PC-relative addresses.
    ///
    /// This holds for an ELF shared object or PIE. Elsewhere an immediate inside the mapped
    /// image is an address, as in the code of a raw image, a laid-out object, a fixed-address
    /// ELF executable or a PE image.
    #[serde(default)]
    pub position_independent: bool,

    /// Options automatic analysis ran with.
    ///
    /// `None` while the program is only loaded, with bytes, regions and loader symbols
    /// but no discovery yet.
    #[serde(default)]
    pub analysis: Option<crate::analysis::AnalysisOptions>,

    /// Functions named by a signature match rather than the loader, keyed by start.
    #[serde(default)]
    pub library_functions: std::collections::BTreeMap<u64, crate::analysis::LibraryMatch>,

    /// Function starts already matched against the signature files of the analysis.
    ///
    /// Background decoding matches again only once it finds other starts.
    #[serde(default)]
    pub identified: std::collections::BTreeSet<u64>,

    /// Addresses that the user named, which head their instruction with a label row.
    ///
    /// Classification fills this from the project, so it is not part of a saved analysis.
    #[serde(skip)]
    pub user_labels: std::collections::BTreeSet<u64>,

    /// Peripheral registers that the SVD file of the analysis options names, by address.
    ///
    /// Each one is a data symbol whose size is the register width. The decompiler reads the
    /// same file and gives the registers the same names.
    #[serde(default)]
    pub peripheral_registers: std::sync::Arc<Vec<crate::data::DataSymbol>>,
}

//
// MARK: Listing rows
//
/// One row in a program listing.
#[derive(Clone, Debug, PartialEq)]
pub enum Row {
    Function {
        address: u64,
        name: String,
    },
    Instruction {
        address: u64,
        length: u64,
        mnemonic: std::sync::Arc<str>,
        operands: std::sync::Arc<str>,
        target: Option<u64>,
    },
    Data {
        address: u64,
        length: u64,
        label: String,
        display: String,
        /// Value of a pointer item; it may not be a mapped address.
        target: Option<u64>,
    },
    Undefined {
        start: u64,
        end: u64,
    },
    Unmapped {
        start: u64,
        end: u64,
    },

    /// Heads a memory region (`start..end`); it holds no bytes.
    Region {
        start: u64,
        end: u64,
        name: String,
        /// `rwx`, with `-` for a missing permission.
        permissions: String,
    },

    /// Heads a long unclassified run (`start..end`); it holds no bytes.
    Gap {
        start: u64,
        end: u64,
    },

    /// Filler shown as one row until expanded: whole 16-byte lines of one
    /// byte in an unclassified run, or decoded nop/int3/udf between functions.
    Padding {
        start: u64,
        end: u64,
        fill: Fill,
    },

    /// Heads the instruction at `address`, which is a branch target or has a loader label.
    ///
    /// It holds no bytes. Function entries have a [`Row::Function`] heading instead.
    Label {
        address: u64,
    },

    /// Heads an array or a composite item, whose elements or fields follow.
    Item {
        address: u64,
        length: u64,
        kind: ItemKind,
        label: String,

        /// Type of the item, such as `u32[16]` or `struct sensor[3]`.
        title: String,

        /// If true, the item shows as this row alone.
        collapsed: bool,
    },

    /// One line of elements of a scalar array.
    Elements {
        address: u64,
        length: u64,

        /// Index of the first element on the line.
        first: u64,

        /// Number of elements the line covers.
        count: u64,

        /// Number of elements in the array.
        total: u64,

        /// Element values, each padded to one width so that columns line up across lines.
        ///
        /// A repeated run holds its single value.
        values: Vec<String>,

        /// If true, all `count` elements hold the single value in `values`.
        repeated: bool,

        /// Value of a pointer element; it may not be a mapped address.
        target: Option<u64>,
    },

    /// One field of a composite item.
    ///
    /// An array of records also has a field row for each element, whose `path` is `[2]` and
    /// whose `value` summarizes the element.
    Field {
        address: u64,
        length: u64,

        /// Nesting level, 0 for the fields of the item or for its element rows.
        depth: u8,

        /// Field path such as `header.flags` or `[2].next`, empty for a gap.
        path: String,
        type_text: String,

        /// Text of the value read from the bytes. A nested record or array shows a summary of
        /// its first members.
        value: String,

        /// Value of a pointer field; it may not be a mapped address.
        target: Option<u64>,

        /// Field comment from the enclosing type definition.
        comment: String,

        /// Widths in characters of the name and type columns of the item.
        ///
        /// The name width counts two characters of indentation per level.
        columns: (u16, u16),
    },
}

/// Kind of item that a [`Row::Item`] heading introduces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ItemKind {
    Array,
    Structure,
    Union,
}

/// Content of a collapsed padding run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fill {
    /// Unclassified lines of this byte.
    Byte(u8),

    /// Decoded filler instructions outside any function.
    Code { mnemonic: String, count: u64 },
}

impl Program {
    /// Returns the content identity of the file backing this program's bytes.
    pub fn source_identity(&self) -> &str {
        if let Some(member) = &self.member {
            return &member.archive;
        }
        self.raw_image
            .as_ref()
            .map_or(&self.image, |raw| &raw.source_identity)
    }
}

impl Row {
    /// Returns the number of bytes the row covers.
    ///
    /// Heading rows, such as functions and regions, cover no bytes.
    pub fn byte_len(&self) -> u64 {
        match self {
            Self::Instruction { length, .. }
            | Self::Data { length, .. }
            | Self::Item { length, .. }
            | Self::Elements { length, .. }
            | Self::Field { length, .. } => *length,
            Self::Undefined { start, end } | Self::Padding { start, end, .. } => end - start,
            Self::Function { .. }
            | Self::Label { .. }
            | Self::Unmapped { .. }
            | Self::Gap { .. }
            | Self::Region { .. } => 0,
        }
    }

    /// Returns `true` if the cursor can rest on the row.
    ///
    /// Function, label, run and region headings and the heading of an expanded item name or
    /// bound the rows below them, and unmapped rows have no bytes, so the cursor passes over
    /// them. A collapsed item heading stands for its item and takes the cursor.
    pub fn takes_cursor(&self) -> bool {
        !matches!(
            self,
            Self::Function { .. }
                | Self::Item {
                    collapsed: false,
                    ..
                }
                | Self::Label { .. }
                | Self::Unmapped { .. }
                | Self::Gap { .. }
                | Self::Region { .. }
        )
    }

    /// Returns the first address of the row.
    pub fn address(&self) -> u64 {
        match self {
            Self::Function { address, .. }
            | Self::Label { address }
            | Self::Instruction { address, .. }
            | Self::Data { address, .. }
            | Self::Item { address, .. }
            | Self::Elements { address, .. }
            | Self::Field { address, .. } => *address,
            Self::Undefined { start, .. }
            | Self::Unmapped { start, .. }
            | Self::Gap { start, .. }
            | Self::Region { start, .. }
            | Self::Padding { start, .. } => *start,
        }
    }
}

/// Consecutive instruction rows, read from the instruction list of the program.
///
/// The listing shares that list instead of copying it, so building a listing allocates
/// nothing per instruction. Full `Row` values exist only for visible rows.
#[derive(Clone, Debug)]
struct InstructionRun {
    code: Instructions,
    range: Range<usize>,
}

impl InstructionRun {
    fn instructions(&self) -> &[Instruction] {
        &self.code[self.range.clone()]
    }
}

/// Returns the listing row of `instruction`.
fn instruction_row(instruction: &Instruction) -> Row {
    Row::Instruction {
        address: instruction.address,
        length: instruction.bytes.len() as u64,
        mnemonic: instruction.mnemonic.clone(),
        operands: instruction.operands.clone(),
        target: instruction.target,
    }
}

#[derive(Clone, Debug)]
enum Span {
    Instructions(InstructionRun),
    Single(Row),
    Undefined {
        start: u64,
        length: u64,
    },

    /// Filler: one `Row::Padding` until expanded, then ordinary
    /// unclassified lines, or the decoded instructions in `code`.
    Padding {
        start: u64,
        end: u64,
        fill: Fill,
        expanded: bool,
        code: Option<std::sync::Arc<[Row]>>,
    },

    /// A scalar array: a heading row, then lines of elements rendered per visible row.
    ///
    /// Collapsed, the whole array is its heading (view state, like padding).
    Array {
        collapsed: bool,
        address: u64,
        label: String,
        element: Scalar,
        count: u64,
        layout: DataLayout,
        bytes: std::sync::Arc<[u8]>,

        rows: ElementRows,

        /// Width that every element value is padded to, from the widest value.
        width: usize,
    },

    /// An item of a user type: a heading row, then for each of `count`
    /// elements an element row (when there are several) and one row per
    /// field line. Field values are read from `bytes` per visible row.
    Composite {
        collapsed: bool,
        address: u64,
        label: String,
        kind: ItemKind,
        /// `struct Entry` or `struct Entry[12]`.
        title: String,
        /// `struct Entry`, for element rows.
        element_title: String,
        count: u64,
        element: u64,
        lines: std::sync::Arc<[crate::types::FieldLine]>,
        layout: DataLayout,
        bytes: std::sync::Arc<[u8]>,
        types: std::sync::Arc<crate::types::TypeTable>,

        /// Name and type column widths, as in [`Row::Field`].
        columns: (u16, u16),
    },
}

/// Part of a listing that folds into one row and unfolds into its contents.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fold {
    pub kind: FoldKind,

    /// Address of the first byte of the fold.
    pub start: u64,

    /// If true, the fold shows its contents.
    pub expanded: bool,
}

/// Kind of listing content that folds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum FoldKind {
    /// A run of padding bytes or padding instructions.
    Padding,

    /// An array or an item of a user type.
    Item,
}

/// Element rows of an expanded scalar array.
///
/// Elements show `per_row` to a line, on line boundaries. A run of one repeated value at
/// least two lines long shows as one row instead, and the lines next to it are cut short
/// at its edges.
#[derive(Clone, Debug)]
struct ElementRows {
    count: u64,
    per_row: u64,
    runs: std::sync::Arc<[Run]>,
}

/// Elements of an array that all hold one value and show as one row.
#[derive(Clone, Copy, Debug)]
struct Run {
    /// Element row that shows the run.
    row: u64,

    /// First element of the run.
    first: u64,

    /// Number of elements in the run, at least two lines worth.
    count: u64,
}

impl ElementRows {
    // Finds the runs of `bytes`, an array of `size`-byte elements shown `per_row` to a line.
    fn new(bytes: &[u8], size: u64, per_row: u64) -> Self {
        let count = bytes.len() as u64 / size;
        let element = |index: u64| &bytes[(index * size) as usize..((index + 1) * size) as usize];
        let mut runs = Vec::new();
        let mut row = 0;
        let mut next = 0;
        let mut first = 0;

        while first < count {
            let mut end = first + 1;
            while end < count && element(end) == element(first) {
                end += 1;
            }
            if end - first >= 2 * per_row {
                row += Self::gap_rows(next, first, per_row);
                runs.push(Run {
                    row,
                    first,
                    count: end - first,
                });
                row += 1;
                next = end;
            }
            first = end;
        }
        Self {
            count,
            per_row,
            runs: runs.into(),
        }
    }

    // Returns the number of line rows that show the elements from `start` to `end`.
    fn gap_rows(start: u64, end: u64, per_row: u64) -> u64 {
        if end <= start {
            return 0;
        }
        (end - 1) / per_row - start / per_row + 1
    }

    // Returns the first row after `run` and the first element it shows.
    fn after(run: Option<&Run>) -> (u64, u64) {
        run.map_or((0, 0), |run| (run.row + 1, run.first + run.count))
    }

    /// Returns the number of element rows.
    fn len(&self) -> u64 {
        let (row, start) = Self::after(self.runs.last());
        row + Self::gap_rows(start, self.count, self.per_row)
    }

    /// Returns the first element, element count and whether the elements are one run, for
    /// the element row `row`.
    fn elements(&self, row: u64) -> (u64, u64, bool) {
        let index = self.runs.partition_point(|run| run.row <= row);
        let previous = index.checked_sub(1).map(|index| &self.runs[index]);
        if let Some(run) = previous.filter(|run| run.row == row) {
            return (run.first, run.count, true);
        }
        let (base, start) = Self::after(previous);
        let end = self.runs.get(index).map_or(self.count, |run| run.first);
        let line = start / self.per_row + (row - base);
        let first = (line * self.per_row).max(start);
        let last = ((line + 1) * self.per_row).min(end);
        (first, last - first, false)
    }

    /// Returns the element row that shows the element `index`.
    fn row(&self, index: u64) -> u64 {
        let previous = self
            .runs
            .partition_point(|run| run.first <= index)
            .checked_sub(1)
            .map(|position| &self.runs[position]);
        if let Some(run) = previous.filter(|run| index < run.first + run.count) {
            return run.row;
        }
        let (base, start) = Self::after(previous);
        base + index / self.per_row - start / self.per_row
    }
}

// Returns the summary of a record or array: its first member values, such as `{ 1, 0x2, … }`.
//
// `members` starts with the first member line and may run past the last one. Members are
// the lines at `depth` until a line above it.
fn summary(
    members: &[crate::types::FieldLine],
    depth: u8,
    types: &crate::types::TypeTable,
    item: &[u8],
    layout: DataLayout,
) -> String {
    const SHOWN: usize = 4;
    let mut values = members
        .iter()
        .take_while(|line| line.depth >= depth)
        .filter(|line| line.depth == depth && !line.path.is_empty())
        .map(|line| match line.value {
            crate::types::Value::Open => "{…}".to_owned(),
            _ => types.value_text(line, item, layout),
        });
    let shown: Vec<_> = values.by_ref().take(SHOWN).collect();
    let more = if values.next().is_some() { ", …" } else { "" };
    format!("{{ {}{more} }}", shown.join(", "))
}

/// Sort lightweight references; allocate display rows only when publishing spans.
enum ListingObject<'a> {
    /// Instruction at an index of the instruction list of the program.
    Instruction(usize, &'a Instruction),
    Data(&'a DefinedData),
}

impl ListingObject<'_> {
    fn address(&self) -> u64 {
        match self {
            Self::Instruction(_, value) => value.address,
            Self::Data(value) => value.address,
        }
    }

    fn length(&self) -> u64 {
        match self {
            Self::Instruction(_, value) => value.bytes.len() as u64,
            Self::Data(value) => value.bytes.len() as u64,
        }
    }

    fn row(self, layout: DataLayout) -> Row {
        match self {
            Self::Instruction(_, value) => instruction_row(value),
            Self::Data(value) => Row::Data {
                address: value.address,
                length: value.bytes.len() as u64,
                label: value.label.clone(),
                display: value.display.clone(),
                target: match value.kind {
                    DataType::Scalar(Scalar::Pointer) => Scalar::Pointer.read(&value.bytes, layout),
                    _ => None,
                },
            },
        }
    }
}

// Returns the span that shows `data` in the listing.
fn data_span(
    data: &DefinedData,
    layout: DataLayout,
    types: &std::sync::Arc<crate::types::TypeTable>,
) -> Span {
    if let DefinedData {
        address,
        bytes,
        label,
        kind: kind @ DataType::Typed { id, count },
        ..
    } = data
        && let Ok(element) = types.def_size(*id, layout)
        && element > 0
        && element * u64::from(*count) == bytes.len() as u64
    {
        let lines = types.lines(*id, layout);
        let element_title = types.reference(*id);
        let several = *count > 1;
        let indent = |depth: u8| 2 * (usize::from(depth) + usize::from(several));
        let name = lines
            .iter()
            .map(|line| indent(line.depth) + line.name().chars().count())
            .chain(several.then(|| format!("[{}]", count - 1).len()))
            .max()
            .unwrap_or(0);
        let type_text = lines
            .iter()
            .map(|line| line.type_text.chars().count())
            .chain(several.then(|| element_title.chars().count()))
            .max()
            .unwrap_or(0);
        let union = matches!(
            types.resolve(&crate::types::TypeExpr::Named(*id)),
            crate::types::TypeExpr::Named(resolved)
                if matches!(
                    types.get(*resolved).map(|def| &def.kind),
                    Some(crate::types::TypeKind::Union { .. })
                )
        );
        return Span::Composite {
            collapsed: false,
            address: *address,
            label: label.clone(),
            kind: match (several, union) {
                (true, _) => ItemKind::Array,
                (false, true) => ItemKind::Union,
                (false, false) => ItemKind::Structure,
            },
            title: kind.spelled(types),
            element_title,
            count: (*count).into(),
            element,
            lines: lines.into(),
            layout,
            bytes: bytes.as_slice().into(),
            types: types.clone(),
            columns: (
                u16::try_from(name).unwrap_or(u16::MAX),
                u16::try_from(type_text).unwrap_or(u16::MAX),
            ),
        };
    }

    match data {
        DefinedData {
            address,
            bytes,
            label,
            kind: DataType::Array { element, count },
            ..
        } => Span::Array {
            collapsed: false,
            address: *address,
            label: label.clone(),
            element: *element,
            count: (*count).into(),
            layout,
            bytes: bytes.as_slice().into(),
            rows: ElementRows::new(bytes, element.size(layout), element.per_row(layout)),
            width: element.column_width(bytes, layout),
        },
        data => Span::Single(ListingObject::Data(data).row(layout)),
    }
}

// Returns the rows of an unclassified run: one per 16-byte-aligned line it touches.
fn undefined_rows(start: u64, length: u64) -> u64 {
    match length {
        0 => 0,
        _ => (start + (length - 1)) / 16 - start / 16 + 1,
    }
}

impl Span {
    fn address(&self) -> u64 {
        match self {
            Self::Single(row) => row.address(),
            Self::Instructions(run) => run.instructions()[0].address,
            Self::Undefined { start, .. } | Self::Padding { start, .. } => *start,
            Self::Array { address, .. } | Self::Composite { address, .. } => *address,
        }
    }

    // Returns the rows per element of an expanded composite, element row included.
    fn per_element(count: u64, lines: usize) -> u64 {
        lines as u64 + u64::from(count > 1)
    }

    fn rows(&self) -> u64 {
        match self {
            Self::Single(_) => 1,
            Self::Instructions(run) => run.range.len() as u64,
            Self::Padding {
                start,
                end,
                expanded,
                code,
                ..
            } => match (expanded, code) {
                (false, _) => 1,
                (true, Some(code)) => code.len() as u64,
                (true, None) => undefined_rows(*start, end - start),
            },
            Self::Undefined { start, length } => undefined_rows(*start, *length),
            Self::Array {
                collapsed: true, ..
            } => 1,
            Self::Array { rows, .. } => 1 + rows.len(),
            Self::Composite {
                collapsed: true, ..
            } => 1,
            Self::Composite { count, lines, .. } => {
                1 + count * Self::per_element(*count, lines.len())
            }
        }
    }

    fn row(&self, offset: u64) -> Row {
        match self {
            Self::Single(row) => row.clone(),
            Self::Instructions(run) => instruction_row(&run.instructions()[offset as usize]),
            Self::Padding {
                start,
                end,
                fill,
                expanded: false,
                ..
            } => Row::Padding {
                start: *start,
                end: *end,
                fill: fill.clone(),
            },
            Self::Padding {
                code: Some(code), ..
            } => code[offset as usize].clone(),
            // Byte padding is 16-byte aligned, so each expanded line is whole.
            Self::Padding { start, .. } => Row::Undefined {
                start: start + offset * 16,
                end: start + offset * 16 + 16,
            },
            Self::Array {
                collapsed,
                address,
                label,
                element,
                count,
                layout,
                ..
            } if offset == 0 => Row::Item {
                address: *address,
                length: count * element.size(*layout),
                kind: ItemKind::Array,
                label: label.clone(),
                title: format!("{element}[{count}]"),
                collapsed: *collapsed,
            },
            Self::Array {
                address,
                element,
                count,
                layout,
                bytes,
                rows,
                width,
                ..
            } => {
                let size = element.size(*layout);
                let (first, shown, repeated) = rows.elements(offset - 1);
                let bytes = &bytes[(first * size) as usize..((first + shown) * size) as usize];
                let values = if repeated {
                    vec![element.column_text(bytes, *layout, *width)]
                } else {
                    bytes
                        .chunks_exact(size as usize)
                        .map(|bytes| element.column_text(bytes, *layout, *width))
                        .collect()
                };
                Row::Elements {
                    address: address + first * size,
                    length: shown * size,
                    first,
                    count: shown,
                    total: *count,
                    values,
                    repeated,
                    target: (*element == Scalar::Pointer)
                        .then(|| element.read(bytes, *layout))
                        .flatten(),
                }
            }
            Self::Composite {
                collapsed,
                address,
                label,
                kind,
                title,
                element_title,
                count,
                element,
                lines,
                layout,
                bytes,
                types,
                columns,
            } => {
                if offset == 0 {
                    return Row::Item {
                        address: *address,
                        length: count * element,
                        kind: *kind,
                        label: label.clone(),
                        title: title.clone(),
                        collapsed: *collapsed,
                    };
                }
                let per = Self::per_element(*count, lines.len());
                let index = (offset - 1) / per;
                let mut line = (offset - 1) % per;
                let base = address + index * element;
                let several = *count > 1;
                let start = (index * element) as usize;
                let item = &bytes[start..start + *element as usize];
                if several {
                    if line == 0 {
                        return Row::Field {
                            address: base,
                            length: *element,
                            depth: 0,
                            path: format!("[{index}]"),
                            type_text: element_title.clone(),
                            value: summary(lines, 0, types, item, *layout),
                            target: None,
                            comment: String::new(),
                            columns: *columns,
                        };
                    }
                    line -= 1;
                }
                let field = &lines[line as usize];
                let value = match field.value {
                    crate::types::Value::Open => summary(
                        &lines[line as usize + 1..],
                        field.depth + 1,
                        types,
                        item,
                        *layout,
                    ),
                    _ => types.value_text(field, item, *layout),
                };
                Row::Field {
                    address: base + field.offset,
                    length: field.size,
                    depth: field.depth + u8::from(several),
                    path: match (several, field.path.is_empty()) {
                        (true, false) => format!("[{index}].{}", field.path),
                        _ => field.path.clone(),
                    },
                    type_text: field.type_text.clone(),
                    value,
                    target: field
                        .is_pointer()
                        .then(|| {
                            item.get(field.offset as usize..)
                                .and_then(|b| Scalar::Pointer.read(b, *layout))
                        })
                        .flatten(),
                    comment: field.comment.clone(),
                    columns: *columns,
                }
            }
            Self::Undefined { start, length } => {
                // Rows are aligned to 16 bytes, so a column is an address's low
                // nibble; the first and last rows may be partial.
                let row = if offset == 0 {
                    *start
                } else {
                    (start & !15) + offset * 16
                };
                Row::Undefined {
                    start: row,
                    end: (row & !15)
                        .saturating_add(16)
                        .min(start.saturating_add(*length)),
                }
            }
        }
    }
}

//
// MARK: Listing
//
/// Indexes spans instead of allocating one row per byte of a mapped image.
#[derive(Clone, Debug)]
pub struct Listing {
    spans: Vec<(u64, Span)>,
    rows: u64,
}

/// Category of a semantic run in a listing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ListingKind {
    Function,
    Instruction,
    Data,
    Undefined,
    Unmapped,
}

impl Listing {
    /// Iterates over semantic runs, without expanding large undecoded spans into individual rows.
    pub fn runs(&self) -> impl Iterator<Item = (u64, u64, ListingKind)> + '_ {
        self.spans.iter().map(|(start, span)| {
            let kind = match span {
                Span::Instructions(_) | Span::Padding { code: Some(_), .. } => {
                    ListingKind::Instruction
                }
                Span::Undefined { .. } | Span::Padding { .. } => ListingKind::Undefined,
                Span::Array { .. } | Span::Composite { .. } => ListingKind::Data,
                Span::Single(row) => match row {
                    Row::Function { .. } => ListingKind::Function,
                    Row::Label { .. } | Row::Instruction { .. } => ListingKind::Instruction,
                    Row::Data { .. }
                    | Row::Item { .. }
                    | Row::Elements { .. }
                    | Row::Field { .. } => ListingKind::Data,
                    Row::Undefined { .. } | Row::Gap { .. } | Row::Padding { .. } => {
                        ListingKind::Undefined
                    }

                    // A one-row break between regions, blank like a gap.
                    Row::Unmapped { .. } | Row::Region { .. } => ListingKind::Unmapped,
                },
            };
            (*start, span.rows(), kind)
        })
    }

    /// Returns the number of rows in the listing.
    pub fn len(&self) -> u64 {
        self.rows
    }

    /// Returns `true` if the listing has no rows.
    pub fn is_empty(&self) -> bool {
        self.rows == 0
    }

    /// Returns the row at `index`.
    pub fn row(&self, index: u64) -> Option<Row> {
        if index >= self.rows {
            return None;
        }
        let span_index = self
            .spans
            .partition_point(|(start, _)| *start <= index)
            .checked_sub(1)?;
        let (start, span) = &self.spans[span_index];
        Some(span.row(index - start))
    }

    /// Adds or removes the label row above the instruction at `address`.
    ///
    /// Splits the run of instructions that holds the address, so nothing else is rebuilt.
    /// Returns `true` if a row was added or removed. An address with no instruction
    /// gets no label row.
    pub fn set_label(&mut self, address: u64, shown: bool) -> bool {
        let first = self
            .spans
            .partition_point(|(_, span)| span.address() < address);

        // Region and run headings at the address come before its label row.
        let at_address =
            (first..self.spans.len()).take_while(|&index| self.spans[index].1.address() == address);
        let label = at_address
            .clone()
            .find(|&index| matches!(self.spans[index].1, Span::Single(Row::Label { .. })));

        match (label, shown) {
            (Some(index), false) => {
                self.spans.remove(index);
                for (start, _) in &mut self.spans[index..] {
                    *start -= 1;
                }
                self.rows -= 1;
                true
            }
            (None, true) => {
                let code = at_address
                    .clone()
                    .find(|&index| matches!(self.spans[index].1, Span::Instructions(_)));
                let Some(index) = code.or_else(|| self.split_instructions(first, address)) else {
                    return false;
                };
                let row = self.spans[index].0;
                self.spans
                    .insert(index, (row, Span::Single(Row::Label { address })));
                for (start, _) in &mut self.spans[index + 1..] {
                    *start += 1;
                }
                self.rows += 1;
                true
            }
            _ => false,
        }
    }

    // Splits the run of instructions before span `index` so that the instruction at
    // `address` starts a run, and returns the index of that run.
    fn split_instructions(&mut self, index: usize, address: u64) -> Option<usize> {
        let before = index.checked_sub(1)?;
        let (start, Span::Instructions(run)) = &mut self.spans[before] else {
            return None;
        };
        let offset = run
            .instructions()
            .binary_search_by_key(&address, |i| i.address)
            .ok()?;
        let row = *start + offset as u64;
        let split = run.range.start + offset;
        let rest = InstructionRun {
            code: run.code.clone(),
            range: split..run.range.end,
        };
        run.range.end = split;
        self.spans.insert(index, (row, Span::Instructions(rest)));
        Some(index)
    }

    /// Returns the fold that row `index` opens and closes.
    ///
    /// A collapsed padding row, the first row of expanded padding and the heading of an
    /// array or user-typed item each control a fold. Other rows return `None`.
    pub fn fold(&self, index: u64) -> Option<Fold> {
        if index >= self.rows {
            return None;
        }
        let (start, span) = &self.spans[self
            .spans
            .partition_point(|(start, _)| *start <= index)
            .checked_sub(1)?];
        if index != *start {
            return None;
        }
        match span {
            Span::Padding {
                start, expanded, ..
            } => Some(Fold {
                kind: FoldKind::Padding,
                start: *start,
                expanded: *expanded,
            }),
            Span::Array {
                address, collapsed, ..
            }
            | Span::Composite {
                address, collapsed, ..
            } => Some(Fold {
                kind: FoldKind::Item,
                start: *address,
                expanded: !collapsed,
            }),
            _ => None,
        }
    }

    /// Returns the rows in `range`, truncated at the end of the listing.
    pub fn page(&self, range: Range<u64>) -> Vec<Row> {
        (range.start..range.end.min(self.rows))
            .filter_map(|i| self.row(i))
            .collect()
    }

    /// Returns the heading row of the memory region that starts at `address`.
    pub fn region_heading(&self, address: u64) -> Option<u64> {
        let first = self
            .spans
            .partition_point(|(_, span)| span.address() < address);
        self.spans[first..]
            .iter()
            .take_while(|(_, span)| span.address() == address)
            .find_map(|(index, span)| {
                matches!(span, Span::Single(Row::Region { .. })).then_some(*index)
            })
    }

    /// Returns the index of the row that shows `address`.
    pub fn row_for_address(&self, address: u64) -> Option<u64> {
        // Spans are built in address order. Lower-bound preserves the function
        // heading at an exact entry; the preceding instruction/data span owns
        // interior bytes. No additional address index or row expansion is needed.
        let next = self
            .spans
            .partition_point(|(_, span)| span.address() < address);

        let candidate = if self
            .spans
            .get(next)
            .is_some_and(|(_, span)| span.address() == address)
        {
            next
        } else {
            next.checked_sub(1)?
        };

        // Region, run and label headings are not byte positions: an address at their
        // start belongs to what follows them (a function heading is kept).
        let mut candidate = candidate;

        while let Some((
            _,
            Span::Single(
                Row::Region { start, .. } | Row::Gap { start, .. } | Row::Label { address: start },
            ),
        )) = self.spans.get(candidate)
            && *start == address
        {
            candidate += 1;
        }
        let (index, span) = self.spans.get(candidate)?;

        match span {
            Span::Instructions(run) => {
                let code = run.instructions();
                let offset = code
                    .partition_point(|i| i.address <= address)
                    .checked_sub(1)?;
                let instruction = &code[offset];
                (address - instruction.address < instruction.bytes.len() as u64)
                    .then_some(index + offset as u64)
            }
            Span::Undefined { start, length } if address - start < *length => {
                Some(index + address / 16 - start / 16)
            }
            Span::Array {
                collapsed,
                address: start,
                element,
                count,
                layout,
                rows,
                ..
            } if address - start < count * element.size(*layout) => Some(match collapsed {
                // The array's start is its heading, as a composite's is.
                true => *index,
                false if address == *start => *index,
                false => index + 1 + rows.row((address - start) / element.size(*layout)),
            }),
            Span::Composite {
                collapsed,
                address: start,
                count,
                element,
                lines,
                ..
            } if address - start < count * element => Some(match collapsed {
                // The item's start is its heading, as an entry is its function's.
                true => *index,
                false if address == *start => *index,
                false => {
                    let item = (address - start) / element;
                    let within = (address - start) % element;

                    // The deepest line holding the byte: lines are in byte
                    // order with a record's line before its fields.
                    let mut line = lines.partition_point(|line| line.offset <= within);

                    while line > 0 && lines[line - 1].offset + lines[line - 1].size.max(1) <= within
                    {
                        line -= 1;
                    }
                    let line = line.saturating_sub(1) as u64;
                    let several = u64::from(*count > 1);
                    index + 1 + item * Span::per_element(*count, lines.len()) + several + line
                }
            }),
            Span::Padding {
                start,
                end,
                expanded,
                code,
                ..
            } if address < *end => Some(match (expanded, code) {
                (false, _) => *index,
                (true, Some(code)) => {
                    index + code.partition_point(|row| row.address() <= address) as u64 - 1
                }
                (true, None) => index + (address - start) / 16,
            }),
            Span::Single(Row::Unmapped { .. }) => None,
            Span::Single(row) if row.address() == address => Some(*index),
            Span::Single(row @ (Row::Instruction { .. } | Row::Data { .. }))
                if address - row.address() < row.byte_len() =>
            {
                Some(*index)
            }
            _ => None,
        }
    }

    /// Returns the heading row and byte range of the unclassified run containing `address`.
    pub fn gap_at(&self, address: u64) -> Option<(u64, Range<u64>)> {
        let mut index = self
            .spans
            .partition_point(|(_, span)| span.address() <= address);

        while index > 0 {
            index -= 1;

            match &self.spans[index] {
                (row, Span::Single(Row::Gap { start, end })) => {
                    return (*start <= address && address < *end).then_some((*row, *start..*end));
                }
                (_, Span::Undefined { .. } | Span::Padding { code: None, .. }) => {}
                _ => return None,
            }
        }

        None
    }

    /// Returns the byte range and expansion state of the padding run containing `address`.
    pub fn padding_at(&self, address: u64) -> Option<(Range<u64>, bool)> {
        let index = self
            .spans
            .partition_point(|(_, span)| span.address() <= address)
            .checked_sub(1)?;
        match &self.spans[index].1 {
            Span::Padding {
                start,
                end,
                expanded,
                ..
            } if address < *end => Some((*start..*end, *expanded)),
            _ => None,
        }
    }

    /// Returns the byte range and expansion state of the fold of `kind` that contains
    /// `address`.
    pub fn fold_at(&self, kind: FoldKind, address: u64) -> Option<(Range<u64>, bool)> {
        match kind {
            FoldKind::Item => self.item_at(address),
            FoldKind::Padding => self.padding_at(address),
        }
    }

    /// Expands or collapses the padding run starting at `start`.
    ///
    /// Shifts subsequent spans' row offsets in place and returns `true` if the state changed.
    pub fn set_padding_expanded(&mut self, start: u64, expand: bool) -> bool {
        self.reshape(start, |span| match span {
            Span::Padding { expanded, .. } if *expanded != expand => {
                *expanded = expand;
                true
            }
            _ => false,
        })
    }

    /// Returns the byte range and expansion state of the array or user-typed item that
    /// contains `address`.
    pub fn item_at(&self, address: u64) -> Option<(Range<u64>, bool)> {
        let index = self
            .spans
            .partition_point(|(_, span)| span.address() <= address)
            .checked_sub(1)?;

        match &self.spans[index].1 {
            Span::Array {
                collapsed,
                address: start,
                element,
                count,
                layout,
                ..
            } if address - start < count * element.size(*layout) => {
                Some((*start..start + count * element.size(*layout), !collapsed))
            }
            Span::Composite {
                collapsed,
                address: start,
                count,
                element,
                ..
            } if address - start < count * element => {
                Some((*start..start + count * element, !collapsed))
            }
            _ => None,
        }
    }

    /// Expands or collapses the array or user-typed item starting at `start`, like padding.
    pub fn set_item_expanded(&mut self, start: u64, expand: bool) -> bool {
        self.reshape(start, |span| match span {
            Span::Array { collapsed, .. } | Span::Composite { collapsed, .. }
                if *collapsed == expand =>
            {
                *collapsed = !expand;
                true
            }
            _ => false,
        })
    }

    /// Restores view expansion choices in one pass.
    ///
    /// Repeated single-item reshapes would shift the same suffix once for each saved choice.
    pub fn restore_expansion(
        &mut self,
        padding: &std::collections::BTreeSet<u64>,
        items: &std::collections::BTreeSet<u64>,
    ) -> bool {
        let mut changed = false;
        let mut rows = 0;

        for (row, span) in &mut self.spans {
            match span {
                Span::Padding {
                    start, expanded, ..
                } => {
                    let desired = padding.contains(start);
                    changed |= *expanded != desired;
                    *expanded = desired;
                }
                Span::Array {
                    address, collapsed, ..
                }
                | Span::Composite {
                    address, collapsed, ..
                } => {
                    let desired = items.contains(address);
                    changed |= *collapsed != desired;
                    *collapsed = desired;
                }
                _ => {}
            }
            *row = rows;
            rows += span.rows();
        }
        self.rows = rows;

        changed
    }

    // Applies `change` to the first span at `start` it accepts, then moves the
    // later spans by the change in its row count.
    //
    // Nothing else is rebuilt.
    fn reshape(&mut self, start: u64, mut change: impl FnMut(&mut Span) -> bool) -> bool {
        let first = self
            .spans
            .partition_point(|(_, span)| span.address() < start);
        let mut index = first;

        while index < self.spans.len() && self.spans[index].1.address() == start {
            let before = self.spans[index].1.rows();
            if change(&mut self.spans[index].1) {
                let after = self.spans[index].1.rows();

                for (row, _) in &mut self.spans[index + 1..] {
                    *row = *row + after - before;
                }
                self.rows = self.rows + after - before;
                return true;
            }
            index += 1;
        }

        false
    }

    fn push(&mut self, span: Span) {
        let count = span.rows();
        self.spans.push((self.rows, span));
        self.rows += count;
    }

    // Appends instruction `index` of `code`, extending the run before it when it continues
    // that run. A listing reads all its instructions from a single list.
    fn push_instruction(&mut self, code: &Instructions, index: usize) {
        if let Some((_, Span::Instructions(run))) = self.spans.last_mut()
            && run.range.end == index
        {
            run.range.end += 1;
        } else {
            self.spans.push((
                self.rows,
                Span::Instructions(InstructionRun {
                    code: code.clone(),
                    range: index..index + 1,
                }),
            ));
        }
        self.rows += 1;
    }

    fn push_object(
        &mut self,
        object: ListingObject,
        code: &Instructions,
        layout: DataLayout,
        types: &std::sync::Arc<crate::types::TypeTable>,
    ) {
        match object {
            ListingObject::Instruction(index, _) => self.push_instruction(code, index),
            ListingObject::Data(data) => self.push(data_span(data, layout, types)),
        }
    }
}

//
// MARK: Listing construction
//
/// Unclassified runs at least this long get a heading row.
pub const GAP_HEADING_BYTES: u64 = 32;

/// Filler runs of at least this many whole lines collapse.
const PADDING_LINES: u64 = 4;

impl Program {
    fn push_unclassified(&self, listing: &mut Listing, start: u64, end: u64) {
        if end - start >= GAP_HEADING_BYTES {
            listing.push(Span::Single(Row::Gap { start, end }));
        }
        let mut cursor = start;

        for (from, to, byte) in self.padding_runs(start, end) {
            if from > cursor {
                listing.push(Span::Undefined {
                    start: cursor,
                    length: from - cursor,
                });
            }
            listing.push(Span::Padding {
                start: from,
                end: to,
                fill: Fill::Byte(byte),
                expanded: false,
                code: None,
            });
            cursor = to;
        }

        if cursor < end {
            listing.push(Span::Undefined {
                start: cursor,
                length: end - cursor,
            });
        }
    }

    /// Runs of whole 16-byte lines of one filler byte (00, ff or cc) in
    /// `start..end`, at least `PADDING_LINES` long. Retained bytes are checked
    /// line by line; a block's zero-fill tail is known zero and costs nothing.
    /// Unbacked bytes end a run.
    fn padding_runs(&self, start: u64, end: u64) -> Vec<(u64, u64, u8)> {
        let mut runs = Vec::new();
        let (Some(first), last) = (start.checked_next_multiple_of(16), end & !15) else {
            return runs;
        };

        if last <= first || (last - first) / 16 < PADDING_LINES {
            return runs;
        }
        let mut current: Option<(u64, u8)> = None;
        let mut step = |runs: &mut Vec<_>, at: u64, filler: Option<u8>| {
            if let Some((from, byte)) = current
                && filler != Some(byte)
            {
                if (at - from) / 16 >= PADDING_LINES {
                    runs.push((from, at, byte));
                }
                current = None;
            }
            if current.is_none() {
                current = filler.map(|byte| (at, byte));
            }
        };
        let line_filler = |line: &[u8]| {
            (matches!(line[0], 0x00 | 0xff | 0xcc) && line.iter().all(|b| *b == line[0]))
                .then_some(line[0])
        };
        let mut at = first;

        while at < last {
            let Some(block) = self
                .memory
                .iter()
                .find(|block| at >= block.start && at - block.start < block.length)
            else {
                step(&mut runs, at, None);
                let next = self
                    .memory
                    .iter()
                    .map(|block| block.start)
                    .filter(|start| *start > at)
                    .min()
                    .and_then(|start| start.checked_next_multiple_of(16));
                match next {
                    Some(next) => at = next,
                    None => break,
                }
                continue;
            };
            let block_end = block.start.saturating_add(block.length).min(last);
            let stored_end = block
                .start
                .saturating_add(block.bytes.len() as u64)
                .min(block_end);
            while at + 16 <= stored_end {
                let offset = (at - block.start) as usize;
                step(
                    &mut runs,
                    at,
                    line_filler(&block.bytes[offset..offset + 16]),
                );
                at += 16;
            }
            let tail_end = block_end & !15;
            if at >= stored_end && tail_end > at {
                // Zero fill: every whole line up to the block's end is zero.
                step(&mut runs, at, Some(0));
                at = tail_end;
            } else if at < last {
                // A line crossing retained bytes and zero fill, or two blocks.
                let filler = self.read(at..at + 16).as_deref().and_then(line_filler);
                step(&mut runs, at, filler);
                at += 16;
            }
        }
        step(&mut runs, at.min(last), None);

        runs
    }

    //
    // MARK: Image queries
    //
    /// Reads a byte from the loaded image, including loader-defined zero fill.
    ///
    /// When the address has no memory backing, falls back to the bytes retained by a
    /// decoded instruction or data item.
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

        // Decoded rows are sorted and nonoverlapping. Missing backing is
        // common in firmware MMIO regions; scanning every decoded object for
        // each displayed unknown byte makes those views stall after analysis.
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

    /// Returns where a raw image's analysis started, as its options say.
    pub fn raw_entry(&self) -> Option<u64> {
        self.raw_image.as_ref()?;
        self.analysis.as_ref()?.entry
    }

    /// Returns `true` for 32-bit ARM.
    ///
    /// The instruction set is named by a Sleigh language ID (`ARM:LE:32:v8`, raw images)
    /// or by the loader architecture (`Arm`, other files). Code pointers set bit 0 for
    /// Thumb.
    pub fn arm32(&self) -> bool {
        self.architecture.starts_with("ARM") || self.architecture == "Arm"
    }

    /// Returns the data item starting at `address` (data items are sorted by address).
    pub fn data_at(&self, address: u64) -> Option<&DefinedData> {
        let index = self.data.partition_point(|d| d.address < address);
        self.data.get(index).filter(|d| d.address == address)
    }

    /// Returns the bytes in `range`, borrowing directly when contained in a single memory block.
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

    /// Copies a mapped range, including loader-defined zero fill.
    ///
    /// Returns `None` when any byte is unmapped or has no retained backing.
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

    /// Sets the debug-info layer, whose types also become the program types.
    ///
    /// User knowledge composes over these types, so a program without user types needs no
    /// composition.
    pub fn set_debug(&mut self, debug: std::sync::Arc<crate::types::DebugInfo>) {
        self.types = std::sync::Arc::new(debug.types.clone());
        self.debug = debug;
    }

    /// Returns `address` as a location in this program's image and address space.
    pub fn location(&self, address: u64) -> Location {
        Location {
            image: self.image.clone(),
            address_space: self.address_space.clone(),
            virtual_address: address,
        }
    }

    /// Returns the innermost function containing `address` using an indexed lookup.
    ///
    /// When function extents overlap, selects the one with the latest start address.
    pub fn function_at(&self, address: u64) -> Option<&Function> {
        self.functions.at(address)
    }

    /// Returns the end of the contiguous mapped run containing an address.
    ///
    /// Loader and composed snapshots keep regions sorted, and section names do not break
    /// byte continuity.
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

    /// Returns `true` if the instruction at `address` gets a label row in the listing.
    ///
    /// Branch targets, loader labels and user names get one, unless a function heading
    /// already names the address. [`Listing::set_label`] keeps a listing in step with this
    /// after the user names change.
    pub fn has_label_row(&self, address: u64) -> bool {
        let named = self.labels.contains_key(&address)
            || self.user_labels.contains(&address)
            || self.branch_targets().any(|target| target == address);
        named && self.functions.starting_at(address).is_none()
    }

    // Returns the targets of branches, which get label rows.
    fn branch_targets(&self) -> impl Iterator<Item = u64> + '_ {
        self.instructions
            .iter()
            .filter(|instruction| {
                matches!(
                    instruction.reference_kind,
                    ReferenceKind::Branch | ReferenceKind::ConditionalBranch
                )
            })
            .filter_map(|instruction| instruction.target)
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

        // Coverage lookup allows an object/backing block to cross adjacent named
        // regions, but never a hole. It also avoids memory-block × region scans.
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
        for data in &self.data {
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

    // Returns the instructions and data of the program in address order.
    fn objects(&self) -> Box<dyn Iterator<Item = ListingObject<'_>> + '_> {
        // Instructions and data are each kept in address order, so they are merged.
        // Anything else is sorted first.
        let instructions = self
            .instructions
            .iter()
            .enumerate()
            .map(|(index, instruction)| ListingObject::Instruction(index, instruction));
        if self.instructions.is_sorted_by_key(|i| i.address)
            && self.data.is_sorted_by_key(|d| d.address)
        {
            let mut instructions = instructions.peekable();
            let mut data = self.data.iter().peekable();
            Box::new(std::iter::from_fn(move || {
                match (instructions.peek(), data.peek()) {
                    (Some(instruction), Some(item)) if item.address < instruction.address() => {
                        data.next().map(ListingObject::Data)
                    }
                    (Some(_), _) => instructions.next(),
                    (None, _) => data.next().map(ListingObject::Data),
                }
            }))
        } else {
            let mut objects: Vec<_> = instructions
                .chain(self.data.iter().map(ListingObject::Data))
                .collect();
            objects.sort_unstable_by_key(ListingObject::address);
            Box::new(objects.into_iter())
        }
    }

    /// Returns the semantic listing of the program's rows.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`Self::check`].
    pub fn listing(&self) -> Result<Listing, &'static str> {
        self.check()?;
        let mut regions: Vec<_> = self.regions.iter().collect();
        regions.sort_by_key(|r| r.start);

        // Function starts in address order, the first function in the list
        // for each; objects arrive in address order, so a cursor finds the
        // heading for each.
        let mut function_starts: Vec<(u64, &Function)> =
            self.functions.iter().map(|f| (f.start, f)).collect();
        function_starts.sort_by_key(|(start, _)| *start);
        function_starts.dedup_by_key(|(start, _)| *start);
        let starts_function = |address: u64| {
            function_starts
                .binary_search_by_key(&address, |(s, _)| *s)
                .is_ok()
        };
        let mut next_function = 0;

        // Branch targets, loader labels and user names inside code get a label row, unless a
        // function heading already names the address. This is the rule of `has_label_row`,
        // gathered once for the whole program.
        // Objects arrive in address order, so a cursor over the sorted labels answers each
        // instruction without a lookup.
        let mut labeled: Vec<u64> = self
            .branch_targets()
            .chain(self.labels.keys().copied())
            .chain(self.user_labels.iter().copied())
            .filter(|address| !starts_function(*address))
            .collect();
        labeled.sort_unstable();
        labeled.dedup();
        let mut labels = labeled.into_iter().peekable();
        let mut has_label = |address: u64| {
            while labels.next_if(|label| *label < address).is_some() {}
            labels.next_if_eq(&address).is_some()
        };

        let mut listing = Listing {
            // Instructions share compact runs; headings and data split them.
            spans: Vec::new(),
            rows: 0,
        };
        let code = &self.instructions;
        let mut objects = self.objects().peekable();
        let mut previous_end = None;
        let mut object_end = 0;

        for region in &regions {
            let end = region.end().unwrap();
            if let Some(previous) = previous_end
                && previous < region.start
            {
                listing.push(Span::Single(Row::Unmapped {
                    start: previous,
                    end: region.start,
                }));
            }

            // An item crossing into this region keeps its row; the region's
            // heading would otherwise land after it, mid-item.
            if object_end <= region.start {
                listing.push(Span::Single(Row::Region {
                    start: region.start,
                    end,
                    name: region.name.clone(),
                    permissions: [
                        (region.readable, 'r'),
                        (region.writable, 'w'),
                        (region.executable, 'x'),
                    ]
                    .iter()
                    .map(|(set, flag)| if *set { *flag } else { '-' })
                    .collect(),
                }));
            }
            while objects
                .peek()
                .is_some_and(|object| object.address() < region.start)
            {
                objects.next();
            }
            let mut cursor = region.start.max(object_end);

            while objects.peek().is_some_and(|object| object.address() < end) {
                let object = objects.next().unwrap();
                let address = object.address();
                let next = address + object.length();
                if address > cursor {
                    self.push_unclassified(&mut listing, cursor, address);
                }
                while function_starts
                    .get(next_function)
                    .is_some_and(|(start, _)| *start < address)
                {
                    next_function += 1;
                }
                if let Some((_, function)) = function_starts
                    .get(next_function)
                    .filter(|(start, _)| *start == address)
                {
                    listing.push(Span::Single(Row::Function {
                        address,
                        name: function.name.clone(),
                    }));
                }

                // Filler between functions collapses like unclassified padding.
                let outside = |address: u64| {
                    !starts_function(address) && self.functions.at(address).is_none()
                };
                let filler = |object: &ListingObject| matches!(object, ListingObject::Instruction(_, i) if i.filler);
                if filler(&object) && outside(address) {
                    let mut run = vec![object];
                    let mut run_end = next;

                    while let Some(following) = objects.peek()
                        && following.address() == run_end
                        && following.address() < end
                        && filler(following)
                        && outside(following.address())
                    {
                        let following = objects.next().unwrap();
                        run_end = following.address() + following.length();
                        run.push(following);
                    }
                    if run.len() >= 2 {
                        let mut mnemonics: Vec<String> = Vec::new();

                        for object in &run {
                            if let ListingObject::Instruction(_, i) = object {
                                let mnemonic = i.mnemonic.trim().to_ascii_lowercase();
                                if !mnemonics.contains(&mnemonic) {
                                    mnemonics.push(mnemonic);
                                }
                            }
                        }
                        listing.push(Span::Padding {
                            start: address,
                            end: run_end,
                            fill: Fill::Code {
                                mnemonic: mnemonics.join("/"),
                                count: run.len() as u64,
                            },
                            expanded: false,
                            code: Some(run.into_iter().map(|o| o.row(self.layout)).collect()),
                        });
                    } else {
                        for object in run {
                            listing.push_object(object, code, self.layout, &self.types);
                        }
                    }
                    cursor = run_end;
                    object_end = run_end;
                    continue;
                }
                if matches!(object, ListingObject::Instruction(..)) && has_label(address) {
                    listing.push(Span::Single(Row::Label { address }));
                }
                listing.push_object(object, code, self.layout, &self.types);
                cursor = next;
                object_end = next;
            }
            if cursor < end {
                self.push_unclassified(&mut listing, cursor, end);
            }
            previous_end = Some(end);
        }

        Ok(listing)
    }
}

/// Creates a small hand-written program for unit tests and examples.
///
/// The application never shows it because its views hold only programs loaded from files.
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
    };
    // The engine reports conditional and plain branches alike.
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
        relocatable: false,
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
        image: "kirin.sample.v1".into(),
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
        }],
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

        // Nested, overlapping, empty, a duplicate start and gaps, unsorted.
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
    fn unclassified_rows_align_to_sixteen_byte_lines() {
        let span = Span::Undefined {
            start: 0x1003,
            length: 0x30,
        };
        assert_eq!(span.rows(), 4);
        let rows: Vec<_> = (0..4)
            .map(|i| match span.row(i) {
                Row::Undefined { start, end } => (start, end),
                _ => unreachable!(),
            })
            .collect();
        assert_eq!(
            rows,
            [
                (0x1003, 0x1010),
                (0x1010, 0x1020),
                (0x1020, 0x1030),
                (0x1030, 0x1033)
            ]
        );
        let mut listing = Listing {
            spans: vec![],
            rows: 0,
        };
        listing.push(span);
        assert_eq!(listing.row_for_address(0x1003), Some(0));
        assert_eq!(listing.row_for_address(0x100f), Some(0));
        assert_eq!(listing.row_for_address(0x1010), Some(1));
        assert_eq!(listing.row_for_address(0x1032), Some(3));
        assert_eq!(listing.row_for_address(0x1033), None);
        assert_eq!(undefined_rows(0x1000, 0x10), 1);
        assert_eq!(undefined_rows(0x100f, 2), 2);
        assert_eq!(undefined_rows(u64::MAX - 15, 16), 1);
    }

    #[test]
    fn long_unclassified_runs_get_a_heading_and_padding_collapses() {
        let mut program = sample();
        program.instructions.clear();
        program.data.clear();
        program.functions.clear();
        let mut bytes = vec![0; 0x80];
        bytes[..0x13].fill(0xaa);
        program.memory = vec![MemoryBlock {
            start: 0x1000,
            length: 0x80,
            file_offset: 0,
            source: None,
            bytes: bytes.into(),
        }];
        let mut listing = program.listing().unwrap();
        let rows = listing.page(0..6);
        assert!(matches!(rows[0], Row::Region { start: 0x1000, .. }));
        assert!(matches!(
            rows[1],
            Row::Gap {
                start: 0x1000,
                end: 0x1080
            }
        ));
        assert!(matches!(rows[2], Row::Undefined { start: 0x1000, .. }));
        assert!(matches!(rows[3], Row::Undefined { start: 0x1010, .. }));
        assert!(matches!(
            rows[4],
            Row::Padding {
                start: 0x1020,
                end: 0x1080,
                fill: Fill::Byte(0)
            }
        ));

        // The heading is not a byte position; padding holds all its bytes.
        assert_eq!(listing.row_for_address(0x1000), Some(2));
        assert_eq!(listing.row_for_address(0x107f), Some(4));
        assert_eq!(listing.region_heading(0x1000), Some(0));
        assert_eq!(listing.region_heading(0x1010), None);
        let total = listing.len();
        assert!(listing.set_padding_expanded(0x1020, true));
        assert!(!listing.set_padding_expanded(0x1020, true));
        assert_eq!(listing.len(), total + 5);
        assert_eq!(listing.row_for_address(0x1030), Some(5));
        assert!(matches!(
            listing.row(9).unwrap(),
            Row::Undefined {
                start: 0x1070,
                end: 0x1080
            }
        ));

        // Spans after the run moved by the same number of rows.
        assert_eq!(
            listing.row_for_address(0x2000).map(|row| row - 5),
            program.listing().unwrap().row_for_address(0x2000)
        );
        assert!(listing.set_padding_expanded(0x1020, false));
        assert_eq!(listing.len(), total);
        assert_eq!(listing.padding_at(0x1050), Some((0x1020..0x1080, false)));
        assert_eq!(listing.gap_at(0x1050), Some((1, 0x1000..0x1080)));
        assert_eq!(listing.gap_at(0x1000), Some((1, 0x1000..0x1080)));
        assert_eq!(listing.padding_at(0x101f), None);
    }

    #[test]
    fn filler_between_functions_collapses_and_expands_to_its_instructions() {
        let mut program = sample();
        let template = program.instructions[0].clone();

        for (address, mnemonic, length) in [
            (0x1013, "INT3", 1u8),
            (0x1014, "INT3", 1),
            (0x1015, "NOP", 3),
        ] {
            program.instructions.push(Instruction {
                address,
                bytes: vec![0xcc; length as usize].into(),
                mnemonic: mnemonic.into(),
                operands: "".into(),
                target: None,
                filler: true,
                ..template.clone()
            });
        }
        program.instructions.sort_by_key(|i| i.address);
        let mut listing = program.listing().unwrap();
        let row = listing.row_for_address(0x1016).unwrap();
        assert_eq!(
            listing.row(row).unwrap(),
            Row::Padding {
                start: 0x1013,
                end: 0x1018,
                fill: Fill::Code {
                    mnemonic: "int3/nop".into(),
                    count: 3
                }
            }
        );
        assert_eq!(listing.row_for_address(0x1013), Some(row));
        let total = listing.len();
        assert!(listing.set_padding_expanded(0x1013, true));
        assert_eq!(listing.len(), total + 2);
        assert_eq!(listing.row_for_address(0x1016), Some(row + 2));
        assert!(matches!(
            listing.row(row + 1).unwrap(),
            Row::Instruction {
                address: 0x1014,
                ..
            }
        ));

        // Filler inside a function stays as it is.
        program.functions[0].end = 0x1018;
        let listing = program.listing().unwrap();
        assert!(matches!(
            listing
                .row(listing.row_for_address(0x1014).unwrap())
                .unwrap(),
            Row::Instruction { .. }
        ));
    }

    #[test]
    fn batch_expansion_matches_individual_changes_and_restores_defaults() {
        let mut original = Listing {
            spans: Vec::new(),
            rows: 0,
        };
        let mut padding = std::collections::BTreeSet::new();
        let mut arrays = std::collections::BTreeSet::new();

        for index in 0..512u64 {
            let start = 0x1000 + index * 0x100;
            original.push(Span::Padding {
                start,
                end: start + 0x80,
                fill: Fill::Byte(0),
                expanded: false,
                code: None,
            });
            original.push(Span::Array {
                collapsed: false,
                address: start + 0x80,
                label: "array".into(),
                element: Scalar::Unsigned(1),
                count: 128,
                layout: sample().layout,
                bytes: vec![7; 128].into(),
                rows: ElementRows::new(&[7; 128], 1, 16),
                width: 4,
            });
            if index % 3 != 0 {
                padding.insert(start);
            }
            if index % 2 == 0 {
                arrays.insert(start + 0x80);
            }
        }
        original.push(Span::Undefined {
            start: 0x21000,
            length: 1 << 40,
        });
        let mut individual = original.clone();

        for start in &padding {
            assert!(individual.set_padding_expanded(*start, true));
        }

        for start in &arrays {
            assert!(individual.set_item_expanded(*start, false));
        }

        // Removed or reclassified items have no effect.
        padding.insert(0x1001);
        arrays.insert(u64::MAX);
        let mut batch = original.clone();
        assert!(batch.restore_expansion(&padding, &arrays));
        assert!(!batch.restore_expansion(&padding, &arrays));
        assert_eq!(batch.len(), individual.len());

        for (row, span) in &individual.spans {
            assert_eq!(batch.row(*row), individual.row(*row));
            assert_eq!(
                batch.row_for_address(span.address()),
                individual.row_for_address(span.address())
            );
            let last = row + span.rows() - 1;
            assert_eq!(batch.row(last), individual.row(last));
        }
        assert!(batch.restore_expansion(&Default::default(), &Default::default()));
        assert_eq!(batch.len(), original.len());

        for (row, _) in &original.spans {
            assert_eq!(batch.row(*row), original.row(*row));
        }
    }

    #[test]
    fn branch_targets_get_a_label_row_above_their_instruction() {
        let program = sample();
        let listing = program.listing().unwrap();
        let target = listing.row_for_address(0x1012).unwrap();
        assert!(matches!(
            listing.row(target).unwrap(),
            Row::Instruction {
                address: 0x1012,
                ..
            }
        ));
        assert_eq!(
            listing.row(target - 1),
            Some(Row::Label { address: 0x1012 })
        );

        // A function entry keeps its function heading only.
        let entry = listing.row_for_address(0x1000).unwrap();
        assert!(matches!(listing.row(entry).unwrap(), Row::Function { .. }));
        assert!(
            !(0..listing.len())
                .any(|index| listing.row(index) == Some(Row::Label { address: 0x1000 }))
        );
    }

    #[test]
    fn naming_an_instruction_edits_the_listing_as_a_rebuild_would() {
        let mut program = sample();
        let mut listing = program.listing().unwrap();
        let addresses: Vec<u64> = program
            .instructions
            .iter()
            .map(|instruction| instruction.address)
            .collect();
        let rows = |listing: &Listing| listing.page(0..listing.len());

        for &address in &addresses {
            for named in [true, false] {
                if named {
                    program.user_labels.insert(address);
                } else {
                    program.user_labels.remove(&address);
                }
                listing.set_label(address, program.has_label_row(address));
                assert_eq!(
                    rows(&listing),
                    rows(&program.listing().unwrap()),
                    "{address:#x}"
                );
                for &other in &addresses {
                    assert_eq!(
                        listing.row_for_address(other),
                        program.listing().unwrap().row_for_address(other)
                    );
                }
            }
        }
    }

    #[test]
    fn arrays_collapse_to_one_row_and_expand_back() {
        let mut program = sample();
        program.data.push(DefinedData {
            address: 0x1020,
            bytes: (0..32).collect(),
            label: "table".into(),
            display: String::new(),
            kind: DataType::Array {
                element: Scalar::Unsigned(1),
                count: 32,
            },
        });
        let mut listing = program.listing().unwrap();
        let heading = listing.row_for_address(0x1020).unwrap();
        assert!(matches!(
            listing.row(heading).unwrap(),
            Row::Item { kind: ItemKind::Array, length: 32, ref title, collapsed: false, .. }
                if title == "u8[32]"
        ));
        assert_eq!(listing.row_for_address(0x1021), Some(heading + 1));
        assert_eq!(listing.row_for_address(0x1030), Some(heading + 2));
        assert!(matches!(
            listing.row(heading + 2).unwrap(),
            Row::Elements { first: 16, count: 16, ref values, repeated: false, .. }
                if values[0] == "0x10" && values.len() == 16
        ));
        assert_eq!(listing.item_at(0x1031), Some((0x1020..0x1040, true)));
        let total = listing.len();
        assert!(listing.set_item_expanded(0x1020, false));
        assert!(!listing.set_item_expanded(0x1020, false));
        assert_eq!(listing.len(), total - 2);
        assert_eq!(listing.row_for_address(0x1030), Some(heading));
        assert!(matches!(
            listing.row(heading).unwrap(),
            Row::Item {
                length: 32,
                collapsed: true,
                ..
            }
        ));
        assert!(listing.set_item_expanded(0x1020, true));
        assert_eq!(listing.len(), total);
    }

    #[test]
    fn arrays_show_lines_of_one_repeated_value_as_one_row() {
        let mut program = sample();
        let mut bytes: Vec<u8> = (0..16).collect();
        bytes.extend([0; 32]);
        bytes.extend([9; 8]);
        program.data.push(DefinedData {
            address: 0x1048,
            bytes,
            label: "table".into(),
            display: String::new(),
            kind: DataType::Array {
                element: Scalar::Unsigned(1),
                count: 56,
            },
        });
        let listing = program.listing().unwrap();
        let heading = listing.row_for_address(0x1048).unwrap();
        let rows: Vec<_> = (heading + 1..heading + 4)
            .map(|index| match listing.row(index).unwrap() {
                Row::Elements {
                    first,
                    count,
                    values,
                    repeated,
                    ..
                } => format!(
                    "{first}+{count}{}:{}",
                    if repeated { "×" } else { "" },
                    values[0]
                ),
                other => panic!("{other:?}"),
            })
            .collect();

        // A single uniform line stays a line of its own.
        assert_eq!(rows, ["0+16:0x00", "16+32×:0x00", "48+8:0x09"]);
        assert_eq!(listing.row_for_address(0x1048 + 40), Some(heading + 2));
        assert_eq!(listing.row_for_address(0x1048 + 49), Some(heading + 3));
        assert!(!matches!(
            listing.row(heading + 4),
            Some(Row::Elements { .. })
        ));
    }

    #[test]
    fn runs_off_line_boundaries_fold_and_cut_their_neighbouring_lines_short() {
        // 5 distinct bytes, 40 zeros, then 20 distinct bytes, shown 16 to a line.
        let mut bytes: Vec<u8> = (1..=5).collect();
        bytes.extend([0; 40]);
        bytes.extend(100..120);
        let rows = ElementRows::new(&bytes, 1, 16);
        let shown: Vec<_> = (0..rows.len()).map(|row| rows.elements(row)).collect();

        assert_eq!(
            shown,
            [
                (0, 5, false),
                (5, 40, true),
                (45, 3, false),
                (48, 16, false),
                (64, 1, false)
            ]
        );
        for (row, (first, count, _)) in shown.into_iter().enumerate() {
            assert_eq!(rows.row(first), row as u64);
            assert_eq!(rows.row(first + count - 1), row as u64);
        }
    }

    #[test]
    fn composite_items_list_their_fields_map_addresses_and_collapse() {
        use crate::types::{Field, TypeDef, TypeExpr, TypeId, TypeKind, TypeTable};
        let mut program = sample();

        // "Hello, Kirin!\0" as two 7-byte { u8 tag; char text[6]; } records.
        let mut types = TypeTable::default();
        types.insert(
            TypeId(1),
            TypeDef {
                name: "Pair".into(),
                kind: TypeKind::Struct {
                    size: 7,
                    fields: vec![
                        Field {
                            offset: 0,
                            name: "tag".into(),
                            ty: TypeExpr::Scalar(Scalar::Unsigned(1)),
                            comment: String::new(),
                            bits: None,
                        },
                        Field {
                            offset: 1,
                            name: "text".into(),
                            ty: TypeExpr::Array(Box::new(TypeExpr::Char), 6),
                            comment: String::new(),
                            bits: None,
                        },
                    ],
                },
                comment: String::new(),
                provenance: Default::default(),
            },
        );
        program.types = std::sync::Arc::new(types);
        let greeting = program
            .data
            .iter_mut()
            .find(|d| d.label == "greeting")
            .unwrap();
        greeting.kind = DataType::Typed {
            id: TypeId(1),
            count: 2,
        };
        let plain = sample().listing().unwrap().len();
        let mut listing = program.listing().unwrap();

        // Heading, then two elements of an element row and two field rows.
        assert_eq!(listing.len(), plain + 6);
        let heading = listing.row_for_address(0x2000).unwrap();
        assert!(matches!(
            listing.row(heading).unwrap(),
            Row::Item { kind: ItemKind::Array, ref title, length: 14, .. }
                if title == "struct Pair[2]"
        ));
        let rows: Vec<_> = (heading + 1..heading + 7)
            .map(|index| match listing.row(index).unwrap() {
                Row::Field { path, value, .. } => format!("{path}={value}"),
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(
            rows,
            [
                "[0]={ 0x48, \"ello, \" }",
                "[0].tag=0x48",
                "[0].text=\"ello, \"",
                "[1]={ 0x4b, \"irin!\" }",
                "[1].tag=0x4b",
                "[1].text=\"irin!\""
            ]
        );
        assert_eq!(listing.row_for_address(0x2003), Some(heading + 3));
        assert_eq!(listing.row_for_address(0x2007), Some(heading + 5));
        assert_eq!(listing.item_at(0x2008), Some((0x2000..0x200e, true)));
        assert!(listing.set_item_expanded(0x2000, false));
        assert_eq!(listing.len(), plain);
        assert_eq!(listing.row_for_address(0x2009), Some(heading));
        assert!(matches!(
            listing.row(heading).unwrap(),
            Row::Item {
                collapsed: true,
                ..
            }
        ));
    }

    #[test]
    fn large_typed_tables_list_without_materializing_rows() {
        use crate::types::{Field, TypeDef, TypeExpr, TypeId, TypeKind, TypeTable};
        let entry = TypeDef {
            name: "Entry".into(),
            kind: TypeKind::Struct {
                size: 0x10,
                fields: vec![
                    Field {
                        offset: 0,
                        name: "id".into(),
                        ty: TypeExpr::Scalar(Scalar::Unsigned(4)),
                        comment: String::new(),
                        bits: None,
                    },
                    Field {
                        offset: 4,
                        name: "flags".into(),
                        ty: TypeExpr::Scalar(Scalar::Unsigned(2)),
                        comment: String::new(),
                        bits: None,
                    },
                    Field {
                        offset: 8,
                        name: "handler".into(),
                        ty: TypeExpr::Pointer(Box::new(TypeExpr::Void)),
                        comment: "called on match".into(),
                        bits: None,
                    },
                ],
            },
            comment: String::new(),
            provenance: Default::default(),
        };
        let table = |count: u32| {
            let mut program = sample();
            let mut types = TypeTable::default();
            types.insert(TypeId(1), entry.clone());
            program.types = std::sync::Arc::new(types);
            let length = 0x10 * count as usize;
            let bytes: Vec<u8> = (0..count)
                .flat_map(|i| {
                    let mut record = [0u8; 0x10];
                    record[..4].copy_from_slice(&i.to_le_bytes());
                    record[4..6].copy_from_slice(&((i % 7) as u16).to_le_bytes());
                    record[8..].copy_from_slice(&(0x1000u64 + u64::from(i)).to_le_bytes());
                    record
                })
                .collect();
            program.memory.push(MemoryBlock {
                start: 0x100000,
                length: length as u64,
                file_offset: 0,
                source: None,
                bytes: bytes.clone().into(),
            });
            program.regions.push(Region {
                start: 0x100000,
                length: length as u64,
                ..program.regions[0].clone()
            });
            program.data.push(DefinedData {
                address: 0x100000,
                bytes,
                label: "entries".into(),
                display: String::new(),
                kind: DataType::Typed {
                    id: TypeId(1),
                    count,
                },
            });
            program
        };
        let program = table(12);
        let listing = program.listing().unwrap();
        let heading = listing.row_for_address(0x100000).unwrap();

        // Element row, then id, flags, an undefined gap and handler.
        let fields: Vec<_> = (heading + 1..heading + 6)
            .map(|index| match listing.row(index).unwrap() {
                Row::Field {
                    path,
                    value,
                    comment,
                    ..
                } => format!("{path}={value}{comment}"),
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(fields[0], "[0]={ 0x0, 0x0, 0x1000 }");
        assert_eq!(fields[1], "[0].id=0x0");
        assert_eq!(fields[2], "[0].flags=0x0");
        assert!(
            fields[4].starts_with("[0].handler=0x1000called on match"),
            "{fields:?}"
        );
        let last = listing.row_for_address(0x100000 + 11 * 0x10 + 4).unwrap();
        assert!(matches!(
            listing.row(last).unwrap(),
            Row::Field { ref path, ref value, .. } if path == "[11].flags" && value == "0x4"
        ));

        let program = table(100_000);
        let started = std::time::Instant::now();
        let listing = program.listing().unwrap();
        let heading = listing.row_for_address(0x100000).unwrap();
        let middle = listing
            .row_for_address(0x100000 + 54_321 * 0x10 + 8)
            .unwrap();
        assert!(matches!(
            listing.row(middle).unwrap(),
            Row::Field { ref path, .. } if path == "[54321].handler"
        ));
        assert!(listing.len() > heading + 100_000 * 5);
        assert!(
            started.elapsed() < std::time::Duration::from_secs(1),
            "{:?}",
            started.elapsed()
        );
    }

    #[test]
    fn instruction_runs_preserve_navigation_and_share_the_instruction_list() {
        let mut instructions = Vec::new();
        let mut address = 0x1000;
        for index in 0..20_000 {
            let length = 1 + index % 15;
            instructions.push(Instruction {
                address,
                bytes: vec![0x90; length as usize].as_slice().into(),
                mnemonic: "mov".into(),
                operands: "rax, rbx".into(),
                target: (index % 31 == 0).then_some(0x1000),
                reference_kind: ReferenceKind::Unknown,
                memory_references: Default::default(),
                filler: false,
            });
            address += length;
        }
        let code = Instructions::from(instructions);
        let mut listing = Listing {
            spans: Vec::new(),
            rows: 0,
        };
        let mut expected = Vec::new();
        let mut entries = Vec::new();

        for (index, instruction) in code.iter().enumerate() {
            if index % 7001 == 0 {
                let heading = Row::Function {
                    address: instruction.address,
                    name: format!("function_{index}"),
                };
                entries.push((instruction.address, expected.len() as u64));
                listing.push(Span::Single(heading.clone()));
                expected.push(heading);
            }
            let row_index = expected.len() as u64;
            listing.push_instruction(&code, index);
            expected.push(instruction_row(instruction));

            for byte in instruction.address..instruction.address + instruction.bytes.len() as u64 {
                let wanted = entries
                    .iter()
                    .find(|(entry, _)| *entry == byte)
                    .map_or(row_index, |(_, row)| *row);
                assert_eq!(listing.row_for_address(byte), Some(wanted));
            }
        }
        assert_eq!(listing.len(), expected.len() as u64);

        for (index, expected) in expected.iter().enumerate() {
            assert_eq!(
                format!("{:?}", listing.row(index as u64).unwrap()),
                format!("{expected:?}")
            );
        }
        assert_eq!(listing.row_for_address(address), None);
        assert!(listing.spans.iter().all(|(_, span)| match span {
            Span::Instructions(run) => run.code.as_ptr() == code.as_ptr(),
            _ => true,
        }));
        assert!(listing.spans.len() < 20);
    }

    #[test]
    fn interior_bytes_resolve_to_their_listing_object() {
        let listing = sample().listing().unwrap();
        assert_eq!(
            listing.row_for_address(0x100d),
            listing.row_for_address(0x1009)
        );
        assert_eq!(
            listing.row_for_address(0x2005),
            listing.row_for_address(0x2000)
        );
        assert_ne!(
            listing.row_for_address(0x100e),
            listing.row_for_address(0x1009)
        );
        assert_eq!(listing.row_for_address(0x1800), None);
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
        assert!(program.listing().is_ok());
        assert_eq!(program.byte_at(0x1000), Some(0xaa));
        assert_eq!(program.byte_at(0x1001), Some(0xbb));
        assert_eq!(program.byte_at(0x1002), Some(0));
        assert_eq!(program.byte_at(0x107f), Some(0));
        assert_eq!(program.byte_at(0x1080), None);
        assert_eq!(program.byte_at(u64::MAX), None);
        assert_eq!(program.byte_at(0x2000), Some(b'H'));
        assert_eq!(program.byte_at(0x203f), None);
        program.memory[0].length = 1;
        assert!(program.listing().is_err());
        program.memory[0].start = u64::MAX;
        assert!(program.listing().is_err());
    }

    #[test]
    fn listing_crosses_functions_data_and_unmapped_space() {
        let program = sample();
        let listing = program.listing().unwrap();
        let rows = listing.page(0..listing.len());
        assert!(
            rows.iter()
                .any(|r| matches!(r, Row::Function { name, .. } if name == "helper"))
        );
        assert!(rows.iter().any(|r| matches!(
            r,
            Row::Unmapped {
                start: 0x1080,
                end: 0x2000
            }
        )));
        assert!(rows.iter().any(|r| matches!(
            r,
            Row::Data {
                address: 0x2000,
                ..
            }
        )));
        assert!(program.function_at(0x2000).is_none());
        assert!(listing.row_for_address(0x1800).is_none());
    }

    #[test]
    fn listing_and_snapshots_share_instruction_text_without_aliasing_edits() {
        use std::sync::Arc;
        let program = sample();
        let listing = program.listing().unwrap();
        let mut replacement = program.clone();
        let original = &program.instructions[1];
        assert!(Arc::ptr_eq(
            &original.operands,
            &replacement.instructions[1].operands
        ));
        let row = listing
            .row(listing.row_for_address(original.address).unwrap())
            .unwrap();
        let Row::Instruction {
            mnemonic, operands, ..
        } = row
        else {
            panic!("Expected instruction");
        };
        assert!(Arc::ptr_eq(&mnemonic, &original.mnemonic));
        assert!(Arc::ptr_eq(&operands, &original.operands));
        replacement.instructions[1].operands = "replacement".into();
        assert_eq!(&*operands, &*original.operands);
        assert_ne!(replacement.instructions[1].operands, original.operands);
    }

    #[test]
    fn address_lookup_preserves_headings_interiors_and_region_boundaries() {
        let program = sample();
        let listing = program.listing().unwrap();
        assert!(matches!(
            listing.row(listing.row_for_address(0x1040).unwrap()),
            Some(Row::Function { .. })
        ));
        assert!(matches!(
            listing.row(listing.row_for_address(0x1041).unwrap()),
            Some(Row::Instruction {
                address: 0x1040,
                ..
            })
        ));
        assert!(matches!(
            listing.row(listing.row_for_address(0x2001).unwrap()),
            Some(Row::Data {
                address: 0x2000,
                ..
            })
        ));

        for address in [0, 0xfff, 0x1080, 0x1fff, 0x2040, u64::MAX] {
            assert_eq!(listing.row_for_address(address), None, "{address:x}");
        }

        // Check every byte in the small fixture against the visible row contract.
        let rows = listing.page(0..listing.len());

        for address in 0xfff..0x2041 {
            let expected = rows
                .iter()
                .position(|row| match row {
                    Row::Unmapped { .. } => false,
                    Row::Function { address: entry, .. } => address == *entry,
                    _ => address >= row.address() && address - row.address() < row.byte_len(),
                })
                .map(|index| index as u64);
            assert_eq!(listing.row_for_address(address), expected, "{address:x}");
        }
    }

    #[test]
    fn named_block_splits_preserve_crossing_instructions_and_backing() {
        let mut program = sample();
        let text = program.regions.remove(0);

        for (start, end) in [(0x1000, 0x1002), (0x1002, 0x1003), (0x1003, 0x1080)] {
            program.regions.push(Region {
                name: format!("part_{start:x}"),
                start,
                length: end - start,
                ..text.clone()
            });
        }

        // A single backing allocation need not split merely for display names.
        program.memory.push(MemoryBlock {
            start: 0x1000,
            length: 0x80,
            file_offset: 0,
            source: None,
            bytes: vec![0x90; 0x80].into(),
        });

        // Listing accepts unordered metadata and resolves it in address order.
        let listing = program.listing().unwrap();

        for address in 0x1001..0x1004 {
            let row = listing
                .row(listing.row_for_address(address).unwrap())
                .unwrap();
            assert!(matches!(
                row,
                Row::Instruction {
                    address: 0x1001,
                    length: 3,
                    ..
                }
            ));
        }
        assert_eq!(
            listing
                .page(0..listing.len())
                .iter()
                .filter(|row| matches!(row, Row::Instruction { .. }))
                .count(),
            program.instructions.len()
        );
        let mut overlap = program.clone();
        overlap.instructions[2].address = 0x1002;
        assert!(overlap.listing().is_err());

        // A hole in actual mapped coverage is still invalid for an instruction
        // and for the backing block; names alone were the permissible boundary.
        program.regions.retain(|region| region.start != 0x1002);
        assert!(program.listing().is_err());
        program.memory.clear();
        assert!(program.listing().is_err());
    }

    #[test]
    fn huge_undecoded_region_is_indexed_without_per_row_allocation() {
        let mut program = sample();
        program.instructions.clear();
        program.data.clear();
        program.functions.clear();
        program.regions = vec![Region {
            name: "large".into(),
            start: 0x1000,
            length: 1 << 40,
            readable: true,
            writable: false,
            executable: false,
        }];
        let listing = program.listing().unwrap();

        // The region's heading, the run's heading, then its lines.
        assert_eq!(listing.spans.len(), 3);
        assert_eq!(listing.len(), (1 << 36) + 2);
        let index = listing.row_for_address(0x1000 + (1 << 39)).unwrap();
        assert_eq!(listing.row(index).unwrap().address(), 0x1000 + (1 << 39));

        // A terabyte of zero fill collapses without being read.
        program.memory = vec![MemoryBlock {
            start: 0x1000,
            length: 1 << 40,
            file_offset: 0,
            source: None,
            bytes: vec![1; 16].into(),
        }];
        let mut listing = program.listing().unwrap();
        assert_eq!(listing.len(), 4);
        assert_eq!(listing.row_for_address(0x1000 + (1 << 39)), Some(3));
        assert!(listing.set_padding_expanded(0x1010, true));
        assert_eq!(listing.len(), 2 + (1 << 36));
    }

    #[test]
    fn malformed_ranges_are_rejected() {
        let mut program = sample();
        program.instructions[1].address = 0x1000;
        assert!(program.listing().is_err());
        program.regions[0].start = u64::MAX;
        assert!(program.listing().is_err());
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
        let listing = program.listing().unwrap();
        assert!(
            (0..listing.len())
                .all(|row| listing.row(row).map(|row| row.address()) != Some(unmapped))
        );

        let mut overlapping = sample();
        overlapping.data[0].address = overlapping.instructions[0].address;
        assert_eq!(
            overlapping.check(),
            Err("Analysis objects overlap or cross an unmapped boundary")
        );
    }
}

//
// MARK: Function index
//
/// A program's functions: a list that keeps an index for [`Program::function_at`].
/// Any mutable access drops the index (it is rebuilt on the next lookup), so
/// no edit can leave it stale.
#[derive(Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Functions {
    list: Vec<Function>,
    #[serde(skip)]
    index: std::sync::OnceLock<FunctionIndex>,
}

/// Function extents ordered by start (ties in list order), with a maximum-end
/// tree that skips expired extents even inside a much longer outer function.
struct FunctionIndex {
    /// (start, end, position in the list)
    extents: Vec<(u64, u64, usize)>,

    /// Complete binary tree; leaves start at `reach.len() / 2`.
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
            FunctionIndex { extents, reach }
        })
    }

    /// Returns the function containing `address` with the latest start address.
    ///
    /// Ties at the same start address resolve to the last matching entry in the list.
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

impl Clone for Functions {
    fn clone(&self) -> Self {
        Self {
            list: self.list.clone(),
            index: self.index.clone(),
        }
    }
}

impl Clone for FunctionIndex {
    fn clone(&self) -> Self {
        Self {
            extents: self.extents.clone(),
            reach: self.reach.clone(),
        }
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
        &mut self.list
    }
}

impl From<Vec<Function>> for Functions {
    fn from(list: Vec<Function>) -> Self {
        Self {
            list,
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
        self.list.into_iter()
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
        self.list.iter_mut()
    }
}
