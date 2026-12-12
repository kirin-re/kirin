//! Bytes that the loader writes over the file of a linked program.
//!
//! At load time, the loader writes some bytes over the file of a linked program. Function discovery
//! reports these bytes (`functions --load-facts`), and Kirin applies them to its memory blocks.
//!
//! There are three kinds of these bytes:
//!
//! - Relocated pointers that the linker left zero in the file.
//! - Mach-O chained-fixup rebases and binds.
//! - The zero that the engine reads for an import slot.
//!
//! With them applied, memory matches the bytes that the decompiler reads.

use kirin_core::program::{LoadFixup, MemoryBlock};

/// Writes `fixups` into the memory blocks that contain their addresses.
///
/// `fixups` must be sorted by address. A block with a fixup is copied once, because its bytes
/// are a shared view of the file and cannot be written in place.
pub(crate) fn apply(memory: &mut [MemoryBlock], fixups: &[LoadFixup]) {
    for block in memory {
        let end = block.start + block.bytes.len() as u64;
        let first = fixups.partition_point(|f| f.address < block.start);

        // A slot in the zero-filled tail of a block has no file bytes to replace. The engine
        // lists a fixup there only when the loaded value is nonzero, such as a value that the
        // loader writes into `.bss`.
        let inside: Vec<&LoadFixup> = fixups[first..]
            .iter()
            .take_while(|f| f.address < end)
            .filter(|f| f.address + f.bytes.len() as u64 <= end)
            .collect();
        if inside.is_empty() {
            continue;
        }
        let mut bytes = block.bytes.to_vec();
        for fixup in inside {
            let at = (fixup.address - block.start) as usize;
            bytes[at..at + fixup.bytes.len()].copy_from_slice(&fixup.bytes);
        }
        block.bytes = bytes.into();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixups_replace_file_bytes_inside_blocks_only() {
        let block = |start, bytes: Vec<u8>| MemoryBlock {
            start,
            length: 0x20,
            file_offset: 0,
            source: None,
            bytes: bytes.into(),
        };
        let mut memory = vec![block(0x1000, vec![0; 8]), block(0x2000, vec![0xaa; 16])];
        let fixup = |address, bytes: &[u8]| LoadFixup {
            address,
            bytes: bytes.to_vec(),
        };
        apply(
            &mut memory,
            &[
                fixup(0x2004, &[1, 2, 3, 4]),
                // Past the file bytes of the second block, in its zero-filled tail.
                fixup(0x2010, &[5; 8]),
            ],
        );
        assert_eq!(*memory[0].bytes, [0; 8]);
        assert_eq!(
            *memory[1].bytes,
            [
                0xaa, 0xaa, 0xaa, 0xaa, 1, 2, 3, 4, 0xaa, 0xaa, 0xaa, 0xaa, 0xaa, 0xaa, 0xaa, 0xaa
            ]
        );
    }
}
