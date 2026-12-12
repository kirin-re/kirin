//! Edits to the memory layout of a program.
//!
//! A layout is a list of blocks, one for each region. Each block has its permissions and a source
//! for the bytes that it maps.

use kirin_core::program::{MemoryBlock, MemoryOverlay, Program, Region};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, ops::Range, path::Path};

//
// MARK: Blocks
//
/// Source of the bytes that a memory block maps.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Backing {
    /// Bytes read from a file, followed by zeros up to the block length.
    File {
        /// Content identity (`sha256:<hex>`) of another file in the project.
        ///
        /// If it is `None`, the bytes are read from the primary file of the program.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        source: Option<String>,
        /// File offset of the first byte of the block.
        offset: u64,
        /// Number of bytes read from the file. The rest of the block reads as zero.
        initialized: u64,
    },

    /// Bytes that read as zero.
    Zero,

    /// Memory-mapped I/O registers, which read as zero in the listing.
    ///
    /// The engine treats the region as volatile, so the decompiler keeps each read and write to it.
    /// Only the raw-import wizard offers this backing.
    Mmio,

    /// Mapped addresses without known contents.
    Unavailable,
}

/// Memory region as the user edits it in the memory window.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Block {
    /// Name of the region. When names repeat within a space, they are shown with the start address
    /// as a suffix.
    pub name: String,

    /// Name of the address space that contains the block.
    pub space: String,
    /// First address of the block.
    pub start: u64,
    /// Number of bytes in the block.
    pub length: u64,
    /// If true, the block can be read.
    pub readable: bool,
    /// If true, the block can be written.
    pub writable: bool,
    /// If true, the block can be executed.
    pub executable: bool,
    /// Source of the bytes that the block maps.
    pub backing: Backing,
}

impl Block {
    /// Returns the exclusive end address, or `None` if it overflows.
    pub fn end(&self) -> Option<u64> {
        self.start.checked_add(self.length)
    }

    fn at(&self, address: u64) -> Option<ByteSource> {
        if address < self.start || address - self.start >= self.length {
            return None;
        }
        Some(match &self.backing {
            Backing::File {
                source,
                offset,
                initialized,
            } if address - self.start < *initialized => {
                ByteSource::File(source.clone(), offset + address - self.start)
            }
            Backing::File { .. } | Backing::Zero | Backing::Mmio => ByteSource::Zero,
            Backing::Unavailable => ByteSource::Unavailable,
        })
    }

    /// Splits the block at `address` into two blocks with the same permissions.
    ///
    /// The second block gets the name suffix ` (2)`. If the first block maps file bytes, the
    /// second block continues them.
    ///
    /// # Errors
    ///
    /// Returns an error if `address` is not strictly inside the block.
    pub fn split(&self, address: u64) -> Result<(Self, Self), String> {
        let end = self.end().ok_or("Region address overflow")?;
        if address <= self.start || address >= end {
            return Err("Split address must be inside the region".into());
        }

        let mut left = self.clone();
        let mut right = self.clone();

        left.length = address - self.start;
        right.start = address;
        right.length = end - address;
        right.name = format!("{} (2)", self.name);

        if let Backing::File {
            source,
            offset,
            initialized,
        } = &self.backing
        {
            let (offset, initialized) = (*offset, *initialized);
            left.backing = Backing::File {
                source: source.clone(),
                offset,
                initialized: initialized.min(left.length),
            };
            right.backing = if initialized > left.length {
                Backing::File {
                    source: source.clone(),
                    offset: offset + left.length,
                    initialized: initialized - left.length,
                }
            } else {
                Backing::Zero
            };
        }

        Ok((left, right))
    }

    /// Joins this block with `next`, which must immediately follow it.
    ///
    /// The resulting block has the name and permissions of this block.
    ///
    /// # Errors
    ///
    /// Returns an error if the blocks are not adjacent in the same address space, or if they do not
    /// map a single continuous byte source.
    pub fn merge(&self, next: &Self) -> Result<Self, String> {
        if next.space != self.space || self.end() != Some(next.start) {
            return Err("Only adjacent regions in one address space can be merged".into());
        }

        let length = self
            .length
            .checked_add(next.length)
            .ok_or("Region address overflow")?;

        let backing = match (&self.backing, &next.backing) {
            (
                Backing::File {
                    source,
                    offset,
                    initialized,
                },
                Backing::File {
                    source: next_source,
                    offset: next_offset,
                    initialized: next_initialized,
                },
            ) if source == next_source
                && *initialized == self.length
                && offset.checked_add(self.length) == Some(*next_offset) =>
            {
                Backing::File {
                    source: source.clone(),
                    offset: *offset,
                    initialized: initialized + next_initialized,
                }
            }
            (
                Backing::File {
                    source,
                    offset,
                    initialized,
                },
                Backing::Zero,
            ) => Backing::File {
                source: source.clone(),
                offset: *offset,
                initialized: *initialized,
            },
            (Backing::Zero, Backing::Zero) => Backing::Zero,
            (Backing::Mmio, Backing::Mmio) => Backing::Mmio,
            (Backing::Unavailable, Backing::Unavailable) => Backing::Unavailable,
            _ => {
                return Err(
                    "These regions map different kinds of bytes and cannot be merged".into(),
                );
            }
        };

        Ok(Self {
            length,
            backing,
            ..self.clone()
        })
    }
}

//
// MARK: Layout
//
/// Complete memory layout of a program in all address spaces.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Layout {
    /// Format version. Only version 1 is valid.
    pub version: u32,
    /// Regions of every address space.
    pub blocks: Vec<Block>,
}

#[derive(Clone, PartialEq, Eq)]
enum ByteSource {
    File(Option<String>, u64),
    Zero,
    Unavailable,
}

impl Layout {
    /// Returns the regions and overlays of `program` as a layout.
    ///
    /// The blocks are sorted by address space and start address.
    pub fn from_program(program: &Program) -> Self {
        let mut blocks = describe(&program.address_space, &program.regions, &program.memory);

        for overlay in &program.overlays {
            blocks.extend(describe(
                &overlay.address_space,
                &overlay.regions,
                &overlay.memory,
            ));
        }
        let mut layout = Self { version: 1, blocks };
        layout.sort();
        layout
    }

    /// Sorts blocks by address space name and then by start address.
    pub fn sort(&mut self) {
        self.blocks
            .sort_by(|a, b| (&a.space, a.start).cmp(&(&b.space, b.start)));
    }

    /// Checks that the layout can be applied to a program whose main space is `primary`.
    ///
    /// # Errors
    ///
    /// Returns a message for the user in these cases:
    ///
    /// - The version is unsupported.
    /// - The primary space has no block.
    /// - A name or space is invalid.
    /// - A block is empty or overflows.
    /// - Blocks overlap in a space.
    /// - File bytes do not fit their block.
    pub fn validate(&self, primary: &str) -> Result<(), String> {
        if self.version != 1 {
            return Err("Unsupported memory layout version".into());
        }

        if !self.blocks.iter().any(|b| b.space == primary) {
            return Err("Keep at least one region in the primary address space".into());
        }

        let mut ordered: Vec<_> = self.blocks.iter().collect();
        ordered.sort_by(|a, b| (&a.space, a.start).cmp(&(&b.space, b.start)));
        let mut previous: Option<(&str, u64)> = None;

        for block in ordered {
            if block.name.trim().is_empty()
                || block.name.len() > 256
                || block.name.chars().any(char::is_control)
            {
                return Err(
                    "Enter a region name without control characters (at most 256 bytes)".into(),
                );
            }
            if block.space.trim().is_empty()
                || block.space.len() > 128
                || block
                    .space
                    .chars()
                    .any(|c| c.is_control() || c.is_whitespace())
            {
                return Err(
                    "Enter an address space without whitespace or control characters".into(),
                );
            }
            let end = block
                .end()
                .filter(|_| block.length > 0)
                .ok_or("Region length must be nonzero and fit the address space")?;
            if previous.is_some_and(|(space, limit)| space == block.space && limit > block.start) {
                return Err("Regions in the same address space must not overlap".into());
            }
            if let Backing::File {
                offset,
                initialized,
                ..
            } = block.backing
                && (initialized > block.length || offset.checked_add(initialized).is_none())
            {
                return Err("Bytes from the file must fit the region and the file".into());
            }
            previous = Some((&block.space, end));
        }

        Ok(())
    }

    /// Returns `baseline` with its memory replaced by this layout.
    ///
    /// `baseline` must be the unedited loader baseline. File mappings that match the baseline reuse
    /// its byte allocations.
    ///
    /// Instructions, data, and functions are kept unless they overlap a range whose bytes changed.
    /// Those changed ranges are stored as analysis exclusions.
    ///
    /// `source` is the path of the primary file. It is needed only when a file mapping reads the
    /// primary file.
    ///
    /// # Errors
    ///
    /// Returns an error in these cases:
    ///
    /// - The baseline already has exclusions.
    /// - The layout is invalid.
    /// - A file cannot be read or does not contain the mapped range.
    pub fn apply(&self, baseline: &Program, source: Option<&Path>) -> Result<Program, String> {
        if !baseline.analysis_exclusions.is_empty() {
            return Err("Memory edits require the original loader baseline".into());
        }

        self.validate(&baseline.address_space)?;
        let original = Self::from_program(baseline);
        let exclusions = changed_ranges(&original, self, &baseline.address_space);

        let mut result = baseline.clone();
        result.regions.clear();
        result.memory.clear();
        result.overlays.clear();
        result.analysis_exclusions = exclusions.clone();

        let mut overlays: BTreeMap<String, (Vec<Region>, Vec<MemoryBlock>)> = BTreeMap::new();
        let existing_spaces: BTreeMap<_, _> = baseline
            .overlays
            .iter()
            .map(|overlay| (overlay.address_space.as_str(), overlay.memory.as_slice()))
            .collect();

        let mut primary: Option<kirin_core::bytes::Bytes> = None;
        let mut others: BTreeMap<String, kirin_core::bytes::Bytes> = BTreeMap::new();

        let mut sorted = self.blocks.clone();
        sorted.sort_by(|a, b| (&a.space, a.start).cmp(&(&b.space, b.start)));

        for block in sorted {
            let region = Region {
                name: block.name.clone(),
                start: block.start,
                length: block.length,
                readable: block.readable,
                writable: block.writable,
                executable: block.executable,
            };

            let existing = if block.space == baseline.address_space {
                &baseline.memory
            } else {
                existing_spaces
                    .get(block.space.as_str())
                    .copied()
                    .unwrap_or(&[])
            };

            let memory = match block.backing {
                Backing::Unavailable => None,
                Backing::Zero | Backing::Mmio => Some(MemoryBlock {
                    start: block.start,
                    length: block.length,
                    file_offset: 0,
                    source: None,
                    bytes: Default::default(),
                }),
                Backing::File {
                    source: file_source,
                    offset,
                    initialized,
                } => {
                    if let Some(existing) = existing
                        .get(existing.partition_point(|m| m.start < block.start))
                        .filter(|m| {
                            m.start == block.start
                                && m.length == block.length
                                && m.file_offset == offset
                                && m.source == file_source
                                && m.bytes.len() as u64 == initialized
                        })
                    {
                        Some(existing.clone())
                    } else {
                        let bytes = match &file_source {
                            None => {
                                if primary.is_none() {
                                    primary = Some(
                                        kirin_analysis::Engine::verified_image_bytes(
                                            source.ok_or(
                                                "The original binary is required for this file mapping",
                                            )?,
                                            baseline.source_identity(),
                                        )
                                        .map_err(|e| e.to_string())?,
                                    );
                                }
                                primary.clone().unwrap()
                            }
                            Some(id) => match others.get(id) {
                                Some(bytes) => bytes.clone(),
                                None => {
                                    let bytes = kirin_analysis::source::by_identity(
                                        id,
                                        &kirin_analysis::Cancellation::default(),
                                    )
                                    .map_err(|e| e.to_string())?
                                    .bytes;
                                    others.insert(id.clone(), bytes.clone());
                                    bytes
                                }
                            },
                        };

                        let end = offset
                            .checked_add(initialized)
                            .ok_or("File offset overflow")?;
                        let data = bytes
                            .slice(
                                usize::try_from(offset).map_err(|_| "File offset is too large")?
                                    ..usize::try_from(end)
                                        .map_err(|_| "File range is too large")?,
                            )
                            .ok_or_else(|| {
                                format!(
                                    "The file holds 0x{:x} bytes, but this region reads up to offset 0x{end:x}",
                                    bytes.len()
                                )
                            })?;

                        Some(MemoryBlock {
                            start: block.start,
                            length: block.length,
                            file_offset: offset,
                            source: file_source,
                            bytes: data,
                        })
                    }
                }
            };
            if block.space == baseline.address_space {
                result.regions.push(region);
                result.memory.extend(memory);
            } else {
                let (regions, memory_blocks) = overlays.entry(block.space).or_default();
                regions.push(region);
                memory_blocks.extend(memory);
            }
        }

        result.overlays = overlays
            .into_iter()
            .map(|(space, (regions, memory))| MemoryOverlay {
                name: space.clone(),
                address_space: space,
                regions,
                memory,
            })
            .collect();

        let retained = |start: u64, length: u64| {
            start.checked_add(length).is_some_and(|end| {
                exclusions
                    .get(exclusions.partition_point(|range| range.end <= start))
                    .is_none_or(|range| range.start >= end)
            })
        };

        result
            .instructions
            .retain(|i| retained(i.address, i.bytes.len() as u64));

        std::sync::Arc::make_mut(&mut result.data)
            .retain(|d| retained(d.address, d.bytes.len() as u64));

        result
            .functions
            .retain(|f| retained(f.start, f.end.saturating_sub(f.start)));

        result.check().map_err(str::to_owned)?;

        Ok(result)
    }
}

fn describe(space: &str, regions: &[Region], memory: &[MemoryBlock]) -> Vec<Block> {
    regions
        .iter()
        .map(|region| {
            let backing = memory
                .partition_point(|m| m.start <= region.start)
                .checked_sub(1)
                .and_then(|i| memory.get(i))
                .filter(|m| {
                    m.start <= region.start
                        && m.start
                            .checked_add(m.length)
                            .is_some_and(|end| region.end().is_some_and(|r| r <= end))
                })
                .map_or(Backing::Unavailable, |memory| {
                    let offset = region.start - memory.start;
                    let initialized = (memory.bytes.len() as u64)
                        .saturating_sub(offset)
                        .min(region.length);
                    if initialized == 0 {
                        Backing::Zero
                    } else {
                        Backing::File {
                            source: memory.source.clone(),
                            offset: memory.file_offset + offset,
                            initialized,
                        }
                    }
                });
            Block {
                name: region.name.clone(),
                space: space.into(),
                start: region.start,
                length: region.length,
                readable: region.readable,
                writable: region.writable,
                executable: region.executable,
                backing,
            }
        })
        .collect()
}

fn changed_ranges(before: &Layout, after: &Layout, primary: &str) -> Vec<Range<u64>> {
    let ordered = |layout: &Layout| {
        let mut blocks: Vec<_> = layout
            .blocks
            .iter()
            .filter(|b| b.space == primary)
            .cloned()
            .collect();
        blocks.sort_by_key(|b| b.start);
        blocks
    };
    let before = ordered(before);
    let after = ordered(after);
    let mut boundaries: Vec<_> = before
        .iter()
        .chain(after.iter())
        .flat_map(|b| {
            let file_end = match b.backing {
                Backing::File { initialized, .. } => b.start + initialized,
                _ => b.start,
            };
            [b.start, b.end().unwrap(), file_end]
        })
        .collect();
    boundaries.sort_unstable();
    boundaries.dedup();
    let at = |blocks: &[Block], address| {
        blocks
            .partition_point(|b| b.start <= address)
            .checked_sub(1)
            .and_then(|i| blocks[i].at(address))
    };
    let mut ranges: Vec<Range<u64>> = Vec::new();

    for pair in boundaries.windows(2) {
        if at(&before, pair[0]) != at(&after, pair[0]) {
            if let Some(last) = ranges.last_mut()
                && last.end == pair[0]
            {
                last.end = pair[1];
            } else {
                ranges.push(pair[0]..pair[1]);
            }
        }
    }

    ranges
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn merging_reverses_a_split_and_refuses_unrelated_bytes() {
        let block = Block {
            name: "ROM".into(),
            space: "ram".into(),
            start: 0x1000,
            length: 0x100,
            readable: true,
            writable: false,
            executable: true,
            backing: Backing::File {
                source: None,
                offset: 0x40,
                initialized: 0xc0,
            },
        };

        for at in [0x1080, 0x10c0, 0x10f0] {
            let (left, right) = block.split(at).unwrap();
            assert_eq!(left.merge(&right).unwrap(), block);
            assert!(right.merge(&left).is_err());
        }

        let mut zero = block.clone();
        zero.start = 0x1100;
        zero.backing = Backing::Unavailable;
        assert!(block.merge(&zero).is_err());

        // Splits and merges keep MMIO separate from plain memory.
        let mmio = Block {
            backing: Backing::Mmio,
            ..zero.clone()
        };
        let (left, right) = mmio.split(0x1180).unwrap();
        assert_eq!(left.merge(&right).unwrap(), mmio);
        zero.backing = Backing::Zero;
        zero.start = 0x1200;
        assert!(mmio.merge(&zero).is_err());
    }

    fn backed() -> Program {
        let mut program = kirin_core::program::sample();
        program.memory.push(MemoryBlock {
            start: 0x1000,
            length: 0x80,
            file_offset: 0,
            source: None,
            bytes: vec![0x90; 0x80].into(),
        });
        program
    }

    #[test]
    fn metadata_edits_share_backing_and_preserve_analysis() {
        let program = backed();
        let mut layout = Layout::from_program(&program);
        layout.blocks[0].name = "renamed".into();
        layout.blocks[0].writable = true;
        let changed = layout.apply(&program, None).unwrap();
        assert_eq!(changed.instructions.len(), program.instructions.len());
        assert_eq!(changed.functions.len(), program.functions.len());
        assert!(changed.analysis_exclusions.is_empty());
        assert!(std::ptr::eq(
            program.memory[0].bytes.as_ptr(),
            changed.memory[0].bytes.as_ptr()
        ));
        assert_eq!(changed.regions[0].name, "renamed");
    }

    #[test]
    fn changed_backing_removes_only_affected_facts_and_marks_native_analysis_unsafe() {
        let program = backed();
        let mut layout = Layout::from_program(&program);
        layout.blocks[0].backing = Backing::Zero;
        let changed = layout.apply(&program, None).unwrap();
        assert!(changed.instructions.is_empty());
        assert!(changed.functions.is_empty());
        assert_eq!(changed.data.len(), program.data.len());
        assert_eq!(changed.byte_at(0x1000), Some(0));
        assert_eq!(
            changed.analysis_exclusions,
            std::iter::once(0x1000..0x1080).collect::<Vec<_>>()
        );
        assert!(
            kirin_analysis::Engine::discover()
                .decode_ranges(
                    Path::new("missing"),
                    &mut changed.clone(),
                    std::slice::from_ref(&(0x1000..0x1001)),
                    &Default::default()
                )
                .unwrap_err()
                .to_string()
                .contains("changed memory")
        );
    }

    #[test]
    fn split_preserves_file_prefix_zero_tail_and_primary_removal_is_rejected() {
        let mut layout = Layout::from_program(&backed());
        layout.blocks[0].backing = Backing::File {
            source: None,
            offset: 7,
            initialized: 0x20,
        };

        let (left, right) = layout.blocks[0].split(0x1040).unwrap();
        assert_eq!(
            left.backing,
            Backing::File {
                source: None,
                offset: 7,
                initialized: 0x20
            }
        );
        assert_eq!(right.backing, Backing::Zero);
        assert_eq!(right.length, 0x40);
        assert!(layout.blocks[0].split(0x1000).is_err());
        layout.blocks.clear();
        assert!(layout.validate("ram").is_err());
    }

    #[test]
    fn overlays_remain_separate_and_do_not_disable_primary_analysis() {
        let program = backed();
        let mut layout = Layout::from_program(&program);
        let mut overlay = layout.blocks[0].clone();
        overlay.space = "alternative".into();
        overlay.backing = Backing::Zero;
        layout.blocks.push(overlay);
        let changed = layout.apply(&program, None).unwrap();
        assert!(changed.analysis_exclusions.is_empty());
        assert_eq!(changed.instructions.len(), program.instructions.len());
        assert_eq!(changed.overlays[0].address_space, "alternative");
        assert_eq!(changed.overlays[0].memory[0].bytes.len(), 0);
    }

    #[test]
    fn rejects_overlap_overflow_and_file_bytes_outside_block() {
        let mut layout = Layout::from_program(&backed());
        layout.blocks.push(layout.blocks[0].clone());
        assert!(layout.validate("ram").is_err());
        layout.blocks.pop();
        layout.blocks[0].length = u64::MAX;
        assert!(layout.validate("ram").is_err());
        layout.blocks[0].length = 1;
        layout.blocks[0].backing = Backing::File {
            source: None,
            offset: 0,
            initialized: 2,
        };
        assert!(layout.validate("ram").is_err());
    }
}
