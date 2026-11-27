//! Automatic data typing from loader evidence and instruction access widths.
//!
//! Produces replaceable derived data only. User classifications are composed
//! over the result and always win. Executable memory is never typed here, so
//! automatic data can not block a later function decode.
use kirin_domain::{
    data::{DataType, Scalar},
    program::{DefinedData, Program, ReferenceKind},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
};

/// Larger symbol extents stay undefined rather than copying their bytes.
const MAX_SYMBOL_ARRAY: u64 = 1 << 20;
/// Absolute accesses below this are field offsets from a null pointer, not
/// objects, even when a PIE image maps its headers at zero.
const NULL_PAGE: u64 = 0x1000;

pub fn infer(program: &mut Program) {
    let mut inference = Inference::new(program);
    inference.symbols();
    inference.pointers();
    inference.strings();
    inference.accesses();
    let mut data = inference.items;
    data.sort_by_key(|item| item.address);
    program.data = data;
}

struct Inference<'a> {
    program: &'a Program,
    pointer: u64,
    /// Widest direct access recorded at each address.
    widths: BTreeMap<u64, u64>,
    /// Addresses instructions name directly; each starts its own object.
    referenced: BTreeSet<u64>,
    /// Symbol starts and ends; inferred objects never cross them.
    boundaries: BTreeSet<u64>,
    names: BTreeMap<u64, &'a str>,
    occupied: BTreeMap<u64, u64>,
    items: Vec<DefinedData>,
}

impl<'a> Inference<'a> {
    fn new(program: &'a Program) -> Self {
        let mut widths = BTreeMap::new();
        let mut referenced = BTreeSet::new();
        for reference in program
            .instructions
            .iter()
            .flat_map(|instruction| &instruction.memory_references)
        {
            referenced.insert(reference.address);
            if reference.address >= NULL_PAGE
                && matches!(reference.kind, ReferenceKind::Read | ReferenceKind::Write)
                && matches!(reference.size, 1 | 2 | 4 | 8)
            {
                let width = widths.entry(reference.address).or_insert(0);
                *width = u64::max(*width, reference.size.into());
            }
        }
        let mut boundaries = BTreeSet::new();
        let mut names = BTreeMap::new();
        for symbol in &program.evidence.symbols {
            boundaries.insert(symbol.address);
            if let Some(end) = symbol.address.checked_add(symbol.size) {
                boundaries.insert(end);
            }
            names.insert(symbol.address, symbol.name.as_str());
        }
        Self {
            program,
            pointer: Scalar::Pointer.size(program.layout),
            widths,
            referenced,
            boundaries,
            names,
            occupied: BTreeMap::new(),
            items: Vec::new(),
        }
    }

    /// Mapped, contiguous, non-executable, unclaimed and clear of instructions.
    fn free(&self, range: &Range<u64>) -> bool {
        if range.is_empty() {
            return false;
        }
        if self
            .occupied
            .range(..range.end)
            .next_back()
            .is_some_and(|(_, end)| *end > range.start)
        {
            return false;
        }
        let regions = &self.program.regions;
        let Some(mut index) = regions
            .partition_point(|r| r.start <= range.start)
            .checked_sub(1)
        else {
            return false;
        };
        let mut cursor = range.start;
        while cursor < range.end {
            let Some(region) = regions.get(index) else {
                return false;
            };
            if !region.contains(cursor) || region.executable {
                return false;
            }
            cursor = region.end().unwrap_or(u64::MAX);
            index += 1;
        }
        let instructions = &self.program.instructions;
        let next = instructions.partition_point(|i| i.address < range.end);
        !instructions[..next]
            .last()
            .is_some_and(|i| i.address + i.bytes.len() as u64 > range.start)
    }

    fn place(&mut self, range: Range<u64>, kind: DataType) -> bool {
        if kind
            .unit(self.program.layout)
            .is_some_and(|unit| unit != range.end - range.start)
            || !self.free(&range)
        {
            return false;
        }
        let Some(bytes) = self.program.read(range.clone()) else {
            return false;
        };
        let address = range.start;
        self.occupied.insert(address, range.end);
        self.items.push(DefinedData {
            address,
            label: self
                .names
                .get(&address)
                .map_or_else(|| kind.label(address), |name| (*name).to_owned()),
            display: kind.display(&bytes, self.program.layout),
            bytes,
            kind,
        });
        true
    }

    fn is_pointer(&self, address: u64) -> bool {
        self.program
            .evidence
            .pointers
            .binary_search(&address)
            .is_ok()
    }

    /// A pointer-sized word is a pointer when relocated, or when it holds a
    /// nonzero mapped address in an image without relocation metadata.
    fn scalar(&self, address: u64, width: u64) -> Scalar {
        if width != self.pointer {
            return Scalar::Unsigned(width as u8);
        }
        if self.is_pointer(address) {
            return Scalar::Pointer;
        }
        let relocated = !self.program.evidence.pointers.is_empty();
        let value = address
            .checked_add(width)
            .and_then(|end| self.program.read(address..end))
            .and_then(|bytes| Scalar::Pointer.read(&bytes, self.program.layout));
        match value {
            Some(value)
                if !relocated
                    && value >= NULL_PAGE
                    && self.program.regions.iter().any(|r| r.contains(value)) =>
            {
                Scalar::Pointer
            }
            _ => Scalar::Unsigned(width as u8),
        }
    }

    /// Every word is relocated or null, as in a NULL-terminated `char *[]`.
    fn pointer_table(&self, extent: &Range<u64>, pointers: &[u64]) -> bool {
        if pointers.len() as u64 == (extent.end - extent.start) / self.pointer {
            return true;
        }
        let Some(bytes) = self.program.read(extent.clone()) else {
            return false;
        };
        bytes
            .chunks_exact(self.pointer as usize)
            .enumerate()
            .all(|(index, word)| {
                pointers
                    .binary_search(&(extent.start + index as u64 * self.pointer))
                    .is_ok()
                    || word.iter().all(|byte| *byte == 0)
            })
    }

    fn pointers_in(&self, range: &Range<u64>) -> &'a [u64] {
        let pointers = &self.program.evidence.pointers;
        &pointers[pointers.partition_point(|p| *p < range.start)
            ..pointers.partition_point(|p| *p < range.end)]
    }

    /// Symbols give an object's name and extent; inner evidence gives its type.
    fn symbols(&mut self) {
        for symbol in &self.program.evidence.symbols {
            let Some(end) = symbol.address.checked_add(symbol.size) else {
                continue;
            };
            let extent = symbol.address..end;
            let size = symbol.size;
            if size == 0 || !self.free(&extent) {
                continue;
            }
            let pointers = self.pointers_in(&extent);
            let start = symbol.address;
            let string = self
                .program
                .evidence
                .strings
                .binary_search_by_key(&start, |s| s.address)
                .ok()
                .map(|index| self.program.evidence.strings[index])
                .filter(|s| s.length <= size);
            let inner_widths: Vec<_> = self.widths.range(extent.clone()).collect();
            let kind = if !pointers.is_empty()
                && start % self.pointer == 0
                && size % self.pointer == 0
                && inner_widths
                    .iter()
                    .all(|(_, width)| **width == self.pointer)
                && self.pointer_table(&extent, pointers)
            {
                Some(array(Scalar::Pointer, size / self.pointer))
            } else if let Some(string) = string
                && pointers.is_empty()
            {
                Some(DataType::String(string.encoding))
            } else if matches!(size, 1 | 2 | 4 | 8) && pointers.is_empty() {
                Some(DataType::Scalar(self.scalar(start, size)))
            } else if pointers.is_empty()
                && let Some(&(&first, &width)) = inner_widths.first()
                && first == start
                && size % width == 0
                && inner_widths
                    .iter()
                    .all(|(address, w)| **w == width && (**address - start) % width == 0)
            {
                Some(array(Scalar::Unsigned(width as u8), size / width))
            } else if pointers.is_empty() && inner_widths.is_empty() && size <= MAX_SYMBOL_ARRAY {
                Some(array(Scalar::Unsigned(1), size))
            } else {
                None
            };
            match kind {
                Some(kind) => {
                    self.place(extent, kind);
                }
                // A structure: its fields are typed by the passes below. Keep
                // the symbol's name on an untyped prefix when no field starts it.
                None => {
                    let first = pointers
                        .first()
                        .copied()
                        .into_iter()
                        .chain(inner_widths.first().map(|(address, _)| **address))
                        .min()
                        .unwrap_or(end);
                    if first > start {
                        self.place(start..first, array(Scalar::Unsigned(1), first - start));
                    }
                }
            }
        }
    }

    /// Relocated words. Contiguous runs form one pointer table unless code
    /// names an interior element or a symbol boundary separates them.
    fn pointers(&mut self) {
        let pointer = self.pointer;
        let words: Vec<u64> = self
            .program
            .evidence
            .pointers
            .iter()
            .copied()
            .filter(|word| {
                word.checked_add(pointer)
                    .is_some_and(|end| self.free(&(*word..end)))
            })
            .collect();
        let mut index = 0;
        while index < words.len() {
            let start = words[index];
            let mut count = 1;
            while let Some(next) = words.get(index + count) {
                let expected = start + count as u64 * pointer;
                if *next != expected
                    || self.referenced.contains(next)
                    || self.boundaries.contains(next)
                {
                    break;
                }
                count += 1;
            }
            // Each word was checked to end without overflow, so the run does too.
            self.place(
                start..start + count as u64 * pointer,
                array(Scalar::Pointer, count as u64),
            );
            index += count;
        }
    }

    fn strings(&mut self) {
        for string in &self.program.evidence.strings {
            if let Some(end) = string.address.checked_add(string.length) {
                self.place(string.address..end, DataType::String(string.encoding));
            }
        }
    }

    fn accesses(&mut self) {
        let widths: Vec<_> = self.widths.iter().map(|(a, w)| (*a, *w)).collect();
        for (address, width) in widths {
            if address % width == 0
                && let Some(end) = address.checked_add(width)
            {
                let kind = DataType::Scalar(self.scalar(address, width));
                self.place(address..end, kind);
            }
        }
    }
}

fn array(element: Scalar, count: u64) -> DataType {
    match u32::try_from(count) {
        Ok(1) | Err(_) => DataType::Scalar(element),
        Ok(count) => DataType::Array { element, count },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kirin_domain::{
        data::{DataSymbol, Encoding, StringEvidence},
        program::{MemoryBlock, MemoryReference},
    };
    fn fixture() -> Program {
        let mut program = kirin_domain::program::sample();
        program.regions[1].length = 0x80;
        let mut bytes = vec![0u8; 0x80];
        let mut put = |at: usize, value: &[u8]| bytes[at..at + value.len()].copy_from_slice(value);
        for slot in [0x00, 0x08, 0x10, 0x28, 0x30, 0x38, 0x40] {
            put(slot, &0x1009u64.to_le_bytes());
        }
        put(0x18, &7u32.to_le_bytes());
        put(0x48, b"hello\0");
        put(0x58, &0x1000u64.to_le_bytes());
        put(0x60, &0x2048u64.to_le_bytes());
        program.memory = vec![
            MemoryBlock {
                start: 0x1000,
                length: 0x80,
                file_offset: 0,
                bytes: vec![0x90; 0x80].into(),
            },
            MemoryBlock {
                start: 0x2000,
                length: 0x80,
                file_offset: 0x80,
                bytes: bytes.into(),
            },
        ];
        let symbol = |address, size, name: &str| DataSymbol {
            address,
            size,
            name: name.into(),
        };
        program.evidence.symbols = vec![
            symbol(0x2000, 0x18, "table"),
            symbol(0x2018, 4, "counter"),
            symbol(0x2020, 0x10, "config"),
            symbol(0x2060, 0x10, "names"),
        ];
        program.evidence.pointers = vec![
            0x2000, 0x2008, 0x2010, 0x2028, 0x2030, 0x2038, 0x2040, 0x2060,
        ];
        program.evidence.strings = vec![StringEvidence {
            address: 0x2048,
            length: 6,
            encoding: Encoding::Ascii,
        }];
        let access = |address, kind, size| MemoryReference {
            address,
            kind,
            size,
        };
        program.instructions[0].memory_references = vec![
            access(0x2024, ReferenceKind::Read, 4),
            access(0x2040, ReferenceKind::Address, 0),
            access(0x2050, ReferenceKind::Write, 2),
            access(0x2058, ReferenceKind::Read, 8),
            access(0x1040, ReferenceKind::Read, 4),
            access(u64::MAX - 3, ReferenceKind::Read, 8),
            access(u64::MAX - 7, ReferenceKind::Read, 8),
            access(0x8, ReferenceKind::Write, 8),
        ];
        program
    }
    fn summary(program: &Program) -> Vec<(u64, String, String)> {
        program
            .data
            .iter()
            .map(|d| (d.address, d.label.clone(), d.kind.to_string()))
            .collect()
    }
    #[test]
    fn symbols_relocations_strings_and_access_widths_type_data() {
        let mut program = fixture();
        infer(&mut program);
        let expected = [
            (0x2000, "table", "ptr[3]"),
            (0x2018, "counter", "u32"),
            (0x2020, "config", "u8[4]"),
            (0x2024, "dat_2024", "u32"),
            (0x2028, "dat_2028", "ptr"),
            (0x2030, "dat_2030", "ptr[2]"),
            (0x2040, "dat_2040", "ptr"),
            (0x2048, "str_2048", "string"),
            (0x2050, "dat_2050", "u16"),
            (0x2058, "dat_2058", "u64"),
            (0x2060, "names", "ptr[2]"),
        ]
        .map(|(a, l, k)| (a, l.to_owned(), k.to_owned()));
        assert_eq!(summary(&program), expected);
        assert_eq!(program.data[1].display, "u32 0x7");
        program.listing().unwrap();
        // Rebuilding is idempotent and replaces the previous derived items.
        let before = summary(&program);
        infer(&mut program);
        assert_eq!(summary(&program), before);
        let index = crate::references::Index::new(&program);
        assert_eq!(index.incoming(0x1009).len(), 7);
        assert_eq!(index.incoming(0x2048).len(), 1);
    }
    #[test]
    fn images_without_relocations_infer_pointers_from_mapped_values() {
        let mut program = fixture();
        program.evidence.pointers.clear();
        program.evidence.symbols.clear();
        infer(&mut program);
        let at = |address| {
            program
                .data
                .iter()
                .find(|d| d.address == address)
                .map(|d| d.kind.to_string())
        };
        assert_eq!(at(0x2058).as_deref(), Some("ptr"));
        assert_eq!(at(0x2024).as_deref(), Some("u32"));
        // Unreferenced words without relocation evidence remain undefined.
        assert_eq!(at(0x2000), None);
    }
    #[test]
    fn executable_memory_and_decoded_instructions_are_never_typed() {
        let mut program = fixture();
        program.regions[1].executable = true;
        infer(&mut program);
        assert!(program.data.is_empty());
    }
}
