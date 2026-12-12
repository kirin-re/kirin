//! Load address guesses for raw images.
//!
//! A guess is based on the absolute addresses in the image.
//!
//! Code and data contain absolute addresses that make sense only at the right base. Pointers to
//! strings and calls to functions are examples. For each candidate base, Kirin counts the addresses
//! that land on plausible targets. At the right base, the count is much higher than chance would
//! give.
//!
//! A guess is offered only when one base clearly beats every other. Images whose code uses only
//! relative addresses produce no guess.

use std::{collections::HashMap, io::Read, path::Path};

//
// MARK: Guesses
//

/// Kind of evidence that a load-address guess is based on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Evidence {
    /// Pointer-sized words that point at the start of a string.
    Strings,

    /// Absolute call targets that land just after a return instruction. Functions usually start
    /// there.
    Calls,

    /// Cortex-M vector table handlers that land on an instruction that handlers usually start with.
    ///
    /// `handlers` is the number of distinct handler addresses in the table.
    VectorTable { handlers: usize },
}

/// Guessed load address of a raw image with its evidence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LoadAddressGuess {
    /// Address where the first byte of the file is loaded.
    pub address: u64,

    /// Number of addresses that land on plausible targets at this base.
    pub matches: usize,

    /// Kind of evidence that the guess is based on.
    pub evidence: Evidence,
}

// Maximum number of bytes read from a file when guessing its load address.
const READ_LIMIT: u64 = 64 << 20;

// Smallest number of matches above chance for which a guess is offered.
const MIN_EXCESS: f64 = 8.0;

// Factor by which the best base must beat the next one.
const MARGIN: f64 = 1.5;

// Counting stops at this many candidate-base votes so that a guess does bounded work.
const VOTES: u64 = 4 << 20;

// Number of top-ranked bases passed to `keep` before the margin is checked.
const RANKED: usize = 64;

/// Guesses where the raw image at `path` is loaded for `target`.
///
/// `target` is a target ID of the form `processor:endian:size:variant:compiler`. Reads at most the
/// first 64 MiB of the file.
///
/// # Returns
///
/// Returns `None` in these cases:
///
/// - The file cannot be read.
/// - No base clearly beats every other base.
/// - Kirin has no heuristic for the target.
pub fn load_address(path: &Path, target: &str) -> Option<LoadAddressGuess> {
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(READ_LIMIT)
        .read_to_end(&mut bytes)
        .ok()?;
    guess(&bytes, target)
}

// Guesses where the file with the contents `bytes` is loaded for `target`. `target` is a target ID
// of the form `processor:endian:size:variant:compiler`.
fn guess(bytes: &[u8], target: &str) -> Option<LoadAddressGuess> {
    let mut parts = target.split(':');
    let processor = parts.next()?;

    // Only `LE` reads words as little-endian. `LEBE` is little-endian code with big-endian data.
    let little = parts.next()? == "LE";
    let size: u32 = parts.next()?.parse().ok()?;
    let variant = parts.next().unwrap_or_default();

    // M-profile images start with a vector table of handler addresses. Cortex-A images start
    // with code.
    if processor == "ARM"
        && matches!(variant, "Cortex" | "v8-m")
        && let Some(found) = by_vector_table(bytes, little)
    {
        return Some(found);
    }

    // For processors whose code calls absolute 16-bit addresses, the base is guessed from those
    // calls, whatever address size the target declares. CIP-51 and MX51 are 24-bit targets that
    // still call with a 16-bit `LCALL`.
    if let Some(calls) = calls(processor) {
        return by_calls(bytes, &calls);
    }

    // Most ARM instruction words start with 0xe, since their condition is "always". Treating
    // such values as pointers gives many chance hits. Code is also rarely loaded in the 0xe…
    // range, where peripherals and system registers are.
    let arm = processor == "ARM";
    let pointer = |value: u64| !(arm && value >> 28 == 0xe);

    match size {
        32 => by_strings(bytes, 4, little, pointer),
        64 => by_strings(bytes, 8, little, pointer),
        _ => None,
    }
}

//
// MARK: Calls
//

// Encodings of the call and return instructions of a processor that `by_calls` searches for.
struct Calls {
    opcode: &'static [u8],
    little: bool,
    returns: &'static [&'static [u8]],
}

fn calls(processor: &str) -> Option<Calls> {
    let (opcode, little, returns): (&[u8], bool, &[&[u8]]) = match processor {
        // LCALL; RET, RETI.
        "8051" => (&[0x12], false, &[&[0x22], &[0x32]]),
        // JSR; RTS, RTI.
        "6502" | "65C02" => (&[0x20], true, &[&[0x60], &[0x40]]),
        // CALL; RET.
        "z80" | "z180" | "z182" | "z8401x" | "8085" => (&[0xcd], true, &[&[0xc9]]),
        // JSR extended; RTS, RTI.
        "6809" | "H6309" => (&[0xbd], false, &[&[0x39], &[0x3b]]),
        "6805" | "HC05" | "HC08" | "HCS08" => (&[0xcd], false, &[&[0x81], &[0x80]]),
        "HC-12" => (&[0x16], false, &[&[0x3d]]),
        // CALL #imm; RET (MOV @SP+, PC).
        "TI_MSP430" => (&[0xb0, 0x12], true, &[&[0x30, 0x41]]),
        _ => return None,
    };
    Some(Calls {
        opcode,
        little,
        returns,
    })
}

fn by_calls(bytes: &[u8], calls: &Calls) -> Option<LoadAddressGuess> {
    const SPACE: u64 = 1 << 16;
    let n = bytes.len() as u64;

    if n == 0 || n > SPACE {
        return None;
    }
    let width = calls.opcode.len();
    let mut targets: Vec<u64> = bytes
        .windows(width + 2)
        .filter(|w| w.starts_with(calls.opcode))
        .map(|w| {
            let pair = [w[width], w[width + 1]];
            u64::from(if calls.little {
                u16::from_le_bytes(pair)
            } else {
                u16::from_be_bytes(pair)
            })
        })
        .collect();
    targets.sort_unstable();
    targets.dedup();
    let mut starts: Vec<u64> = calls
        .returns
        .iter()
        .flat_map(|ret| {
            bytes
                .windows(ret.len())
                .enumerate()
                .filter(move |(_, w)| w == ret)
                .map(move |(i, _)| (i + ret.len()) as u64)
        })
        .filter(|start| *start < n)
        .collect();
    starts.sort_unstable();
    starts.dedup();

    if (targets.len() as u64) * (starts.len() as u64) > VOTES {
        return None;
    }
    let mut votes = Vec::new();

    for &target in &targets {
        for &start in &starts {
            if let Some(base) = target.checked_sub(start)
                && base + n <= SPACE
            {
                votes.push(base);
            }
        }
    }
    let density = starts.len() as f64 / n as f64;
    let (address, matches) = pick(votes, &targets, density, n, |_| true)?;
    Some(LoadAddressGuess {
        address,
        matches,
        evidence: Evidence::Calls,
    })
}

//
// MARK: Strings
//

// Guesses the base from pointer-sized words that point at NUL-terminated ASCII strings.
// `pointer` tests whether a word value can be a pointer.
fn by_strings(
    bytes: &[u8],
    width: usize,
    little: bool,
    pointer: impl Fn(u64) -> bool,
) -> Option<LoadAddressGuess> {
    let n = bytes.len() as u64;
    let strings = string_starts(bytes);

    if strings.len() < 4 {
        return None;
    }
    let mut values: Vec<u64> = bytes
        .chunks_exact(width)
        .map(|word| {
            let mut buffer = [0; 8];
            if little {
                buffer[..width].copy_from_slice(word);
                u64::from_le_bytes(buffer)
            } else {
                buffer[8 - width..].copy_from_slice(word);
                u64::from_be_bytes(buffer)
            }
        })
        .filter(|value| *value != 0 && pointer(*value))
        .collect();
    values.sort_unstable();
    values.dedup();

    // Highest base at which the whole file fits in the address space.
    let limit = if width == 8 {
        u64::MAX - (n - 1)
    } else {
        (1u64 << 32).checked_sub(n)?
    };

    // Firmware bases are aligned to at least 0x100. For a large image, the alignment is doubled
    // until the vote work fits within `VOTES`. Only bases with that alignment are counted.
    let mut align = 0x100u64;
    let buckets = loop {
        let mut buckets: HashMap<u64, Vec<u64>> = HashMap::new();

        for &start in &strings {
            buckets.entry(start % align).or_default().push(start);
        }
        let work: u64 = values
            .iter()
            .map(|v| buckets.get(&(v % align)).map_or(0, |b| b.len() as u64))
            .sum();
        if work <= VOTES || align >= 1 << 24 {
            break buckets;
        }
        align *= 2;
    };
    let mut votes = Vec::new();

    for &value in &values {
        for &start in buckets.get(&(value % align)).into_iter().flatten() {
            if let Some(base) = value.checked_sub(start)
                && base <= limit
            {
                votes.push(base);
            }
        }
    }

    // An instruction that takes the low half of an address as an immediate (ARM `movw`, MIPS
    // `addiu`, PowerPC `li`) can address strings only within one 64 KiB window. When the strings
    // are spread over several windows, a base needs hits in at least two of them.
    fn windows(mut starts: impl Iterator<Item = u64>) -> bool {
        let mut first = None;
        starts.any(|start| *first.get_or_insert(start >> 16) != start >> 16)
    }
    let spread = windows(strings.iter().copied());
    let density = strings.len() as f64 / n as f64;
    let (address, matches) = pick(votes, &values, density, n, |base| {
        !spread
            || windows(
                strings
                    .iter()
                    .copied()
                    .filter(|start| values.binary_search(&(base + start)).is_ok()),
            )
    })?;
    Some(LoadAddressGuess {
        address,
        matches,
        evidence: Evidence::Strings,
    })
}

//
// MARK: Vector table
//

// A Cortex-M image starts with its vector table. The table contains the initial stack pointer, then
// the reset handler and other exception and interrupt handlers. Each handler is a Thumb address
// (odd) or zero. At the right base, each handler lands past the table and inside the file, on an
// instruction that handlers usually start with.
fn by_vector_table(bytes: &[u8], little: bool) -> Option<LoadAddressGuess> {
    // 16 system entries plus up to 496 interrupts.
    const MOST: usize = 512;
    let word = |i: usize| {
        let word: [u8; 4] = bytes.get(i * 4..i * 4 + 4)?.try_into().ok()?;
        Some(u64::from(if little {
            u32::from_le_bytes(word)
        } else {
            u32::from_be_bytes(word)
        }))
    };
    let n = bytes.len() as u64;
    let stack = word(0)?;
    let reset = word(1)?;

    if stack == 0 || stack % 4 != 0 || reset % 2 != 1 {
        return None;
    }

    // The table ends at the first entry that is neither empty nor a handler within one file length
    // of the reset handler. It must have at least the 16 system entries.
    let entries = (1..MOST)
        .take_while(|&i| word(i).is_some_and(|w| w == 0 || (w % 2 == 1 && w.abs_diff(reset) < n)))
        .count()
        + 1;

    if entries < 16 {
        return None;
    }
    let table = entries as u64 * 4;
    let mut handlers: Vec<u64> = (1..entries)
        .filter_map(word)
        .filter(|w| *w != 0)
        .map(|w| w - 1)
        .collect();
    handlers.sort_unstable();
    handlers.dedup();

    // A bootloader may have only a reset handler and one shared default.
    if handlers.len() < 2 {
        return None;
    }

    // The reset handler lies past the table and inside the file. Candidate bases step by 128
    // bytes, because the table is aligned to at least that.
    let first = reset.saturating_sub(n).next_multiple_of(0x80);
    let last = (reset - 1).checked_sub(table)?;

    if first > last || (last - first) / 0x80 * handlers.len() as u64 > VOTES {
        return None;
    }

    // Cortex-M instructions are little-endian even when the data is big-endian.
    let halfword = |offset: u64| -> Option<u16> {
        let at = usize::try_from(offset).ok()?;
        Some(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
    };
    let starts = |value: u16| {
        matches!(value >> 8, 0xb4 | 0xb5) // push {…}
            || value == 0xe92d // push.w
            || value == 0xe7fe // b .
            || value == 0x4770 // bx lr
            || value == 0xb672 // cpsid i
            || value >> 11 == 0x09 // ldr rN, [pc, #…]
    };

    // The chance of a hit is the share of halfwords in the file that look like the start of an
    // instruction.
    let plausible = (0..n / 2)
        .filter(|i| halfword(i * 2).is_some_and(starts))
        .count();
    let density = plausible as f64 / (n / 2).max(1) as f64;
    let mut ranked: Vec<(f64, u64, usize)> = (first..=last)
        .step_by(0x80)
        .map(|base| {
            let matches = handlers
                .iter()
                .filter(|h| {
                    h.checked_sub(base)
                        .filter(|offset| *offset >= table)
                        .and_then(halfword)
                        .is_some_and(starts)
                })
                .count();
            (
                matches as f64 - handlers.len() as f64 * density,
                base,
                matches,
            )
        })
        .collect();
    ranked.sort_by(|a, b| b.0.total_cmp(&a.0));
    let (excess, address, matches) = *ranked.first()?;
    let next = ranked.get(1).map_or(0.0, |r| r.0);
    (matches >= handlers.len().min(3)
        && matches * 2 >= handlers.len()
        && excess >= MARGIN * next.max(1.0))
    .then_some(LoadAddressGuess {
        address,
        matches,
        evidence: Evidence::VectorTable {
            handlers: handlers.len(),
        },
    })
}

//
// MARK: Ranking
//

// Returns the offsets where strings of at least four printable ASCII characters ending in
// NUL start.
fn string_starts(bytes: &[u8]) -> Vec<u64> {
    let mut starts = Vec::new();
    let mut run = None;

    for (i, &byte) in bytes.iter().enumerate() {
        if matches!(byte, 0x20..=0x7e | b'\t' | b'\n' | b'\r') {
            run.get_or_insert(i);
        } else {
            if byte == 0
                && let Some(start) = run
                && i - start >= 4
            {
                starts.push(start as u64);
            }
            run = None;
        }
    }

    starts
}

// Returns the base among `votes` that beats chance by the most, and its vote count.
//
// Each entry of `votes` is one address that lands where it should. The chance count at a base is
// the number of addresses in `values` (sorted) that fall inside the file at that base, multiplied
// by `density`. `density` is the share of file offsets that are plausible targets. Only candidates
// for which `keep` returns true are considered. The winner must beat the next kept base by
// `MARGIN`.
fn pick(
    mut votes: Vec<u64>,
    values: &[u64],
    density: f64,
    n: u64,
    keep: impl Fn(u64) -> bool,
) -> Option<(u64, usize)> {
    votes.sort_unstable();
    let mut ranked: Vec<(f64, u64, usize)> = votes
        .chunk_by(|a, b| a == b)
        .filter(|run| run.len() >= 3)
        .map(|run| {
            let base = run[0];
            let inside = values.partition_point(|v| *v < base.saturating_add(n))
                - values.partition_point(|v| *v < base);
            (run.len() as f64 - inside as f64 * density, base, run.len())
        })
        .collect();
    ranked.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut kept = ranked
        .into_iter()
        .take(RANKED)
        .filter(|(_, base, _)| keep(*base));
    let (excess, base, matches) = kept.next()?;
    let next = kept.next().map_or(0.0, |(excess, ..)| excess);

    (excess >= MIN_EXCESS && excess >= MARGIN * next.max(1.0)).then_some((base, matches))
}

#[cfg(test)]
mod tests {
    use super::*;

    // Deterministic filler that is neither code nor text.
    fn noise(length: usize, seed: u64) -> Vec<u8> {
        let mut state = seed;
        (0..length)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                state as u8
            })
            .collect()
    }

    #[test]
    fn string_pointers_place_a_32_bit_image() {
        let base = 0x0800_4000u64;
        let mut image = noise(0x30000, 7);

        // Strings in two 64 KiB windows and a table of pointers to them.
        let mut starts = Vec::new();

        for i in 0..40usize {
            // Spacing is irregular, as in real strings. With even spacing, a base one spacing off
            // would match almost as well.
            let at = 0x1000 + i * 0x900 + (i * i * 37) % 0x400;
            let text = format!("message {i}\0");
            image[at - 1] = 0;
            image[at..at + text.len()].copy_from_slice(text.as_bytes());
            starts.push(at);
        }

        for (i, start) in starts.iter().enumerate() {
            let at = 0x2f000 + i * 4;
            image[at..at + 4].copy_from_slice(&((base + *start as u64) as u32).to_le_bytes());
        }
        let guess = guess(&image, "ARM:LE:32:v7:default").unwrap();
        assert_eq!(guess.address, base);
        assert_eq!(guess.evidence, Evidence::Strings);
        assert!(guess.matches >= 40);

        // Read as big-endian, the same words point nowhere.
        assert_eq!(super::guess(&image, "ARM:BE:32:v7:default"), None);
    }

    #[test]
    fn calls_after_returns_place_an_8051_image() {
        let base = 0x2800u64;
        let mut image = noise(0x4000, 3);

        // Remove stray returns and calls from the filler.
        for byte in &mut image {
            if matches!(*byte, 0x12 | 0x22 | 0x32) {
                *byte = 0;
            }
        }

        // Functions that end in RET, each called from elsewhere.
        for i in 0..30u64 {
            let start = 0x100 + i * 0x180 + (i * i * 13) % 0x90;
            image[start as usize - 1] = 0x22;
            let call = (0x3000 + i * 8) as usize;
            let target = (base + start) as u16;
            image[call..call + 3].copy_from_slice(&[0x12, (target >> 8) as u8, target as u8]);
        }
        let guess = guess(&image, "8051:BE:16:default:default").unwrap();
        assert_eq!(guess.address, base);
        assert_eq!(guess.evidence, Evidence::Calls);
        assert_eq!(guess.matches, 30);

        for variant in ["8051:BE:24:cip-51:default", "8051:BE:24:mx51:default"] {
            assert_eq!(super::guess(&image, variant).map(|g| g.address), Some(base));
        }
    }

    // Builds a Cortex-M image at `base`. The image has a vector table whose handlers start with `b
    // .`, `bx lr`, or `push {…, lr}`, followed by filler.
    fn cortex_m(base: u64) -> Vec<u8> {
        let mut image = noise(0x4000, 9);
        let handlers = [0x100u64, 0x102, 0x104, 0x106, 0x300, 0x1240, 0x2a00];
        let mut table = vec![0x1000_2000u32];

        for i in 1..48 {
            table.push(match i {
                7..=10 | 13 => 0,
                _ => (base + handlers[i % handlers.len()] + 1) as u32,
            });
        }

        for (i, entry) in table.iter().enumerate() {
            image[i * 4..i * 4 + 4].copy_from_slice(&entry.to_le_bytes());
        }

        for (offset, instruction) in handlers
            .iter()
            .zip([0xe7fe, 0xe7fe, 0xe7fe, 0x4770, 0xb510, 0xb5f7, 0xb570u16])
        {
            let at = *offset as usize;
            image[at..at + 2].copy_from_slice(&instruction.to_le_bytes());
        }

        image
    }

    #[test]
    fn a_cortex_m_vector_table_places_the_image() {
        let image = cortex_m(0x2000);
        let found = guess(&image, "ARM:LE:32:Cortex:default").unwrap();
        assert_eq!(found.address, 0x2000);
        assert_eq!(found.evidence, Evidence::VectorTable { handlers: 7 });
        assert_eq!(found.matches, 7);
        assert_eq!(
            guess(&cortex_m(0x0800_0000), "ARM:LE:32:v8-m:default").map(|g| g.address),
            Some(0x0800_0000)
        );

        // Cortex-A images start with code, not a vector table, so they are never read as one.
        assert_eq!(guess(&image, "ARM:LE:32:v7:default"), None);
        assert_eq!(guess(&image, "ARM:LE:32:v8:default"), None);
    }

    #[test]
    fn a_bootloader_table_with_two_handlers_places_the_image() {
        let mut image = noise(0x1200, 4);
        let mut table = [0u32; 16];
        table[0] = 0x1000_2000;
        table[1] = 0x8d; // reset
        for entry in [2, 3, 11, 14] {
            table[entry] = 0xb5; // the shared default
        }

        for (i, entry) in table.iter().enumerate() {
            image[i * 4..i * 4 + 4].copy_from_slice(&entry.to_le_bytes());
        }

        // A constant that is even, or far from the handlers, ends the table.
        image[0x40..0x48].copy_from_slice(&[0x11, 0x11, 0x11, 0x11, 0x40, 0x04, 0, 0]);
        image[0x8c..0x8e].copy_from_slice(&0xb508u16.to_le_bytes());
        image[0xb4..0xb6].copy_from_slice(&0xe7feu16.to_le_bytes());
        let found = guess(&image, "ARM:LE:32:Cortex:default").unwrap();
        assert_eq!(found.address, 0);
        assert_eq!(found.evidence, Evidence::VectorTable { handlers: 2 });
    }

    #[test]
    fn no_guess_without_evidence() {
        assert_eq!(guess(&noise(0x10000, 11), "ARM:LE:32:v7:default"), None);
        assert_eq!(guess(&noise(0x4000, 5), "8051:BE:16:default:default"), None);
        assert_eq!(guess(&[], "x86:LE:64:default:gcc"), None);
        assert_eq!(
            guess(&noise(0x100, 5), "PIC-18:LE:24:default:default"),
            None
        );
        assert_eq!(guess(&noise(0x4000, 5), "ARM:LE:32:Cortex:default"), None);
    }
}
