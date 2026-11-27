//! Immutable analysis snapshots. Addresses are virtual addresses in one named space.
use crate::{
    Location,
    data::{DataLayout, DataType, Scalar},
};
use serde::{Deserialize, Serialize};
use std::ops::Range;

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
    pub fn end(&self) -> Option<u64> {
        self.start.checked_add(self.length)
    }
    pub fn contains(&self, address: u64) -> bool {
        address >= self.start && address - self.start < self.length
    }
}
/// Loaded virtual memory: file-backed bytes followed by an implicit zero-filled tail.
/// A missing block means unavailable bytes, not zeroes.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MemoryBlock {
    pub start: u64,
    pub length: u64,
    pub file_offset: u64,
    pub bytes: std::sync::Arc<[u8]>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ReferenceKind {
    #[default]
    Unknown,
    Call,
    Branch,
    ConditionalBranch,
    Read,
    Write,
    /// An address is formed without dereferencing its contents.
    Address,
    /// Defined data stores the address as a pointer value.
    Pointer,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryReference {
    pub address: u64,
    pub kind: ReferenceKind,
    /// Bytes accessed; zero when unknown or when only an address is formed.
    #[serde(default)]
    pub size: u8,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Instruction {
    pub address: u64,
    pub bytes: Vec<u8>,
    // Immutable text is shared by cloned snapshots and their listing rows.
    pub mnemonic: std::sync::Arc<str>,
    pub operands: std::sync::Arc<str>,
    pub target: Option<u64>,
    #[serde(default)]
    pub reference_kind: ReferenceKind,
    #[serde(default)]
    pub memory_references: Vec<MemoryReference>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Function {
    pub name: String,
    pub start: u64,
    pub end: u64,
    pub blocks: Vec<Block>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Block {
    pub start: u64,
    pub end: u64,
    pub edges: Vec<Edge>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Edge {
    pub destination: u64,
    pub label: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DefinedData {
    pub address: u64,
    pub bytes: Vec<u8>,
    pub label: String,
    pub display: String,
    #[serde(default)]
    pub kind: DataType,
}
/// Alternative loader description. Analysis facts in Program belong only to its
/// primary address space; overlays preserve inspectable bytes without rebinding them.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MemoryOverlay {
    pub name: String,
    pub address_space: String,
    pub regions: Vec<Region>,
    pub memory: Vec<MemoryBlock>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Program {
    #[serde(default)]
    pub raw_image: Option<crate::raw_image::RawImage>,
    pub image: String,
    pub name: String,
    pub address_space: String,
    pub architecture: String,
    /// Pointer width and byte order used to interpret data.
    #[serde(default)]
    pub layout: DataLayout,
    pub revision: u64,
    /// Primary ranges whose backing differs from the original loader mapping.
    #[serde(default)]
    pub analysis_exclusions: Vec<Range<u64>>,
    pub regions: Vec<Region>,
    #[serde(default)]
    pub overlays: Vec<MemoryOverlay>,
    #[serde(default)]
    pub memory: Vec<MemoryBlock>,
    #[serde(default)]
    pub evidence: crate::data::DataEvidence,
    pub functions: Vec<Function>,
    pub instructions: Vec<Instruction>,
    pub data: Vec<DefinedData>,
}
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
}
impl Program {
    pub fn source_identity(&self) -> &str {
        self.raw_image
            .as_ref()
            .map_or(&self.image, |raw| &raw.source_identity)
    }
}
impl Row {
    pub fn byte_len(&self) -> u64 {
        match self {
            Self::Instruction { length, .. } | Self::Data { length, .. } => *length,
            Self::Undefined { start, end } => end - start,
            Self::Function { .. } | Self::Unmapped { .. } => 0,
        }
    }
    pub fn address(&self) -> u64 {
        match self {
            Self::Function { address, .. }
            | Self::Instruction { address, .. }
            | Self::Data { address, .. } => *address,
            Self::Undefined { start, .. } | Self::Unmapped { start, .. } => *start,
        }
    }
}
#[derive(Clone, Debug)]
enum Span {
    Single(Row),
    Undefined {
        start: u64,
        length: u64,
    },
    /// Elements are rendered per visible row instead of once per element.
    Array {
        address: u64,
        label: String,
        element: Scalar,
        count: u64,
        layout: DataLayout,
        bytes: std::sync::Arc<[u8]>,
    },
}

/// Sort lightweight references; allocate display rows only when publishing spans.
enum ListingObject<'a> {
    Instruction(&'a Instruction),
    Data(&'a DefinedData),
}
impl ListingObject<'_> {
    fn address(&self) -> u64 {
        match self {
            Self::Instruction(value) => value.address,
            Self::Data(value) => value.address,
        }
    }
    fn length(&self) -> u64 {
        match self {
            Self::Instruction(value) => value.bytes.len() as u64,
            Self::Data(value) => value.bytes.len() as u64,
        }
    }
    fn span(self, layout: DataLayout) -> Span {
        match self {
            Self::Data(DefinedData {
                address,
                bytes,
                label,
                kind: DataType::Array { element, count },
                ..
            }) => Span::Array {
                address: *address,
                label: label.clone(),
                element: *element,
                count: (*count).into(),
                layout,
                bytes: bytes.as_slice().into(),
            },
            object => Span::Single(object.row(layout)),
        }
    }
    fn row(self, layout: DataLayout) -> Row {
        match self {
            Self::Instruction(value) => Row::Instruction {
                address: value.address,
                length: value.bytes.len() as u64,
                mnemonic: value.mnemonic.clone(),
                operands: value.operands.clone(),
                target: value.target,
            },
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
impl Span {
    fn address(&self) -> u64 {
        match self {
            Self::Single(row) => row.address(),
            Self::Undefined { start, .. } => *start,
            Self::Array { address, .. } => *address,
        }
    }
    fn rows(&self) -> u64 {
        match self {
            Self::Single(_) => 1,
            Self::Undefined { length, .. } => length.div_ceil(16),
            Self::Array {
                element,
                count,
                layout,
                ..
            } => count.div_ceil(element.per_row(*layout)),
        }
    }
    fn row(&self, offset: u64) -> Row {
        match self {
            Self::Single(row) => row.clone(),
            Self::Array {
                address,
                label,
                element,
                count,
                layout,
                bytes,
            } => {
                let size = element.size(*layout);
                let first = offset * element.per_row(*layout);
                let shown = element.per_row(*layout).min(count - first);
                let bytes = &bytes[(first * size) as usize..((first + shown) * size) as usize];
                let values: Vec<_> = bytes
                    .chunks_exact(size as usize)
                    .map(|bytes| element.value_text(bytes, *layout))
                    .collect();
                Row::Data {
                    address: address + first * size,
                    length: shown * size,
                    label: if first == 0 {
                        label.clone()
                    } else {
                        format!("[{first}]")
                    },
                    display: format!("{element} {}", values.join(", ")),
                    target: (*element == Scalar::Pointer)
                        .then(|| element.read(bytes, *layout))
                        .flatten(),
                }
            }
            Self::Undefined { start, length } => Row::Undefined {
                start: start + offset * 16,
                end: (start + offset * 16).saturating_add(16).min(start + length),
            },
        }
    }
}
/// Indexes spans instead of allocating one row per byte of a mapped image.
#[derive(Clone, Debug)]
pub struct Listing {
    spans: Vec<(u64, Span)>,
    rows: u64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ListingKind {
    Function,
    Instruction,
    Data,
    Undefined,
    Unmapped,
}
impl Listing {
    /// Semantic runs, without expanding large undecoded spans into individual rows.
    pub fn runs(&self) -> impl Iterator<Item = (u64, u64, ListingKind)> + '_ {
        self.spans.iter().map(|(start, span)| {
            let kind = match span {
                Span::Undefined { .. } => ListingKind::Undefined,
                Span::Array { .. } => ListingKind::Data,
                Span::Single(row) => match row {
                    Row::Function { .. } => ListingKind::Function,
                    Row::Instruction { .. } => ListingKind::Instruction,
                    Row::Data { .. } => ListingKind::Data,
                    Row::Undefined { .. } => ListingKind::Undefined,
                    Row::Unmapped { .. } => ListingKind::Unmapped,
                },
            };
            (*start, span.rows(), kind)
        })
    }

    pub fn len(&self) -> u64 {
        self.rows
    }
    pub fn is_empty(&self) -> bool {
        self.rows == 0
    }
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
    pub fn page(&self, range: Range<u64>) -> Vec<Row> {
        (range.start..range.end.min(self.rows))
            .filter_map(|i| self.row(i))
            .collect()
    }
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
        let (index, span) = self.spans.get(candidate)?;
        match span {
            Span::Undefined { start, length } if address - start < *length => {
                Some(index + (address - start) / 16)
            }
            Span::Array {
                address: start,
                element,
                count,
                layout,
                ..
            } if address - start < count * element.size(*layout) => {
                Some(index + (address - start) / (element.per_row(*layout) * element.size(*layout)))
            }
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
    fn push(&mut self, span: Span) {
        let count = span.rows();
        self.spans.push((self.rows, span));
        self.rows += count;
    }
}
impl Program {
    /// Read a byte from the loaded image, including loader-defined zero fill.
    /// Older analysis snapshots and synthetic fixtures may only retain decoded bytes.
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
        self.instructions
            .iter()
            .find_map(|instruction| {
                address
                    .checked_sub(instruction.address)
                    .and_then(|offset| usize::try_from(offset).ok())
                    .and_then(|offset| instruction.bytes.get(offset))
                    .copied()
            })
            .or_else(|| {
                self.data.iter().find_map(|data| {
                    address
                        .checked_sub(data.address)
                        .and_then(|offset| usize::try_from(offset).ok())
                        .and_then(|offset| data.bytes.get(offset))
                        .copied()
                })
            })
    }

    /// Copy a mapped range, including loader-defined zero fill. `None` when any
    /// byte is unmapped or has no retained backing.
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

    pub fn location(&self, address: u64) -> Location {
        Location {
            image: self.image.clone(),
            address_space: self.address_space.clone(),
            virtual_address: address,
        }
    }
    pub fn function_at(&self, address: u64) -> Option<&Function> {
        self.functions
            .iter()
            .find(|f| f.start <= address && address < f.end)
    }
    /// End of the contiguous mapped run containing an address. Loader/composed
    /// snapshots keep regions sorted; section names do not break byte continuity.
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
    pub fn contains_range(&self, range: &Range<u64>) -> bool {
        !range.is_empty()
            && self
                .mapped_end(range.start, false)
                .is_some_and(|end| range.end <= end)
    }
    pub fn listing(&self) -> Result<Listing, &'static str> {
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
        let covered = |start: u64, end: u64| {
            let Some(index) = regions.partition_point(|r| r.start <= start).checked_sub(1) else {
                return false;
            };
            if !regions[index].contains(start) {
                return false;
            }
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
                return Err("Memory blocks overlap");
            }
            if !covered(block.start, end) {
                return Err("Memory block outside mapped region");
            }
            memory_end = Some(end);
        }
        let mut function_starts = std::collections::BTreeMap::new();
        for function in &self.functions {
            function_starts.entry(function.start).or_insert(function);
        }
        let mut objects = Vec::with_capacity(self.instructions.len() + self.data.len());
        for instruction in &self.instructions {
            if instruction.bytes.is_empty() {
                return Err("Empty instruction");
            }
            objects.push(ListingObject::Instruction(instruction));
        }
        for data in &self.data {
            if data.bytes.is_empty() {
                return Err("Empty data object");
            }
            if let DataType::Array { .. } = data.kind
                && data.kind.unit(self.layout) != Some(data.bytes.len() as u64)
            {
                return Err("Array data does not match its type");
            }
            objects.push(ListingObject::Data(data));
        }
        objects.sort_unstable_by_key(ListingObject::address);
        let mut objects = objects.into_iter().peekable();
        let mut listing = Listing {
            spans: vec![],
            rows: 0,
        };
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
                let length = object.length();
                let next = address
                    .checked_add(length)
                    .ok_or("Object address overflow")?;
                if address < cursor || !covered(address, next) {
                    return Err("Analysis objects overlap or cross an unmapped boundary");
                }
                if address > cursor {
                    listing.push(Span::Undefined {
                        start: cursor,
                        length: address - cursor,
                    });
                }
                if let Some(function) = function_starts.get(&address) {
                    listing.push(Span::Single(Row::Function {
                        address,
                        name: function.name.clone(),
                    }));
                }
                listing.push(object.span(self.layout));
                cursor = next;
                object_end = next;
            }
            if cursor < end {
                listing.push(Span::Undefined {
                    start: cursor,
                    length: end - cursor,
                });
            }
            previous_end = Some(end);
        }
        Ok(listing)
    }
}

/// Deterministic UI fixture, never represented as analysis of a user's binary.
pub fn sample() -> Program {
    let instruction = |address, bytes: &[u8], mnemonic: &str, operands: &str, target| Instruction {
        address,
        bytes: bytes.into(),
        mnemonic: mnemonic.into(),
        operands: operands.into(),
        target,
        memory_references: Vec::new(),
        reference_kind: match address {
            0x1007 => ReferenceKind::ConditionalBranch,
            0x1009 => ReferenceKind::Call,
            _ => ReferenceKind::Unknown,
        },
    };
    Program {
        raw_image: None,
        image: "kirin.sample.v1".into(),
        name: "Sample program".into(),
        address_space: "ram".into(),
        architecture: "x86-64 (fixture)".into(),
        layout: DataLayout::default(),
        revision: 1,
        analysis_exclusions: vec![],
        memory: vec![],
        evidence: Default::default(),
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
                    },
                    Block {
                        start: 0x1009,
                        end: 0x1012,
                        edges: vec![Edge {
                            destination: 0x1012,
                            label: "fallthrough".into(),
                        }],
                    },
                    Block {
                        start: 0x1012,
                        end: 0x1013,
                        edges: vec![],
                    },
                ],
            },
            Function {
                name: "helper".into(),
                start: 0x1040,
                end: 0x1046,
                blocks: vec![Block {
                    start: 0x1040,
                    end: 0x1046,
                    edges: vec![],
                }],
            },
        ],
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
        ],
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
        assert_eq!(listing.spans.len(), 1);
        assert_eq!(listing.len(), 1 << 36);
        let index = listing.row_for_address(0x1000 + (1 << 39)).unwrap();
        assert_eq!(listing.row(index).unwrap().address(), 0x1000 + (1 << 39));
    }
    #[test]
    fn malformed_ranges_are_rejected() {
        let mut program = sample();
        program.instructions[1].address = 0x1000;
        assert!(program.listing().is_err());
        program.regions[0].start = u64::MAX;
        assert!(program.listing().is_err());
    }
}
