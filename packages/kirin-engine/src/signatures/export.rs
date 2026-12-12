//! Signature file export.
//!
//! The engine writes signature files from named functions here. Export is the reverse of
//! [`super::identify()`].
//!
//! [`records`] builds the same listing that identification uses. For each named function, it
//! produces:
//!
//! - Its function-ID hashes. These are the hashes that the matcher looks up, so identification with
//!   a database built here finds the same functions.
//! - Its FLIRT pattern. A linked image has no relocations to mark the bytes that vary, so the
//!   pattern treats every operand byte that encodes an address as variable (as IDA's `idb2pat`
//!   does).
//!
//! [`write()`] turns records into a `.fid` and a `.sig` file. The records may come from several
//! servers, since 32-bit ARM loads one per instruction set.

use super::code::Code;
use kirin_engine_protocol::{
    FidHashes, SignatureRecord, SignatureRecords, SignaturesWritten, WriteSignatures,
};
use kuna_analysis::fid::db::{FLAG_HAS_TERMINATOR, FidDb, FidRecord};
use kuna_analysis::flirt::kuna_flirtpat::{FuncPattern, MIN_FIXED, PATTERN_LEN, Target};
use kuna_analysis::listing::Insn;
use kuna_base::address::Address;
use kuna_console::engine::ConsoleProgram;
use kuna_sleigh::sleigh::{OpObject, Sleigh};
use std::collections::BTreeSet;
use std::path::Path;
use std::rc::Rc;

/// Returns the fingerprint and FLIRT pattern of each named function of the request.
///
/// # Errors
///
/// Returns an error if the program is not decoded by SLEIGH or has no code space.
pub fn records(
    prog: &ConsoleProgram,
    code: &Code<'_>,
    request: &SignatureRecords,
) -> Result<Vec<SignatureRecord>, String> {
    let arch = prog.arch();
    let mut starts: Vec<u64> = request
        .functions
        .iter()
        .map(|(address, _)| *address)
        .collect();
    starts.sort_unstable();
    starts.dedup();
    super::set_lanes(request.lanes);
    let listing = code.listing(prog, &starts);
    let patterns = Patterns {
        image: code.image(),
        mapped: code.mapped(),
        sleigh: arch
            .translate()
            .as_sleigh()
            .ok_or("the program's decoder is not SLEIGH")?,
        space: Rc::clone(
            arch.manage()
                .get_default_code_space()
                .ok_or("the program has no code space")?,
        ),
    };

    let mut records = Vec::with_capacity(request.functions.len());
    for (address, name) in &request.functions {
        // The pattern is taken from the code between this start and the next.
        let next = listing.next_function_after(*address).map(|f| f.entry);
        let extent: Vec<&Insn> = listing
            .instructions_in_range(*address, next)
            .map(|(_, insn)| insn)
            .collect();
        let fid = code
            .fingerprint(&listing, prog, *address)
            .ok()
            .map(|fingerprint| FidHashes {
                full_hash: fingerprint.hashes.full_hash,
                specific_hash: fingerprint.hashes.specific_hash,
                code_unit_size: fingerprint.hashes.code_unit_size,
                specific_addl: fingerprint.hashes.specific_addl_size,
                terminated: fingerprint.terminated,
            });
        records.push(SignatureRecord {
            address: *address,
            name: name.clone(),
            fid,
            pattern: patterns.pattern(*address, &extent),
        });
    }
    Ok(records)
}

// Data beyond the instructions of the function that the pattern builder reads.
struct Patterns<'a> {
    image: kuna_analysis::flirt::Image<'a>,
    mapped: Vec<(u64, u64)>,
    sleigh: &'a Sleigh,
    space: Rc<kuna_base::space::AddrSpace>,
}

impl Patterns<'_> {
    // Returns the pattern of the contiguous code from `start`, or `None` if too few of its
    // leading bytes are fixed.
    fn pattern(&self, start: u64, extent: &[&Insn]) -> Option<String> {
        let mut end = start;
        for insn in extent {
            if insn.addr != end {
                break;
            }
            end = insn.addr + u64::from(insn.len);
        }
        let code = self.image.from(start);
        let length = ((end - start) as usize).min(code.len());
        let mut pattern: Vec<Option<u8>> = code[..length].iter().copied().map(Some).collect();
        let inside = |target: u64| (start..end).contains(&target);
        let in_mapped = |value: u64| {
            self.mapped
                .iter()
                .any(|&(from, to)| (from..to).contains(&value))
        };
        for insn in extent.iter().take_while(|insn| insn.addr < end) {
            let Ok(mask) = self
                .sleigh
                .instruction_mask(&Address::new(Rc::clone(&self.space), insn.addr))
            else {
                continue;
            };
            let next = insn.addr + u64::from(insn.len);
            // A memory operand (e.g. `[rdi]`) resolves to an address object too. Only a
            // branch or call that leaves the function encodes a real address that way. A data
            // address is decoded as a scalar instead.
            let transfer = insn.flow.is_call || insn.flow.is_jump;
            let leaves = transfer && insn.flows.iter().any(|&t| !inside(t));
            for operand in &mask.operands {
                let varies = operand.objects.iter().any(|object| match *object {
                    OpObject::Address => leaves,
                    OpObject::Scalar {
                        signed, is_address, ..
                    } => {
                        // A scalar counts as an address if it is at least 0x100 and lands in mapped
                        // memory outside the function, either directly or relative to the end of
                        // the instruction.
                        let absolute = signed as u64;
                        let relative = next.wrapping_add_signed(signed);
                        (is_address && (leaves || !transfer))
                            || (signed.unsigned_abs() >= 0x100
                                && ((in_mapped(absolute) && !inside(absolute))
                                    || (in_mapped(relative) && !inside(relative))))
                    }
                    OpObject::Register { .. } => false,
                });
                if !varies {
                    continue;
                }
                let offset = (insn.addr - start) as usize;
                for (i, byte) in operand.value_mask.iter().enumerate() {
                    if *byte != 0
                        && let Some(slot) = pattern.get_mut(offset + i)
                    {
                        *slot = None;
                    }
                }
            }
        }
        let fixed = pattern.iter().take(PATTERN_LEN).flatten().count();
        (fixed >= MIN_FIXED).then(|| {
            pattern
                .iter()
                .map(|b| b.map_or_else(|| "..".to_owned(), |b| format!("{b:02X}")))
                .collect()
        })
    }
}

/// Writes the records of the request to the function-ID database and FLIRT signature file that it
/// specifies.
///
/// # Errors
///
/// Returns an error if a file cannot be written, or if the FLIRT format has no processor id for the
/// architecture of the program.
pub fn write(
    prog: &ConsoleProgram,
    code: &Code<'_>,
    request: &WriteSignatures,
) -> Result<SignaturesWritten, String> {
    let mut written = SignaturesWritten {
        fid_records: 0,
        flirt_modules: 0,
        collisions: Vec::new(),
    };
    if let Some(path) = &request.fid {
        written.fid_records = write_fid(prog, &request.records, path)?;
    }
    if let Some(path) = &request.flirt {
        // A memory map has no object format, so its signature is marked as ELF.
        let target = Target {
            architecture: code.architecture(),
            format: code.format().unwrap_or(object::BinaryFormat::Elf),
            little_endian: code.is_little_endian(),
        };
        let mut patterns: Vec<FuncPattern> = request
            .records
            .iter()
            .filter_map(|r| Some((r, r.pattern.as_deref()?)))
            .map(|(r, pattern)| {
                Ok(FuncPattern {
                    bytes: parse_pattern(pattern)
                        .ok_or_else(|| format!("{}: malformed pattern {pattern}", r.name))?,
                    publics: vec![r.name.clone()],
                    refs: Vec::new(),
                })
            })
            .collect::<Result<_, String>>()?;
        patterns.sort();
        patterns.dedup();
        let built = kuna_analysis::flirt::kuna_flirtsig::build_sig(
            &patterns,
            &BTreeSet::new(),
            target,
            &request.library,
        )?;
        std::fs::write(path, &built.bytes).map_err(|e| format!("{}: {e}", path.display()))?;
        written.flirt_modules = built.modules;
        written.collisions = built.collisions.into_iter().map(|c| c.names).collect();
    }
    Ok(written)
}

// Writes the records that have hashes as a database for the language of the program and returns the
// number of records written.
fn write_fid(
    prog: &ConsoleProgram,
    records: &[SignatureRecord],
    path: &Path,
) -> Result<usize, String> {
    // One record per name and hash pair. `kuna fid build` deduplicates records the same way.
    let mut seen = BTreeSet::new();
    let records: Vec<FidRecord> = records
        .iter()
        .filter_map(|r| Some((r, r.fid?)))
        .filter(|(r, h)| seen.insert((h.full_hash, h.specific_hash, r.name.clone())))
        .map(|(r, h)| FidRecord {
            full_hash: h.full_hash,
            specific_hash: h.specific_hash,
            code_unit_size: h.code_unit_size,
            specific_addl: h.specific_addl,
            flags: if h.terminated { FLAG_HAS_TERMINATOR } else { 0 },
            name: r.name.as_str().into(),
        })
        .collect();
    // Matching ignores the variant and compiler spec, but they are still written to the header.
    // The first four parts of the archid form the language id. The fifth part is the compiler.
    let archid = &prog.arch().archid;
    let (language, compiler) = match archid.split(':').collect::<Vec<_>>().as_slice() {
        [a, b, c, d, compiler, ..] => (format!("{a}:{b}:{c}:{d}"), (*compiler).to_owned()),
        _ => (archid.clone(), "default".to_owned()),
    };
    let count = records.len();
    let database = FidDb::from_records(language, compiler, records);
    std::fs::write(path, database.serialize()).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(count)
}

// Parses a pattern that `Patterns::pattern` wrote. Each byte is two hex digits, or `..` if
// it is variable.
fn parse_pattern(text: &str) -> Option<Vec<Option<u8>>> {
    text.as_bytes()
        .chunks(2)
        .map(|pair| match pair {
            b".." => Some(None),
            _ => u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16)
                .ok()
                .map(Some),
        })
        .collect()
}
