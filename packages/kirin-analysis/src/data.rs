//! Inference of data types from loader evidence and instruction access widths.
//!
//! The result is derived data that is rebuilt on every inference. User classifications are layered
//! over it and always take precedence.
//!
//! Data may be typed in executable memory, because raw images map everything as executable.
//! Inference never places data over decoded instructions, known function extents, or control-flow
//! targets. Each inference rebuilds all automatic data from scratch, so code that background
//! decoding adds is taken into account at the next inference.

use kirin_core::{
    data::{DataType, Encoding, Scalar, StringEvidence},
    program::{DefinedData, Program, ReferenceKind},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
};

//
// MARK: Inference
//

/// Largest symbol extent in bytes that is typed as a byte array when there is no evidence inside
/// it.
const MAX_SYMBOL_ARRAY: u64 = 1 << 20;

/// Address below which absolute accesses are field offsets from a null pointer.
///
/// Such accesses are never objects, even when the headers of a PIE image are mapped at zero.
const NULL_PAGE: u64 = 0x1000;

/// Minimum length in characters of a referenced string.
///
/// Shorter text that code refers to is more often a small integer.
const MIN_REFERENCED_STRING: u64 = 4;

/// Largest number of bytes read from a candidate address while looking for the end of its text.
const TEXT_WINDOW: u64 = 64 * 127;

/// Largest number of words that `scanned_pointers` examines in one inference.
///
/// The limit keeps the scan cheap on large images.
const MAX_SCANNED_WORDS: u64 = 1 << 20;

/// Replaces `program.data` with data items inferred from loader evidence and accesses.
///
/// Each pass types only the bytes that earlier passes left free. The passes run in this order:
///
/// - symbols
/// - peripheral registers
/// - import slots
/// - relocated pointers
/// - string evidence
/// - referenced strings
/// - access widths
/// - scanned pointers in raw images
pub fn infer(program: &mut Program) {
    let mut inference = Inference::new(program);
    inference.symbols();
    inference.registers();
    inference.import_slots();
    inference.pointers();
    inference.strings();
    inference.referenced_strings();
    inference.accesses();
    inference.scanned_pointers();
    let mut data = inference.items;
    data.sort_by_key(|item| item.address);
    program.data = data.into();
}

/// State of one `infer` run.
///
/// `Inference::new` collects the evidence up front, and each pass then places its items.
struct Inference<'a> {
    program: &'a Program,
    pointer: u64,

    /// Widest direct access recorded at each address.
    widths: BTreeMap<u64, u64>,

    /// Addresses that instructions reference directly. Runs of pointers stop before them.
    referenced: BTreeSet<u64>,

    /// Starts and ends of symbols, peripheral registers, and import slots. Runs of pointers and
    /// accesses stop at them.
    boundaries: BTreeSet<u64>,

    /// Branch targets, call targets, and function entry points. Data is never placed over them.
    code: BTreeSet<u64>,

    /// Known function extents keyed by start. Overlapping extents are merged.
    functions: BTreeMap<u64, u64>,

    /// Addresses that instructions read or form as an address.
    string_candidates: BTreeSet<u64>,

    /// Labels for placed items. They come from symbols, peripheral registers, and import slots.
    names: BTreeMap<u64, std::borrow::Cow<'a, str>>,

    /// Ranges of the placed items keyed by start.
    occupied: BTreeMap<u64, u64>,
    items: Vec<DefinedData>,
}

impl<'a> Inference<'a> {
    fn new(program: &'a Program) -> Self {
        let mut widths = BTreeMap::new();
        let mut referenced = BTreeSet::new();
        let mut code = BTreeSet::new();
        let mut string_candidates = BTreeSet::new();
        let flow = |kind| {
            matches!(
                kind,
                ReferenceKind::Call | ReferenceKind::Branch | ReferenceKind::ConditionalBranch
            )
        };

        for instruction in &program.instructions {
            if let Some(target) = instruction.target
                && flow(instruction.reference_kind)
            {
                code.insert(target);
            }
        }

        for reference in program
            .instructions
            .iter()
            .flat_map(|instruction| &instruction.memory_references)
        {
            referenced.insert(reference.address);
            if flow(reference.kind) {
                code.insert(reference.address);
            }
            if reference.address >= NULL_PAGE
                && matches!(reference.kind, ReferenceKind::Read | ReferenceKind::Address)
            {
                string_candidates.insert(reference.address);
            }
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
            names.insert(symbol.address, symbol.name.as_str().into());
        }

        // Peripheral registers are placed like data symbols. A loader symbol at the same
        // address keeps its name, because symbols are inserted first.
        for register in program.peripheral_registers.iter() {
            boundaries.insert(register.address);
            if let Some(end) = register.address.checked_add(register.size) {
                boundaries.insert(end);
            }
            names
                .entry(register.address)
                .or_insert_with(|| register.name.as_str().into());
        }

        // Each import slot is a separate pointer. Unless a loader symbol is at the slot, the slot
        // is labeled `__imp_` followed by the import's display name (`__imp_getenv`).
        // The display name is the engine's demangled spelling when it has one, so a C++ import
        // gets the label `__imp_std::terminate`.
        let pointer_bytes = Scalar::Pointer.size(program.layout);

        for import in &program.linkage.imports {
            let Some(slot) = import.slot else {
                continue;
            };
            boundaries.insert(slot);
            if let Some(end) = slot.checked_add(pointer_bytes) {
                boundaries.insert(end);
            }
            names
                .entry(slot)
                .or_insert_with(|| format!("__imp_{}", import.display()).into());
        }

        let mut functions = BTreeMap::<u64, u64>::new();

        for function in &program.functions {
            code.insert(function.start);
            let end = function.end.max(function.start.saturating_add(1));

            match functions.range_mut(..=function.start).next_back() {
                Some((_, last)) if *last >= function.start => *last = (*last).max(end),
                _ => {
                    functions.insert(function.start, end);
                }
            }
        }

        Self {
            program,
            pointer: Scalar::Pointer.size(program.layout),
            widths,
            referenced,
            boundaries,
            code,
            functions,
            string_candidates,
            names,
            occupied: BTreeMap::new(),
            items: Vec::new(),
        }
    }

    //
    // MARK: Placement
    //

    /// Returns `true` if data may be placed over `range`.
    ///
    /// The range must meet all of these conditions:
    ///
    /// - It is not empty.
    /// - It is mapped without gaps.
    /// - No placed item has claimed it.
    /// - It is outside the analysis exclusions.
    /// - It contains no instructions, known functions, or control-flow targets.
    fn free(&self, range: &Range<u64>) -> bool {
        if range.is_empty() {
            return false;
        }

        let overlaps = |intervals: &BTreeMap<u64, u64>| {
            intervals
                .range(..range.end)
                .next_back()
                .is_some_and(|(_, end)| *end > range.start)
        };
        if overlaps(&self.occupied)
            || overlaps(&self.functions)
            || self.code.range(range.clone()).next().is_some()
            || self
                .program
                .analysis_exclusions
                .iter()
                .any(|r| r.start < range.end && range.start < r.end)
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
            if !region.contains(cursor) {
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

    /// Places an item of `kind` over `range`.
    ///
    /// Returns `true` if the item was placed. Placement fails when the range is not free, or
    /// when `kind` has a fixed size that differs from the length of `range`.
    fn place(&mut self, range: Range<u64>, kind: DataType) -> bool {
        if kind
            .unit(self.program.layout, &self.program.types)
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
                .map_or_else(|| kind.label(address), |name| name.to_string()),
            display: kind.display(&bytes, self.program.layout, &self.program.types),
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

    /// Returns the scalar type of a `width`-byte access at `address`.
    ///
    /// A pointer-sized access is typed as a pointer in either of these cases:
    ///
    /// - The loader relocated the word.
    /// - The relocations do not list every pointer, and the word contains a mapped address above
    ///   the null page.
    fn scalar(&self, address: u64, width: u64) -> Scalar {
        if width == self.pointer
            && (self.is_pointer(address)
                || (!self.program.evidence.relocated && self.holds_address(address)))
        {
            Scalar::Pointer
        } else {
            Scalar::Unsigned(width as u8)
        }
    }

    // Returns `true` if the pointer-sized word at `address` contains a mapped address above
    // the null page.
    fn holds_address(&self, address: u64) -> bool {
        address
            .checked_add(self.pointer)
            .and_then(|end| self.program.bytes(address..end))
            .and_then(|bytes| Scalar::Pointer.read(&bytes, self.program.layout))
            .is_some_and(|value| {
                value >= NULL_PAGE && self.program.regions.iter().any(|r| r.contains(value))
            })
    }

    /// Returns `true` if every pointer-sized word in `extent` is a pointer in `pointers` or zero.
    ///
    /// A NULL-terminated `char *[]` is such a table.
    fn pointer_table(&self, extent: &Range<u64>, pointers: &[u64]) -> bool {
        if pointers.len() as u64 == (extent.end - extent.start) / self.pointer {
            return true;
        }
        let Some(bytes) = self.program.bytes(extent.clone()) else {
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

    // Returns the pointer words in `range` in address order.
    //
    // Where relocations do not list every pointer, an aligned word that contains a mapped
    // address counts as a pointer too.
    fn pointers_in(&self, range: &Range<u64>) -> std::borrow::Cow<'a, [u64]> {
        let pointers = &self.program.evidence.pointers;
        let relocated = &pointers[pointers.partition_point(|p| *p < range.start)
            ..pointers.partition_point(|p| *p < range.end)];
        if self.program.evidence.relocated {
            return relocated.into();
        }
        let first = range.start.next_multiple_of(self.pointer);
        let mut words: Vec<u64> = (first..range.end.saturating_sub(self.pointer - 1))
            .step_by(self.pointer as usize)
            .filter(|&address| self.holds_address(address))
            .chain(relocated.iter().copied())
            .collect();
        words.sort_unstable();
        words.dedup();
        words.into()
    }

    //
    // MARK: Passes
    //

    /// Places a pointer at the slot of each import.
    ///
    /// PE import tables are not relocated, so the relocation list does not contain these slots.
    fn import_slots(&mut self) {
        for import in &self.program.linkage.imports {
            if let Some(slot) = import.slot
                && let Some(end) = slot.checked_add(self.pointer)
            {
                self.place(slot..end, DataType::Scalar(Scalar::Pointer));
            }
        }
    }

    // Types each mapped peripheral register as an unsigned value of its width. A register
    // outside mapped memory has no bytes, so it gets no data item.
    fn registers(&mut self) {
        for register in self.program.peripheral_registers.iter() {
            if let Ok(width @ (1 | 2 | 4 | 8)) = u8::try_from(register.size)
                && let Some(end) = register.address.checked_add(register.size)
            {
                self.place(
                    register.address..end,
                    DataType::Scalar(Scalar::Unsigned(width)),
                );
            }
        }
    }

    /// Places an item for each data symbol.
    ///
    /// The name and extent come from the symbol. The type is inferred from the evidence inside the
    /// extent (relocations, strings, and access widths).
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
                && self.pointer_table(&extent, &pointers)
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

                // The symbol is treated as a structure. Later passes type its fields.
                // If no field starts at the symbol, the untyped prefix is labeled with the
                // symbol's name.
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

    /// Places relocated words as pointers.
    ///
    /// A contiguous run of relocated words becomes a single pointer table. A run ends before an
    /// address that an instruction references directly, and before a symbol boundary.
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

    /// Places printable, terminated text that code references.
    ///
    /// Candidates are the addresses that instructions read or form. They also include the
    /// targets of pointer-width words that instructions access (such as literal pools) or that
    /// the loader relocates.
    ///
    /// The engine's string inventory needs object metadata. For images without it, this pass
    /// finds the referenced text.
    fn referenced_strings(&mut self) {
        let mut candidates = self.string_candidates.clone();
        let dereference = |address: u64| {
            address
                .checked_add(self.pointer)
                .and_then(|end| self.program.bytes(address..end))
                .and_then(|bytes| Scalar::Pointer.read(&bytes, self.program.layout))
                .filter(|value| *value >= NULL_PAGE)
        };
        let words = self
            .widths
            .iter()
            .filter(|(_, width)| **width == self.pointer)
            .map(|(address, _)| *address)
            .chain(self.program.evidence.pointers.iter().copied());
        candidates.extend(words.filter_map(dereference));
        let mut run = None;

        for address in candidates {
            if let Some((encoding, length)) = self.text_at(address, &mut run) {
                self.place(address..address + length, DataType::String(encoding));
            }
        }
    }

    /// Returns the encoding and length of the string at `address`. The length includes the
    /// terminator.
    ///
    /// Returns `None` if no string starts at `address`.
    ///
    /// The window is read once. The scan for each encoding stops at the first byte that ends
    /// the text. A short string therefore costs only its length.
    ///
    /// `run` is the printable ASCII run that the previous call read, and this call updates it. For
    /// addresses inside one long run (e.g. unterminated Go string data), the scan reuses
    /// the run instead of scanning to the end of the window for each address.
    fn text_at(&self, address: u64, run: &mut Option<AsciiRun>) -> Option<(Encoding, u64)> {
        let available = self
            .program
            .mapped_end(address, false)?
            .saturating_sub(address);
        let end = address.checked_add(available.min(TEXT_WINDOW))?;
        let bytes = self.program.bytes(address..end)?;
        let big_endian = self.program.layout.big_endian;
        [
            ascii_text_from(&bytes, address, run),
            wide_text(&bytes, Encoding::Utf16, big_endian),
            wide_text(&bytes, Encoding::Utf32, big_endian),
        ]
        .into_iter()
        .find_map(Option::flatten)
    }

    /// Places pointers found by scanning the free memory of a raw image.
    ///
    /// The scan runs only for raw images whose evidence lists no pointers. A raw image has no
    /// relocations, so its metadata does not show which words are addresses. The scan therefore
    /// finds tables that no direct access reaches (e.g. dispatch tables and vtables).
    ///
    /// - An aligned pointer-sized word in unclaimed bytes that contains a mapped address is typed
    ///   as a pointer.
    /// - Printable text at the target of such a pointer is typed as a string.
    /// - A target inside code must be an instruction start. The Thumb bit may be set in ARM code
    ///   pointers.
    fn scanned_pointers(&mut self) {
        if self.program.raw_image.is_none() || !self.program.evidence.pointers.is_empty() {
            return;
        }

        let arm = self.program.arm32();
        let instructions = &self.program.instructions;
        let plausible = |value: u64| {
            if value < NULL_PAGE || !self.program.regions.iter().any(|r| r.contains(value)) {
                return false;
            }
            let inside = |target: u64| {
                let next = instructions.partition_point(|i| i.address <= target);
                instructions[..next].last().is_some_and(|i| {
                    i.address < target && target < i.address + i.bytes.len() as u64
                })
            };
            !inside(value) || (arm && value & 1 == 1 && !inside(value & !1))
        };
        let mut budget = MAX_SCANNED_WORDS;
        let mut targets = Vec::new();
        let mut run = None;
        let regions: Vec<_> = self
            .program
            .regions
            .iter()
            .filter(|r| r.readable)
            .map(|r| r.start..r.end().unwrap_or(u64::MAX))
            .collect();

        for region in regions {
            let mut address = region.start.next_multiple_of(self.pointer);

            while budget > 0 && address.saturating_add(self.pointer) <= region.end {
                budget -= 1;
                let range = address..address + self.pointer;
                address += self.pointer;
                if !self.free(&range) {
                    continue;
                }
                let Some(value) = self
                    .program
                    .read(range.clone())
                    .and_then(|bytes| Scalar::Pointer.read(&bytes, self.program.layout))
                else {
                    continue;
                };
                if plausible(value) && self.place(range, DataType::Scalar(Scalar::Pointer)) {
                    targets.push(value);
                }
            }
        }

        for target in targets {
            if let Some((encoding, length)) = self.text_at(target, &mut run) {
                self.place(target..target + length, DataType::String(encoding));
            }
        }
    }

    /// Places a scalar at each aligned address that instructions access directly.
    ///
    /// A pointer to an instruction start begins a table when the words after it also point to
    /// instruction starts. An absolute jump table for a switch has this form. Where relocations
    /// list every pointer, the `pointers` pass has already placed such runs.
    fn accesses(&mut self) {
        let widths: Vec<_> = self.widths.iter().map(|(a, w)| (*a, *w)).collect();

        for (address, width) in widths {
            if address % width != 0 {
                continue;
            }
            let Some(end) = address.checked_add(width) else {
                continue;
            };
            let scalar = self.scalar(address, width);
            if scalar != Scalar::Pointer || !self.holds_code(address) {
                self.place(address..end, DataType::Scalar(scalar));
                continue;
            }
            let mut end = end;
            while end
                .checked_add(width)
                .is_some_and(|next| self.free(&(end..next)))
                && !self.referenced.contains(&end)
                && !self.boundaries.contains(&end)
                && self.holds_code(end)
            {
                end += width;
            }
            let count = (end - address) / width;
            let kind = if count == 1 {
                DataType::Scalar(Scalar::Pointer)
            } else {
                array(Scalar::Pointer, count)
            };
            self.place(address..end, kind);
        }
    }

    // Returns `true` if the pointer-sized word at `address` contains the address of a decoded
    // instruction. The Thumb bit may be set in ARM code pointers.
    fn holds_code(&self, address: u64) -> bool {
        let Some(value) = address
            .checked_add(self.pointer)
            .and_then(|end| self.program.bytes(address..end))
            .and_then(|bytes| Scalar::Pointer.read(&bytes, self.program.layout))
        else {
            return false;
        };
        let value = if self.program.arm32() {
            value & !1
        } else {
            value
        };
        self.program
            .instructions
            .binary_search_by_key(&value, |i| i.address)
            .is_ok()
    }
}

//
// MARK: Text scanning
//
/// Result of scanning a window for text.
///
/// - `Some(Some(..))` contains the encoding and length of a string.
/// - `Some(None)` means the prefix is known not to be text.
/// - `None` means the window ended before the scan could decide.
type Scan = Option<Option<(Encoding, u64)>>;

fn printable(unit: u32) -> bool {
    matches!(unit, 0x20..=0x7e | 0x09 | 0x0a | 0x0d)
}

/// Length of the printable text at the start of a byte slice. `text_run` measures it.
struct Run {
    /// Bytes in the run.
    length: usize,

    /// Characters in the run.
    chars: usize,

    /// If true, some character in the run takes more than one byte.
    multibyte: bool,

    /// If true, the run reached the end of `bytes`, either inside a character or after one.
    open: bool,
}

impl Run {
    fn encoding(&self) -> Encoding {
        if self.multibyte {
            Encoding::Utf8
        } else {
            Encoding::Ascii
        }
    }
}

fn text_run(bytes: &[u8]) -> Run {
    let mut run = Run {
        length: 0,
        chars: 0,
        multibyte: false,
        open: false,
    };

    while let Some(lead) = bytes.get(run.length) {
        let width = match lead {
            0x00..=0x7f => 1,
            0xc2..=0xdf => 2,
            0xe0..=0xef => 3,
            0xf0..=0xf4 => 4,
            _ => break,
        };
        let Some(sequence) = bytes.get(run.length..run.length + width) else {
            run.open = true;
            return run;
        };
        let Some(ch) = std::str::from_utf8(sequence)
            .ok()
            .and_then(|text| text.chars().next())
        else {
            break;
        };

        // Printable ASCII and whitespace, or any non-ASCII character that is not a control.
        if !(printable(ch as u32) || (!ch.is_ascii() && !ch.is_control())) {
            break;
        }
        run.length += width;
        run.chars += 1;
        run.multibyte |= width > 1;
    }

    run.open |= run.length == bytes.len();

    run
}

/// Run of printable ASCII from `start` to `stop`.
///
/// If `ended` is true, the byte at `stop` is not printable ASCII. Otherwise the window ended before
/// that byte was read. The text at every address inside the run ends at the same byte, because the
/// ASCII check examines one byte at a time.
#[derive(Clone, Copy)]
struct AsciiRun {
    start: u64,
    stop: u64,
    ended: bool,
}

/// Returns the same result as `ascii_text` for the window `bytes` at `address`.
///
/// When `address` lies inside `run`, the scan uses the run instead of scanning from `address`
/// again. The window of a later address in a run ends no earlier than the run does, because both
/// windows end at the window size or at the same end of mapped memory.
fn ascii_text_from(bytes: &[u8], address: u64, run: &mut Option<AsciiRun>) -> Scan {
    let ascii = |byte: u8| byte < 0x80 && printable(byte.into());
    let known = run.filter(|run| run.start <= address && address < run.stop);

    let (start, stop, ended) = match known {
        Some(run) if run.ended => (run.start, run.stop, true),
        _ => {
            let (start, from) = known.map_or((address, 0), |run| {
                (run.start, (run.stop - address) as usize)
            });

            match bytes[from.min(bytes.len())..]
                .iter()
                .position(|b| !ascii(*b))
            {
                Some(offset) => (start, address + (from + offset) as u64, true),
                None => (start, address + bytes.len() as u64, false),
            }
        }
    };

    *run = Some(AsciiRun { start, stop, ended });
    let length = (stop - address) as usize;

    match bytes.get(length) {
        // The run reaches the end of the window, so more bytes are needed.
        None => None,
        Some(0) => Some(
            (length as u64 >= MIN_REFERENCED_STRING)
                .then_some((Encoding::Ascii, length as u64 + 1)),
        ),
        // The byte may start a UTF-8 sequence, so the full scan decides.
        Some(byte) if *byte >= 0x80 => ascii_text(bytes),
        Some(_) => Some(None),
    }
}

/// Scans for ASCII or UTF-8 text terminated by NUL.
fn ascii_text(bytes: &[u8]) -> Scan {
    let run = text_run(bytes);
    if run.open {
        return None;
    }
    if bytes[run.length] != 0 {
        return Some(None);
    }
    Some(
        (run.chars as u64 >= MIN_REFERENCED_STRING)
            .then_some((run.encoding(), run.length as u64 + 1)),
    )
}

/// Counts the printable units of a wide encoding at the start of `bytes`.
///
/// Returns the count with the unit that ends the run. The unit is `None` if the run reaches
/// the end of `bytes`.
///
/// - UTF-16 text must be printable ASCII.
/// - UTF-32 text may also contain other non-control characters (`L"Grüße"`). Such a run needs
///   at least half of its units to be printable ASCII and at least one letter or digit.
///   Otherwise, tables of small numbers or punctuation would pass as text.
///
/// A UTF-32 run that fails this check ends with `u32::MAX`, which is never a terminator.
fn wide_run(bytes: &[u8], encoding: Encoding, big_endian: bool) -> (usize, Option<u32>) {
    let width = encoding.unit() as usize;
    let mut units = bytes.chunks_exact(width).map(|unit| {
        unit.iter().enumerate().fold(0u32, |value, (index, byte)| {
            let shift = if big_endian { width - 1 - index } else { index } * 8;
            value | u32::from(*byte) << shift
        })
    });
    let wide = encoding == Encoding::Utf32;
    let (mut count, mut ascii, mut alphanumeric) = (0, 0, false);
    let mut next = None;

    for unit in units.by_ref() {
        if printable(unit) {
            ascii += 1;
            alphanumeric |= char::from_u32(unit).is_some_and(|c| c.is_ascii_alphanumeric());
        } else if !(wide && unit >= 0x80 && char::from_u32(unit).is_some_and(|c| !c.is_control())) {
            next = Some(unit);
            break;
        }
        count += 1;
    }

    if wide && (ascii * 2 < count || !alphanumeric) {
        // `u32::MAX` is never a terminator, so callers reject the run.
        return (count, Some(u32::MAX));
    }

    (count, next)
}

/// Scans for wide text terminated by a NUL unit.
fn wide_text(bytes: &[u8], encoding: Encoding, big_endian: bool) -> Scan {
    match wide_run(bytes, encoding, big_endian) {
        (_, None) => None,
        (count, Some(0)) => Some(
            (count as u64 >= MIN_REFERENCED_STRING)
                .then_some((encoding, (count as u64 + 1) * encoding.unit())),
        ),
        (_, Some(_)) => Some(None),
    }
}

//
// MARK: String scans
//

/// Minimum length in characters of a string that `scan_strings` or `scan_utf32` reports.
///
/// This is the same as the default minimum length of `kuna strings`.
const MIN_SCANNED_STRING: usize = 5;

/// Returns the strings found in mapped memory.
///
/// `kirin-app` calls this once when it opens a raw image. The engine's string inventory needs
/// object metadata, which a raw image lacks. The scan is one linear pass. Placement skips code, so
/// a run found inside an instruction is not placed.
pub fn scan_strings(program: &Program) -> Vec<StringEvidence> {
    let mut found = Vec::new();
    let big_endian = program.layout.big_endian;

    for block in &program.memory {
        let bytes = &block.bytes[..];
        let mut index = 0;

        while index < bytes.len() {
            let run = text_run(&bytes[index..]);
            let ascii = run.length;
            if run.chars >= MIN_SCANNED_STRING && bytes.get(index + ascii) == Some(&0) {
                found.push(StringEvidence {
                    address: block.start + index as u64,
                    length: ascii as u64 + 1,
                    encoding: run.encoding(),
                });
                index += ascii + 1;
                continue;
            }
            let wide = [Encoding::Utf16, Encoding::Utf32]
                .into_iter()
                .filter(|encoding| index.is_multiple_of(encoding.unit() as usize))
                .find_map(|encoding| {
                    let (count, next) = wide_run(&bytes[index..], encoding, big_endian);
                    (count >= MIN_SCANNED_STRING && next == Some(0))
                        .then(|| (encoding, (count as u64 + 1) * encoding.unit()))
                });
            if let Some((encoding, length)) = wide {
                found.push(StringEvidence {
                    address: block.start + index as u64,
                    length,
                    encoding,
                });
                index += length as usize;
                continue;
            }
            index += ascii.max(1);
        }
    }

    found.sort_by_key(|string| string.address);

    found
}

/// Returns the UTF-32 strings found in non-executable memory.
///
/// The engine string inventory reads only ASCII, UTF-8, and UTF-16. Code can refer to a string
/// through an immediate value that is not recorded as a reference, so references alone miss these
/// strings.
pub fn scan_utf32(program: &Program) -> Vec<StringEvidence> {
    let mut found = Vec::new();
    let big_endian = program.layout.big_endian;

    for block in &program.memory {
        let bytes = &block.bytes[..];
        let mut index = ((4 - block.start % 4) % 4) as usize;

        while index < bytes.len() {
            let (count, next) = wide_run(&bytes[index..], Encoding::Utf32, big_endian);
            let address = block.start + index as u64;
            if count >= MIN_SCANNED_STRING
                && next == Some(0)
                && program
                    .regions
                    .iter()
                    .any(|region| region.contains(address) && !region.executable)
            {
                found.push(StringEvidence {
                    address,
                    length: (count as u64 + 1) * 4,
                    encoding: Encoding::Utf32,
                });
            }
            index += (count + 1) * 4;
        }
    }

    found
}

fn array(element: Scalar, count: u64) -> DataType {
    match u32::try_from(count) {
        Ok(1) | Err(_) => DataType::Scalar(element),
        Ok(count) => DataType::Array { element, count },
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn remembered_ascii_runs_scan_like_each_address_alone() {
        // The memory mixes ASCII runs, UTF-8, terminators, control bytes, and a run that
        // is still open at the end. Every address is read both as a window to the end
        // and as a 7-byte window.
        let mut bytes = b"abcdefg\0hi\0Grus\xc3\x9fe\0\x01xyzw\tq\0long run".to_vec();
        bytes.extend(std::iter::repeat_n(b'z', 40));
        bytes.extend(b"\0end");

        for window in [usize::MAX, 7] {
            for order in [false, true] {
                let mut run = None;
                let mut addresses: Vec<usize> = (0..bytes.len()).collect();
                if order {
                    addresses.reverse();
                }
                for address in addresses {
                    let end = bytes.len().min(address.saturating_add(window));
                    let slice = &bytes[address..end];
                    assert_eq!(
                        super::ascii_text_from(slice, address as u64, &mut run),
                        super::ascii_text(slice),
                        "at {address}, window {window}"
                    );
                }
            }
        }
    }

    use super::*;
    use kirin_core::{
        data::{DataSymbol, Encoding, StringEvidence},
        program::{MemoryBlock, MemoryReference},
    };
    fn fixture() -> Program {
        let mut program = kirin_core::program::sample();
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
                source: None,
                bytes: vec![0x90; 0x80].into(),
            },
            MemoryBlock {
                start: 0x2000,
                length: 0x80,
                file_offset: 0x80,
                source: None,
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
        program.evidence.relocated = true;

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
        ]
        .into();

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
    fn mapped_peripheral_registers_become_data_named_after_them() {
        let mut program = fixture();
        let register = |address, size, name: &str| DataSymbol {
            address,
            size,
            name: name.into(),
        };
        program.peripheral_registers = std::sync::Arc::new(vec![
            register(0x2018, 4, "TIM_CNT"),
            register(0x2070, 2, "TIM_SR"),
            register(0x4002_1000, 4, "RCC_CR"),
        ]);
        infer(&mut program);
        let item = |address| program.data.iter().find(|d| d.address == address);

        // The name is taken from a loader symbol at the same address. An unmapped register has no
        // bytes to type.
        assert_eq!(item(0x2018).unwrap().label, "counter");
        let status = item(0x2070).unwrap();
        assert_eq!(status.label, "TIM_SR");
        assert_eq!(status.kind, DataType::Scalar(Scalar::Unsigned(2)));
        assert!(item(0x4002_1000).is_none());
    }

    #[test]
    fn import_slots_are_separate_pointers_named_after_their_imports() {
        use kirin_core::linkage::{Import, SymbolKind};
        let mut program = fixture();
        let (first, second) = (0x2000, 0x2008);

        // Relocated neighbours would otherwise form one table.
        program.evidence = Default::default();
        program.evidence.pointers = vec![first, second];
        program.linkage.imports = [
            ("getenv", None),
            ("_ZSt9terminatev", Some("std::terminate")),
        ]
        .iter()
        .zip([first, second])
        .map(|((name, demangled), slot)| Import {
            name: (*name).into(),
            library: None,
            kind: SymbolKind::Function,
            slot: Some(slot),
            stub: None,
            demangled: demangled.map(Into::into),
            address: None,
        })
        .collect();

        infer(&mut program);
        let item = |address| program.data.iter().find(|d| d.address == address).unwrap();
        assert_eq!(item(first).label, "__imp_getenv");
        assert_eq!(item(first).kind, DataType::Scalar(Scalar::Pointer));
        assert_eq!(item(second).label, "__imp_std::terminate");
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
        program.check().unwrap();

        // Rebuilding is idempotent and replaces the previous derived items.
        let before = summary(&program);
        infer(&mut program);
        assert_eq!(summary(&program), before);
    }

    #[test]
    fn images_without_relocations_infer_pointers_from_mapped_values() {
        let mut program = fixture();
        program.evidence.pointers.clear();
        program.evidence.relocated = false;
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
    fn fixed_address_executables_type_symbol_pointers_by_value() {
        // A fixed-address executable relocates only its import slots.
        let mut program = fixture();
        program.evidence.pointers = vec![0x2060];
        program.evidence.relocated = false;
        infer(&mut program);
        let at = |address| {
            program
                .data
                .iter()
                .find(|d| d.address == address)
                .map(|d| d.kind.to_string())
        };
        assert_eq!(at(0x2000).as_deref(), Some("ptr[3]"));
        assert_eq!(at(0x2058).as_deref(), Some("ptr"));
        assert_eq!(at(0x2018).as_deref(), Some("u32"));
    }

    #[test]
    fn executable_memory_is_typed_except_over_code_functions_and_remapped_bytes() {
        let typed = |program: &Program| {
            program
                .data
                .iter()
                .map(|d| d.address)
                .collect::<BTreeSet<_>>()
        };
        let mut baseline = fixture();
        infer(&mut baseline);

        // Raw images map everything as executable, so the flag by itself excludes nothing.
        let mut program = fixture();
        program.regions[1].executable = true;
        infer(&mut program);
        assert_eq!(typed(&program), typed(&baseline));

        // Data is not placed over decoded instructions, known functions, branch targets, or
        // analysis exclusions.
        let mut program = fixture();
        program.functions.push(kirin_core::program::Function {
            name: "late".into(),
            start: 0x2058,
            end: 0x2060,
            blocks: vec![],
            isa: None,
            noreturn: false,
            name_source: Default::default(),
        });

        program.instructions[1].target = Some(0x2050);
        program.instructions[1].reference_kind = ReferenceKind::Call;
        program.analysis_exclusions = std::iter::once(0x2048..0x2049).collect();
        infer(&mut program);
        let expected: BTreeSet<_> = typed(&baseline)
            .into_iter()
            .filter(|a| ![0x2048, 0x2050, 0x2058].contains(a))
            .collect();
        assert_eq!(typed(&program), expected);
        program.check().unwrap();
    }

    #[test]
    fn scanning_finds_terminated_runs_of_both_encodings_only() {
        let mut program = fixture();
        let mut bytes = vec![0u8; 0x60];
        bytes[0x01..0x08].copy_from_slice(b"\x01hello\0");
        bytes[0x10..0x14].copy_from_slice(b"tiny");
        bytes[0x18..0x1e].copy_from_slice(b"unterm");
        bytes[0x1e] = 0xff;
        bytes[0x20..0x2c].copy_from_slice(b"w\0i\0d\0e\0r\0\0\0");

        // Five characters of UTF-8 (box drawing takes three bytes each).
        let boxes = "▐▀▄ ▌\0".as_bytes();
        bytes[0x30..0x30 + boxes.len()].copy_from_slice(boxes);
        let wider: Vec<u8> = "Grüße\0"
            .chars()
            .flat_map(|c| (c as u32).to_le_bytes())
            .collect();
        bytes[0x40..0x58].copy_from_slice(&wider);
        program.memory = vec![MemoryBlock {
            start: 0x2000,
            length: 0x60,
            file_offset: 0,
            source: None,
            bytes: bytes.into(),
        }];

        let found: Vec<_> = scan_strings(&program)
            .into_iter()
            .map(|s| (s.address, s.length, s.encoding))
            .collect();

        assert_eq!(
            found,
            [
                (0x2002, 6, Encoding::Ascii),
                (0x2020, 12, Encoding::Utf16),
                (0x2030, boxes.len() as u64, Encoding::Utf8),
                (0x2040, 24, Encoding::Utf32)
            ]
        );
    }

    #[test]
    fn utf32_text_needs_mostly_ascii() {
        let units = |values: &[u32]| -> Vec<u8> {
            values
                .iter()
                .flat_map(|value| value.to_le_bytes())
                .collect()
        };
        let text = units(&[0x47, 0xfc, 0x65, 0]);

        assert_eq!(
            wide_text(&text, Encoding::Utf32, false),
            Some(None),
            "shorter than the referenced minimum"
        );

        let longer = units(&[0x47, 0x72, 0xfc, 0xdf, 0x65, 0x21, 0]);
        assert_eq!(
            wide_text(&longer, Encoding::Utf32, false),
            Some(Some((Encoding::Utf32, 28)))
        );

        // Small numbers are characters too, but not text.
        let table = units(&[1000, 2000, 3000, 4000, 5000, 6000, 0]);
        assert_eq!(wide_text(&table, Encoding::Utf32, false), Some(None));
        let punctuation = units(&[0x3f, 0x2a, 0x2b, 0x40, 0x21, 0x0a, 0]);
        assert_eq!(wide_text(&punctuation, Encoding::Utf32, false), Some(None));

        // UTF-16 text is accepted only as ASCII.
        let wide: Vec<u8> = [0x47u16, 0x72, 0xfc, 0x65, 0x6e, 0x21, 0]
            .iter()
            .flat_map(|unit| unit.to_le_bytes())
            .collect();
        assert_eq!(wide_text(&wide, Encoding::Utf16, false), Some(None));
    }

    #[test]
    fn images_without_metadata_find_strings_from_references() {
        let mut program = fixture();
        program.evidence = Default::default();
        program.regions[1].executable = true;
        let mut bytes = program.memory[1].bytes.to_vec();
        bytes[0x20..0x24].copy_from_slice(b"abc\0");
        bytes[0x58..0x60].copy_from_slice(&0x2068u64.to_le_bytes());
        bytes[0x68..0x72].copy_from_slice(b"a\0b\0c\0d\0\0\0");
        program.memory[1].bytes = bytes.into();
        let access = |address, kind, size| MemoryReference {
            address,
            kind,
            size,
        };

        program.instructions[0].memory_references = vec![
            // The address that code forms for a string. A three-character run is not text.
            access(0x2048, ReferenceKind::Address, 0),
            access(0x2020, ReferenceKind::Address, 0),
            // A pointer-width load of an address that points to UTF-16 text.
            access(0x2058, ReferenceKind::Read, 8),
        ]
        .into();

        infer(&mut program);
        let at = |address| {
            program
                .data
                .iter()
                .find(|d| d.address == address)
                .map(|d| (d.kind.to_string(), d.bytes.len()))
        };
        assert_eq!(at(0x2048), Some(("string".into(), 6)));
        assert_eq!(at(0x2068), Some(("utf16".into(), 10)));
        assert_eq!(at(0x2058), Some(("ptr".into(), 8)));
        assert_eq!(at(0x2020), None);
        program.check().unwrap();
    }
}
